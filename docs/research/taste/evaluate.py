import json, glob, os, sys, numpy as np, torch, random
root = sys.argv[1]
picks = json.load(open("/mnt/c/Users/isaac/AppData/Local/Temp/siftshot-e2e/picks.json"))
import re
def norm(p):
    p = (p or "").replace("\\", "/").lower()
    m = re.match(r"^/mnt/([a-z])/(.*)$", p)
    return f"{m.group(1)}:/{m.group(2)}" if m else p
picked = set(norm(p["original"]) for p in picks if p["original"])
z = np.load(f"{root}/emb.npz"); files = list(z["files"]); E = z["emb"]
key = {(f.split("/")[-2], os.path.splitext(f.split("/")[-1])[0].lower()): i for i, f in enumerate(files)}

rows = []   # (day, emb idx, picked, rel_sharp, log_sharp, bright, clip)
stacks = [] # (day, [row idx])
for f in sorted(glob.glob(f"{root}/cull/*.json")):
    day = os.path.basename(f)[:-5]
    try: r = json.load(open(f))
    except Exception: continue
    sh = r["shots"]; local = {}
    stack_of = {}
    for k, st in enumerate(r["stacks"]):
        for i in st["members"]: stack_of[i] = k
    for i, s in enumerate(sh):
        sig = s["signals"]
        k = (day, s["name"].lower())
        if not sig or k not in key: continue
        mx = max(sh[j]["signals"]["sharpness"] for j in r["stacks"][stack_of[i]]["members"]) if i in stack_of else sig["sharpness"]
        local[i] = len(rows)
        rows.append((day, key[k], norm(s["path"]) in picked, sig["sharpness"] / max(mx, 1e-6), np.log1p(sig["sharpness"]), sig["brightness"], sig["clipped_bright"] + sig["clipped_dark"]))
    for st in r["stacks"]:
        m = [local[i] for i in st["members"] if i in local]
        if len(m) > 1: stacks.append((day, m))
days = sorted(set(r[0] for r in rows))
y = np.array([r[2] for r in rows], dtype=np.float32)
X_emb = E[[r[1] for r in rows]]
X_sig = np.array([[r[3], r[4] / 10, r[5], r[6]] for r in rows], dtype=np.float32)
print(f"{len(rows)} shots, {int(y.sum())} picks, {len(days)} days, {len(stacks)} bursts")

def fit(X, y, l2=1e-3, steps=200):
    X = torch.tensor(X); yt = torch.tensor(y)
    w = torch.zeros(X.shape[1], requires_grad=True); b = torch.zeros(1, requires_grad=True)
    pos = yt.mean().clamp(1e-3, 0.999)
    weight = torch.where(yt > 0, 0.5 / pos, 0.5 / (1 - pos))
    opt = torch.optim.LBFGS([w, b], max_iter=steps, line_search_fn="strong_wolfe")
    def closure():
        opt.zero_grad()
        z = X @ w + b
        loss = (torch.nn.functional.binary_cross_entropy_with_logits(z, yt, weight=weight)) + l2 * (w * w).sum()
        loss.backward(); return loss
    opt.step(closure)
    return lambda Xn: (torch.tensor(Xn) @ w + b).detach().numpy()

scores = {"sharpness": X_sig[:, 0].copy(), "taste": np.zeros(len(rows)), "taste+sharp": np.zeros(len(rows))}
day_arr = np.array([r[0] for r in rows])
for d in days:  # leave one day out
    tr, te = day_arr != d, day_arr == d
    for name, X in (("taste", X_emb), ("taste+sharp", np.hstack([X_emb, X_sig]))):
        scores[name][te] = fit(X[tr], y[tr])(X[te])

mixed = [m for d, m in stacks if 0 < y[m].sum() < len(m)]
rnd = np.mean([y[m].mean() for m in mixed])
print(f"bursts where you picked some but not all: {len(mixed)}")
print(f"  random choice        {100*rnd:5.1f}%")
for name, s in scores.items():
    hit = np.mean([y[m][np.argmax(s[m])] for m in mixed])
    print(f"  {name:20} {100*hit:5.1f}%  best-of-burst = your pick")
# Ranking quality per day: share of your picks in the model's top-k (k = your number of picks)
for name, s in scores.items():
    prec = []
    for d in days:
        idx = np.where(day_arr == d)[0]; k = int(y[idx].sum())
        if k == 0 or k == len(idx): continue
        top = idx[np.argsort(-s[idx])[:k]]
        prec.append(y[top].mean())
    print(f"  {name:20} {100*np.mean(prec):5.1f}%  of the day's top-k suggestions are your picks (k = your count; random {100*y.mean():.0f}%)")

# ---- Pairwise "A over B within the same burst" model (learning to rank) ----
def pairs_for(days_set):
    Xp, yp = [], []
    for d, m in stacks:
        if d not in days_set or not (0 < y[m].sum() < len(m)): continue
        pos = [i for i in m if y[i] > 0]; neg = [i for i in m if y[i] == 0]
        for a in pos:
            for b in neg:
                f = np.hstack([X_emb[a] - X_emb[b], X_sig[a] - X_sig[b]])
                Xp.append(f); yp.append(1.0); Xp.append(-f); yp.append(0.0)
    return np.array(Xp, dtype=np.float32), np.array(yp, dtype=np.float32)
Xall = np.hstack([X_emb, X_sig]).astype(np.float32)
hits = []
for d in days:
    Xp, yp = pairs_for(set(days) - {d})
    if not len(Xp): continue
    model = fit(Xp, yp, l2=1e-2)
    for dd, m in stacks:
        if dd != d or not (0 < y[m].sum() < len(m)): continue
        s = model(Xall[m])  # linear: score(a) - score(b) = w·(a-b), so per-frame scores rank the burst
        hits.append(y[m][np.argmax(s)])
print(f"  {'pairwise (burst)':20} {100*np.mean(hits):5.1f}%  best-of-burst = your pick  ({len(hits)} bursts)")

# ---- Face features (YuNet + SigLIP 2 on the face crop) ----
fz = np.load(f"{root}/faces.npz"); fidx = {f: i for i, f in enumerate(fz["files"])}
F = np.zeros((len(rows), 7), dtype=np.float32)
for r_i, r in enumerate(rows):
    f = files[r[1]]
    if f in fidx: F[r_i] = fz["feats"][fidx[f]]
F_feat = np.column_stack([F[:, 0] > 0, np.log1p(F[:, 2]), np.log1p(F[:, 3]), F[:, 4] * 10, F[:, 5] * 10, F[:, 6] * 10, np.sqrt(F[:, 1])]).astype(np.float32)
def burst_rel(col):  # value minus the burst's max: "how far from the best in its burst"
    out = np.zeros(len(rows), dtype=np.float32)
    for d, m in stacks:
        out[m] = col[m] - col[m].max()
    return out
R = np.column_stack([burst_rel(F_feat[:, i]) for i in range(F_feat.shape[1])])
mixed_b = [(d, m) for d, m in stacks if 0 < y[m].sum() < len(m)]
for name, col in [("face sharpness", F_feat[:, 1]), ("eyes open", F_feat[:, 3]), ("smiling", F_feat[:, 4]), ("face looks sharp", F_feat[:, 5]),
                  ("eyes + face sharp", F_feat[:, 3] + F_feat[:, 1])]:
    print(f"  {name:20} {100*np.mean([y[m][np.argmax(col[m])] for d, m in mixed_b]):5.1f}%  best-of-burst (rule)")
Xall2 = np.hstack([X_emb, X_sig, F_feat, R]).astype(np.float32)
def pairs2(days_set):
    Xp, yp = [], []
    for d, m in mixed_b:
        if d not in days_set: continue
        for a in [i for i in m if y[i] > 0]:
            for b in [i for i in m if y[i] == 0]:
                f = Xall2[a] - Xall2[b]; Xp += [f, -f]; yp += [1.0, 0.0]
    return np.array(Xp, dtype=np.float32), np.array(yp, dtype=np.float32)
hits, hits_face = [], []
for d in days:
    Xp, yp = pairs2(set(days) - {d})
    model = fit(Xp, yp, l2=1e-2)
    for dd, m in mixed_b:
        if dd != d: continue
        h = y[m][np.argmax(model(Xall2[m]))]; hits.append(h)
        if F[m, 0].max() > 0: hits_face.append(h)
print(f"  {'pairwise + faces':20} {100*np.mean(hits):5.1f}%  best-of-burst  (bursts with faces: {100*np.mean(hits_face):.1f}% of {len(hits_face)})")
