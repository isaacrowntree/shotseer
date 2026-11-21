import sys, numpy as np
d=np.array([[float(x) for x in l.split("\t")[1:]] for l in open(sys.argv[1])])
gt,roll,pitch,unc=d.T
for s in (1,-1):
    e=np.abs(s*roll-gt); print(f"sign {s:+d}: median err {np.median(e):.2f}°  ≤0.5° {np.mean(e<=.5):.0%}  ≤1° {np.mean(e<=1):.0%}")
s = 1 if np.median(np.abs(roll-gt)) < np.median(np.abs(-roll-gt)) else -1
pred=s*roll; e=np.abs(pred-gt); base=np.abs(gt)
print(f"doing nothing: median {np.median(base):.2f}°  ≤0.5° {np.mean(base<=.5):.0%}  ≤1° {np.mean(base<=1):.0%}")
print("by confidence (roll uncertainty):")
for q in (100, 75, 50, 25):
    t=np.percentile(unc,q); m=unc<=t
    print(f"  most confident {q:3d}% (unc≤{t:.2f}°): n={m.sum():3d} median err {np.median(e[m]):.2f}° vs nothing {np.median(base[m]):.2f}°  ≤0.5° {np.mean(e[m]<=.5):.0%}  made worse {np.mean(e[m]>base[m]+0.25):.0%}")
print("pearson r", np.corrcoef(pred,gt)[0,1])
