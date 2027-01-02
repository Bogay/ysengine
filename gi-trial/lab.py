# lab.py OUT W cols rows... : picture grid with zh labels; row = scene, or scene:x0,y0,x1,y1 (crop in 960x540)
import sys
from PIL import Image,ImageDraw,ImageFont
import glob
f='/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc'
N={'now':'現在','gi':'試作的光格','ref':'慢速追蹤（對照）','two':'兩色環境光','ao':'接觸陰影 ao','cpu':'精確光格（CPU 追蹤）','giao':'光格加 ao'}
out,w,V,S=sys.argv[1],int(sys.argv[2]),sys.argv[3].split(','),sys.argv[4:]
ims=[];F=ImageFont.truetype(f,w//22) if f else ImageFont.load_default(w//22)
for s in S:
  s,_,c=s.partition(':');row=[]
  for v in V:
    i=Image.open(f'a/{s}-{v}.png').convert('RGB')
    if c: k=i.width/960;i=i.crop([int(float(x)*k) for x in c.split(',')])
    i=i.resize((w,round(w*i.height/i.width)),Image.LANCZOS);d=ImageDraw.Draw(i);t=N[v];b=d.textbbox((10,6),t,font=F);d.rectangle((0,0,b[2]+10,b[3]+8),fill=(20,20,24));d.text((10,6),t,font=F,fill='white');row.append(i)
  ims.append(row)
g=6;W=len(V)*(w+g)-g;H=sum(r[0].height+g for r in ims)-g
o=Image.new('RGB',(W,H),'white');y=0
for r in ims:
  for j,i in enumerate(r):o.paste(i,(j*(w+g),y))
  y+=r[0].height+g
o.save(out,quality=90);print(o.size,f)
