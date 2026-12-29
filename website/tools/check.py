"""Offline publish gate, standard library only."""
from pathlib import Path
from html.parser import HTMLParser
from urllib.parse import urlsplit
root=Path(__file__).resolve().parents[1]
class Parser(HTMLParser):
 def __init__(self):super().__init__();self.ids=set();self.urls=[];self.fragments=[];self.installs=[];self.lang='';self.h1=0
 def handle_starttag(self,t,attrs):
  d=dict(attrs)
  if t=='html': self.lang=d['lang']
  if t=='h1': self.h1+=1
  if 'id' in d: assert d['id'] not in self.ids;self.ids.add(d['id'])
  if t=='img':assert d.get('alt','').strip()
  for k in ('src','href','srcset','aria-controls'):
   if k not in d:continue
   v=d[k];u=urlsplit(v)
   if k=='aria-controls' or v.startswith('#'):self.fragments.append(v.strip('#'))
   elif not u.scheme:self.urls.append(v)
   elif u.scheme!='https':raise ValueError(v)
   elif '/releases/download/' in v:self.installs.append(v)
for lang,rel in [('ru','index.html'),('en','en/index.html')]:
 html=root/rel;p=Parser();p.feed(html.read_text());assert p.lang==lang and p.h1==1
 assert {'roadmap','roadmap-heading'} <= p.ids
 text=html.read_text()
 assert text.count('class="roadmap-item"')==4
 assert text.count('class="tab-preview"')==2
 assert text.count('class="mac-hint"')==1
 assert '<blockquote lang="ru">«Максим обновит тексты к пятнице»</blockquote>' in text
 assert ('class="quote-translation"' in text)==(lang=='en')
 for v in p.urls:assert (html.parent/v).is_file(),v
 for v in p.fragments:assert v in p.ids,v
 assert len(set(p.installs))==3
 assert (root/'assets'/f'social-{lang}.png').is_file()
 for key in ('search','record','report'):
  for t in ('light','dark'):assert (root/'assets'/f'{key}-{t}.webp').is_file()
 print(lang, 'OK: local paths, anchors, 3 installer targets, screenshots, social image')
