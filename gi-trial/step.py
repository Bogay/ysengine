import numpy as np,glob
from PIL import Image
L=lambda f:np.asarray(Image.open(f).convert('RGB')).astype(float)
F=sorted(glob.glob('/tmp/gi/m/step/*.png'));a=[L(f) for f in F]; h,w,_=a[0].shape
r=lambda x:x[int(h*.5):int(h*.56),int(w*.45):int(w*.55)].mean()
v=[r(x) for x in a]; k=next(i for i in range(1,len(v)) if abs(v[i]-v[i-1])>2); print('pops at',k,'values',np.round(v[k-1:k+60:5],1),'end',round(v[-1],1))
d=abs(v[k]-v[-1]);print('90% there after frames',next(i for i in range(k,len(v)) if abs(v[i]-v[-1])<d*.1)-k,'of 30 a second')
print('still noise',np.abs(a[-1]-a[-2]).mean(),np.abs(a[-1]-a[-2]).max())
