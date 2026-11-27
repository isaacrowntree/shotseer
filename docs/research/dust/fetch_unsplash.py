import sys,os,urllib.request,concurrent.futures as cf
sel,outdir=sys.argv[1],sys.argv[2]; os.makedirs(outdir,exist_ok=True)
jobs=[]
for l in open(sel):
    k,pid,url,w,h,*_=l.rstrip('\n').split('\t')
    if k.startswith('dust'):
        q='h=4000' if int(h)>int(w) else 'w=4000'; q+='&q=92&fm=jpg'
    else: q='w=1600&q=85&fm=jpg'
    jobs.append((f'{outdir}/{pid}.jpg', f'{url}?{q}'))
def get(j):
    import time
    for t in range(5):
        try: return get1(j)
        except Exception as e: err=e; time.sleep(5)
    print('FAIL',j[1],err,flush=True); return 0
def get1(j):
    p,u=j
    if os.path.exists(p) and os.path.getsize(p)>10000: return 0
    req=urllib.request.Request(u,headers={'User-Agent':'research-eval'})
    d=urllib.request.urlopen(req,timeout=120).read()
    if d[:2]!=b'\xff\xd8': raise ValueError('not jpeg '+u)
    open(p+'.tmp','wb').write(d); os.replace(p+'.tmp',p); return len(d)
with cf.ThreadPoolExecutor(6) as ex:
    n=0
    for j,f in zip(jobs,ex.map(lambda j: (lambda: get(j))() if True else 0, jobs)):
        n+=f
print('bytes',n)
