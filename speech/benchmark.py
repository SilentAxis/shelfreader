"""Run with the same Python environment as service.py; writes measured JSON."""
import argparse, json, platform, time, io, wave, os, pathlib
parser=argparse.ArgumentParser();parser.add_argument('--output',default='benchmark.json');parser.add_argument('--voice',default='bf_emma');args=parser.parse_args()
from service import initialize,synthesize,providers,ENGINE
import service
initialize()
passages=[
    'Dr. Hart paid $12.50 on Jan. 3, 2025. Then she opened chapter IV and read the first page aloud.',
    'The evening light fell across the quiet garden. Beyond the wall, a blackbird sang, and the last train of the day made its way through the valley.',
    'There were 1,234 books on the shelves. J. R. Smith looked at the clock. It was 9:05 a.m., and the library would soon open its doors.'
]
print('Warming up the engine…',flush=True);synthesize('A quiet moment before the next chapter.',args.voice)
start=time.perf_counter();seconds=0
for passage in passages:
    data=synthesize(passage,args.voice)
    with wave.open(io.BytesIO(data)) as wav:seconds+=wav.getnframes()/wav.getframerate()
elapsed=time.perf_counter()-start
result={'platform':platform.platform(),'cpu':platform.processor(),'logical_cpus':os.cpu_count(),'engine':ENGINE,'providers':service.providers,'threads':os.getenv('TTS_THREADS','4'),'voice':args.voice,'passages':len(passages),'audio_seconds':round(seconds,3),'generation_seconds':round(elapsed,3),'real_time_factor':round(elapsed/seconds,4),'times_faster_than_realtime':round(seconds/elapsed,2),'model_load_excluded':True}
pathlib.Path(args.output).write_text(json.dumps(result,indent=2),encoding='utf8');print(json.dumps(result,indent=2))
