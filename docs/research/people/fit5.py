import sys, numpy as np
rows=[l.rstrip('\n').split('\t') for l in open(sys.argv[1]) if l.strip()]
names=[r[0] for r in rows]
X=np.array([[float(v) for v in r[1:]] for r in rows])
V=X[:,:152].reshape(-1,76,2); Y=X[:,152:].reshape(-1,5,2)
# normalise each face: centre on Vision's centroid, rotate the eye line level, scale by spread
c=V.mean(1,keepdims=True)
Vc=V-c; Yc=Y-c
s=np.sqrt((Vc**2).sum((1,2))/76)[:,None,None]
Vc/=s; Yc/=s
train=np.array([n[0].upper()<='K' for n in names]); test=~train
print("faces", len(rows), "train", train.sum(), "test", test.sum())
W=np.zeros((5,76))
lam=float(sys.argv[2]) if len(sys.argv)>2 else 1e-3
iod=np.linalg.norm(Yc[:,1]-Yc[:,0],axis=1)[:,None]
keep=train.copy()
for it in range(4):
  for k in range(5):
    A=np.concatenate([Vc[keep,:,0],Vc[keep,:,1]],0)
    b=np.concatenate([Yc[keep,k,0],Yc[keep,k,1]],0)
    A=np.vstack([A, 1e3*np.ones((1,76))]); b=np.concatenate([b,[1e3]])
    W[k]=np.linalg.solve(A.T@A+lam*len(A)*np.eye(76), A.T@b)
  P=np.einsum('kj,njd->nkd',W,Vc)
  e=(np.sqrt(((P-Yc)**2).sum(2))/iod).max(1)
  keep=train & (e < max(0.15, 2.5*np.median(e[train])))
  print("iter",it,"kept",keep.sum(),"median max err",np.median(e[train]).round(3))
for k in []:
    # equations: sum_j w_j * V[:,j,d] = Y[:,k,d], d in x,y; plus sum w = 1 (heavy)
    A=np.concatenate([Vc[train,:,0],Vc[train,:,1]],0)
    b=np.concatenate([Yc[train,k,0],Yc[train,k,1]],0)
    A=np.vstack([A, 1e3*np.ones((1,76))]); b=np.concatenate([b,[1e3]])
    w=np.linalg.solve(A.T@A+lam*len(A)*np.eye(76), A.T@b)
    W[k]=w
P=np.einsum('kj,njd->nkd',W,Vc)
err=np.sqrt(((P-Yc)**2).sum(2))
# error relative to inter-ocular distance (YuNet)
iod=np.linalg.norm(Yc[:,1]-Yc[:,0],axis=1)[:,None]
print("sum w", W.sum(1))
r=err[test]/iod[test]
print("held-out error / iod per point: median", np.median(r,0).round(3), "p90", np.percentile(r,90,0).round(3))
print("train error / iod:", (err[train]/iod[train]).mean(0).round(3))
with open(sys.argv[3],'w') as f:
    f.write("const VISION_FIVE: &[[f32; 76]] = &[\n")
    for w in W: f.write("    [" + ", ".join(f"{x:.6}" for x in w) + "],\n")
    f.write("];\n")
