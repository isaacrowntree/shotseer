# thumbsheet.py preds.tsv out.png [max]: grid of thumbnails of photos with an answer, labelled with it
import sys
from PIL import Image, ImageDraw
rows=[l.rstrip('\n').split('\t') for l in open(sys.argv[1])]
rows=[r for r in rows if len(r)>1 and r[1]][: int(sys.argv[3]) if len(sys.argv)>3 else 30]
T=220; cols=6; sheet=Image.new('RGB',(cols*T,((len(rows)+cols-1)//cols)*(T+14)),(25,25,25)); d=ImageDraw.Draw(sheet)
for i,r in enumerate(rows):
    im=Image.open(r[0]).convert('RGB'); im.thumbnail((T,T)); X,Y=(i%cols)*T,(i//cols)*(T+14)
    sheet.paste(im,(X,Y+14)); d.text((X+2,Y+1),f"{float(r[1]):+.2f}  "+r[0].split('/')[-1][:14],fill=(240,240,240))
    # draw the level line the answer implies: a horizontal reference rotated by -angle
    import math
    a=math.radians(float(r[1])); cx,cy=X+im.width/2,Y+14+im.height/2; L=im.width/2
    d.line([(cx-L*math.cos(a),cy+L*math.sin(a)),(cx+L*math.cos(a),cy-L*math.sin(a))],fill=(255,60,60),width=1)
sheet.save(sys.argv[2]); print(len(rows))
