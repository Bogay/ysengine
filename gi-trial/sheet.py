import sys
from PIL import Image,ImageDraw
# sheet.py OUT WIDTH rows(s1,s2) cols(v1,v2)
out,w,S,V=sys.argv[1],int(sys.argv[2]),sys.argv[3].split(','),sys.argv[4].split(',')
h=w*9//16; o=Image.new('RGB',(w*len(V),h*len(S))); d=ImageDraw.Draw(o)
for i,s in enumerate(S):
  for j,v in enumerate(V):
    o.paste(Image.open(f'a/{s}-{v}.png').convert('RGB').resize((w,h),Image.LANCZOS),(w*j,h*i)); d.text((w*j+6,h*i+4),f'{s} {v}',fill='white')
o.save(out)
