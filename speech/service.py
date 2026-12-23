"""Private local TTS sidecar. Never publish this port outside your Docker network."""
import io, json, os, pathlib, threading, time, urllib.request, wave
import numpy as np
import soundfile as sf
import onnxruntime as ort
from fastapi import FastAPI, HTTPException, Response
from pydantic import BaseModel, Field
from normalize import normalize, speakable

MODELS=pathlib.Path(os.getenv('MODELS','/models'))
ENGINE=os.getenv('TTS_ENGINE','kokoro').lower()
lock=threading.Lock()
engine=None
voices=[]
providers=[]
app=FastAPI(title='Shelf Reader local narration',docs_url=None,redoc_url=None)

def download(url,path):
    if path.exists():return
    MODELS.mkdir(parents=True,exist_ok=True)
    temp=path.with_suffix(path.suffix+'.download')
    print('Downloading voice asset:',path.name,flush=True)
    with urllib.request.urlopen(url,timeout=120) as r,open(temp,'wb') as out:
        while chunk:=r.read(1024*1024):out.write(chunk)
    temp.replace(path)

def initialize():
    global engine,voices,providers
    if engine is not None:return
    with lock:
        if engine is not None:return
        MODELS.mkdir(parents=True,exist_ok=True)
        available=ort.get_available_providers()
        requested=os.getenv('ONNX_PROVIDER','auto')
        providers=[p for p in ['CUDAExecutionProvider','DmlExecutionProvider','CoreMLExecutionProvider'] if p in available] if requested=='auto' else ([requested] if requested in available else [])
        if 'CPUExecutionProvider' not in providers:providers.append('CPUExecutionProvider')
        if ENGINE=='kokoro':
            from kokoro_onnx import Kokoro
            model=MODELS/'kokoro-v1.0.onnx';styles=MODELS/'voices-v1.0.bin'
            base='https://github.com/thewh1teagle/kokoro-onnx/releases/download/model-files-v1.0/'
            download(base+model.name,model);download(base+styles.name,styles)
            options=ort.SessionOptions();options.intra_op_num_threads=int(os.getenv('TTS_THREADS','4'))
            session=ort.InferenceSession(str(model),sess_options=options,providers=providers)
            providers=session.get_providers()
            engine=Kokoro.from_session(session,str(styles))
            # English voices only; labels come from the upstream model's voice identifiers.
            for id in sorted(engine.voices.keys()):
                if id[:2] not in ['af','am','bf','bm']:continue
                voices.append({'id':id,'name':id.split('_',1)[1].replace('_',' ').title(),'accent':'British English' if id.startswith('b') else 'American English','gender':'Female' if id[1]=='f' else 'Male','engine':'Kokoro-82M'})
        elif ENGINE=='piper':
            from piper_tts import PiperVoice
            # Each installed Piper voice is explicit, with metadata from a user-supplied manifest.
            manifest=MODELS/'piper-voices.json'
            if not manifest.exists():
                entries=[{'id':'en_US-lessac-medium','name':'Lessac','accent':'American English','gender':'Female'},{'id':'en_GB-alan-medium','name':'Alan','accent':'British English','gender':'Male'}]
                for entry in entries:
                    id=entry['id'];lang,name,quality=id.split('-');language=lang.split('_')[0]
                    base=f'https://huggingface.co/rhasspy/piper-voices/resolve/main/{language}/{lang}/{name}/{quality}/{id}.onnx'
                    download(base,MODELS/(id+'.onnx'));download(base+'.json',MODELS/(id+'.onnx.json'))
                manifest.write_text(json.dumps(entries,indent=2),encoding='utf8')
            voices=json.loads(manifest.read_text(encoding='utf8'))
            loaded={}
            for entry in voices:
                id=entry['id']
                if pathlib.Path(id).name!=id:raise ValueError('Invalid Piper voice ID')
                entry['engine']='Piper'
                loaded[id]=PiperVoice.load(str(MODELS/(id+'.onnx')),use_cuda='CUDAExecutionProvider' in providers)
            engine=loaded
        else:raise ValueError('TTS_ENGINE must be kokoro or piper')
        print(f'Loaded {ENGINE}; providers={providers}; voices={len(voices)}',flush=True)

def synthesize(text,voice,pause_ms=150):
    initialize()
    if voice not in [v['id'] for v in voices]:raise ValueError('Voice is not installed. Refresh the voice list.')
    spoken=speakable(text)
    if not spoken:
        # Nothing to say (a rule line, a lone symbol): keep the sentence in order as a pause.
        silence=np.zeros(round(24000*max(pause_ms,300)/1000),dtype=np.float32)
        out=io.BytesIO();sf.write(out,silence,24000,format='WAV',subtype='PCM_16');return out.getvalue()
    spoken=normalize(spoken)
    with lock:
        if ENGINE=='kokoro':
            samples,rate=engine.create(spoken,voice=voice,speed=1.0,lang='en-gb' if voice.startswith('b') else 'en-us')
        else:
            stream=io.BytesIO()
            with wave.open(stream,'wb') as wav:engine[voice].synthesize_wav(spoken,wav)
            stream.seek(0);samples,rate=sf.read(stream,dtype='float32')
        if len(samples)==0:raise ValueError('The voice generated no audio')
        # All backends export identical PCM for reliable concatenation/chapter offsets.
        if samples.ndim>1:samples=samples.mean(axis=1)
        if rate!=24000:
            samples=np.interp(np.arange(round(len(samples)*24000/rate))*rate/24000,np.arange(len(samples)),samples)
        samples=np.concatenate([samples,np.zeros(round(24000*pause_ms/1000),dtype=np.float32)])
        out=io.BytesIO();sf.write(out,samples,24000,format='WAV',subtype='PCM_16');return out.getvalue()

class Speech(BaseModel):
    text:str=Field(min_length=1,max_length=32000)
    voice:str=Field(min_length=1,max_length=100)
    pause_ms:int=Field(default=150,ge=0,le=3000)

@app.on_event('startup')
def startup():initialize()

@app.get('/health')
def health():return {'ready':engine is not None,'engine':ENGINE,'providers':providers}

@app.get('/voices')
def voice_list():initialize();return voices

@app.post('/synthesize')
def speech(request:Speech):
    started=time.perf_counter()
    try:
        data=synthesize(request.text,request.voice,request.pause_ms)
        return Response(data,media_type='audio/wav',headers={'X-Generation-Seconds':f'{time.perf_counter()-started:.3f}'})
    except Exception as e:raise HTTPException(status_code=422,detail=str(e)) from e
