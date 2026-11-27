import csv,re,random,sys
csv.field_size_limit(10**8)
src=sys.argv[1]; out=sys.argv[2]
r=list(csv.DictReader(open(src),delimiter='\t',quoting=csv.QUOTE_NONE))
def F(v):
    try: return float(v.replace(',','.'))
    except Exception: return None
for x in r: x['exif_aperture_value']=str(F(x['exif_aperture_value']) or '') if F(x['exif_aperture_value']) and 0.9<F(x['exif_aperture_value'])<45 else ''
def txt(x): return (x['ai_description']+' '+x['photo_description']).lower()
def has(x,*w): return any(re.search(r'\b'+k+r'\b',txt(x)) for k in w)
people=('woman','man','person','people','girl','boy','men','women','child','couple','bride','groom')
rnd=random.Random(7)
W=lambda x:int(x['photo_width'] or 0); A=lambda x:float(x['photo_aspect_ratio'] or 0)
sel=[]
# dust day A: landscape-format, sky/sea/wall, no people, aperture known
a=[x for x in r if W(x)>=4000 and 1.3<A(x)<1.8 and x['exif_aperture_value'] and has(x,'sky','ocean','sea','beach','lake','clouds','building','wall') and not has(x,*people)]
rnd.shuffle(a)
# spread apertures: 8 wide (<5), 16 narrow (>=5)
wide=[x for x in a if F(x['exif_aperture_value'])<5][:8]; narrow=[x for x in a if F(x['exif_aperture_value'])>=5][:16]
for x in wide+narrow: sel.append(('dustA',x))
# portrait-format sky photos for orientation-6 frames
p=[x for x in r if int(x['photo_height'] or 0)>=4000 and 0.6<A(x)<0.75 and x['exif_aperture_value'] and F(x['exif_aperture_value'])>=5 and has(x,'sky','ocean','sea','beach','lake','clouds') and not has(x,*people)]
rnd.shuffle(p)
for x in p[:6]: sel.append(('dustA',x))
# dust day B: people
b=[x for x in r if W(x)>=4000 and 1.3<A(x)<1.8 and x['exif_aperture_value'] and has(x,*people)]
rnd.shuffle(b)
for x in b[:24]: sel.append(('dustB',x))
# horizon: sea/lake horizons (will be checked by eye), any orientation
h=[x for x in r if has(x,'horizon','ocean','sea','seascape') and W(x)>=1600 and not has(x,*people)]
rnd.shuffle(h)
for x in h[:120]: sel.append(('horizon',x))
# should-do-nothing: people, no horizon words
n=[x for x in r if has(x,*people) and not has(x,'horizon','ocean','sea','beach','lake')]
rnd.shuffle(n)
for x in n[:150]: sel.append(('people',x))
with open(out,'w') as f:
    for k,x in sel:
        f.write('\t'.join([k,x['photo_id'],x['photo_image_url'],x['photo_width'],x['photo_height'],x['exif_aperture_value'],x['exif_camera_make'],x['exif_camera_model'],x['ai_description'].replace('\t',' ')])+'\n')
print(len(sel))
