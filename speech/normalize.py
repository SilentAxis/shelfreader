"""Conservative deterministic English normalization. No generative text rewriting."""
import re
from datetime import date

ONES='zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen'.split()
TENS=['','','twenty','thirty','forty','fifty','sixty','seventy','eighty','ninety']
MONTHS='January February March April May June July August September October November December'.split()

def integer(n):
    n=int(n)
    if n<0:return 'minus '+integer(-n)
    if n<20:return ONES[n]
    if n<100:return TENS[n//10]+(' '+ONES[n%10] if n%10 else '')
    if n<1000:return ONES[n//100]+' hundred'+(' '+integer(n%100) if n%100 else '')
    for value,name in [(10**12,'trillion'),(10**9,'billion'),(10**6,'million'),(1000,'thousand')]:
        if n>=value:return integer(n//value)+' '+name+(' '+integer(n%value) if n%value else '')

def ordinal(n):
    words=integer(n).split();last=words[-1]
    words[-1]={'one':'first','two':'second','three':'third','five':'fifth','eight':'eighth','nine':'ninth','twelve':'twelfth'}.get(last,last[:-1]+'ieth' if last.endswith('y') else last+'th')
    return ' '.join(words)

def year(n):
    n=int(n)
    if 1100<=n<2000 or 2010<=n<2100:
        a,b=divmod(n,100)
        return integer(a)+(' hundred' if b==0 else ' oh '+integer(b) if b<10 else ' '+integer(b))
    return integer(n)

def number(s):
    s=s.replace(',','')
    if '.' in s:
        a,b=s.split('.',1)
        return integer(a)+' point '+' '.join(ONES[int(x)] for x in b)
    return integer(s)

def roman(s):
    values={'I':1,'V':5,'X':10,'L':50,'C':100,'D':500,'M':1000};total=0;prev=0
    for c in reversed(s.upper()):
        v=values[c];total+=-v if v<prev else v;prev=max(v,prev)
    return total

def speakable(text):
    """Text to hand to the voice. Decorative rules such as '=====' or '-----' are
    layout, not words; a sentence with nothing left to say becomes ''."""
    text=re.sub(r'[=\-_*~#<>|+]{3,}',' ',text)
    text=re.sub(r'\s+',' ',text).strip()
    return text if any(c.isalnum() for c in text) else ''

def normalize(text):
    text=text.replace('\u00a0',' ')
    def iso(m):
        try:
            d=date(int(m[1]),int(m[2]),int(m[3]));return f'{MONTHS[d.month-1]} {ordinal(d.day)}, {year(d.year)}'
        except ValueError:return m[0]
    text=re.sub(r'\b(\d{4})-(\d{2})-(\d{2})\b',iso,text)
    months='|'.join(m+'|'+m[:3]+r'\.' for m in MONTHS)
    def month_date(m):
        month=next(x for x in MONTHS if x.lower().startswith(m[1].lower().rstrip('.')))
        day=int(m[2]);yr=m[3]
        if not 1<=day<=31:return m[0]
        return month+' '+ordinal(day)+((', '+year(yr)) if yr else '')
    text=re.sub(r'\b('+months+r')\s+(\d{1,2})(?:st|nd|rd|th)?(?:,?\s+(\d{4}))?\b',month_date,text,flags=re.I)
    def money(m):
        major,minor={'$':('dollar','cent'),'£':('pound','penny'),'€':('euro','cent')}[m[1]]
        bits=m[2].replace(',','').split('.');a=int(bits[0]);b=int(bits[1].ljust(2,'0')) if len(bits)>1 else 0
        result=integer(a)+' '+major+('s' if a!=1 else '')
        if b:result+=' and '+integer(b)+' '+(('pence' if b!=1 else 'penny') if minor=='penny' else minor+('s' if b!=1 else ''))
        return result
    text=re.sub(r'([$£€])\s*((?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d{1,2})?)(?!\d)',money,text)
    text=re.sub(r'\b([01]?\d|2[0-3]):([0-5]\d)(?:\s*([ap])\.?m\.?)?',lambda m:integer(m[1])+(' oh '+integer(m[2]) if 0<int(m[2])<10 else ' '+integer(m[2]) if int(m[2]) else " o'clock")+((' '+m[3].upper()+' M') if m[3] else ''),text,flags=re.I)
    text=re.sub(r'\b(Chapter|Part|Book|Volume|Act|Scene)\s+([IVXLCDM]+)\b',lambda m:m[1]+' '+integer(roman(m[2])),text,flags=re.I)
    for abbreviation,spoken in [('Mr.','Mister'),('Mrs.','Missus'),('Ms.','Miz'),('Dr.','Doctor'),('Prof.','Professor'),('Jr.','Junior'),('Sr.','Senior'),('e.g.','for example'),('i.e.','that is'),('etc.','et cetera')]:
        text=re.sub(r'\b'+re.escape(abbreviation)+r'(?=\s|$)',spoken,text)
    text=re.sub(r'\b(?:[A-Z]\.){2,}',lambda m:' '.join(m[0].replace('.','')),text)
    text=re.sub(r'\b([A-Z])\.(?=\s+[A-Z])',r'\1',text)
    text=re.sub(r'\b(\d+)(?:st|nd|rd|th)\b',lambda m:ordinal(m[1]),text)
    text=re.sub(r'(?<![\w])(-?(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d+)?)(%?)',lambda m:number(m[1])+(' percent' if m[2] else ''),text)
    return text
