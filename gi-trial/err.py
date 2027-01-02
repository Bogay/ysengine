import sys,numpy as np
from PIL import Image
L=lambda f:np.asarray(Image.open(f).convert('RGB')).astype(float)
S=sys.argv[1].split(',');V=sys.argv[2].split(',')
print('scene',*V)
for s in S:
  r=L(f'a/{s}-ref.png');print(s,*['%.2f'%np.abs(L(f'a/{s}-{v}.png')-r).mean() for v in V])
