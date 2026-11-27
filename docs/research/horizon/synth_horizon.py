# Synthetic seascapes: sky gradient over textured sea, horizon tilted by t degrees.
# t > 0: the horizon runs DOWN to the right on screen (y down) -> the Edit angle that levels it is -t.
import sys,numpy as np
from PIL import Image
out=sys.argv[1]; rng=np.random.default_rng(1)
W,H=1200,800
rows=[]
for i,t in enumerate([-8,-5,-3,-2,-1,-0.5,0,0.5,1,2,3,5,8]):
    y,x=np.mgrid[0:H,0:W].astype(np.float32)
    hy=H*0.45+(x-W/2)*np.tan(np.radians(t))
    sky=np.stack([150+60*(y/H),180+40*(y/H),235+0*y],-1)
    sea=np.stack([30+0*y,70+0*y,110+0*y],-1)+rng.normal(0,12,(H,W,1))
    a=np.clip((y-hy)+0.5,0,1)[...,None]
    img=np.clip(sky*(1-a)+sea*a+rng.normal(0,2,(H,W,3)),0,255).astype(np.uint8)
    p=f'{out}/h{i:02d}.jpg'; Image.fromarray(img).save(p,quality=92); rows.append(f'{p}\t{t}')
open(f'{out}/list.tsv','w').write('\n'.join(rows)+'\n')
