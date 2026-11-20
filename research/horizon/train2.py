import sys, os, numpy as np, torch, torch.nn as nn, torchvision, kornia, random, time
from PIL import Image
torch.backends.cudnn.enabled = False
S = sys.argv[1]; dev = "cuda"
rows = [l.rstrip("\n").split("\t") for l in open(f"{S}/all_index.tsv")]
days = sorted({os.path.dirname(r[1]) for r in rows}); random.Random(0).shuffle(days)
test_days = set(days[: len(days) // 5])
def load(path, side=512):
    im = Image.open(path).convert("RGB"); w, h = im.size; s = min(w, h)
    im = im.crop(((w - s) // 2, (h - s) // 2, (w + s) // 2, (h + s) // 2)).resize((side, side), Image.BILINEAR)
    return np.asarray(im)
cache = f"{S}/data512.npy.npz"
if os.path.exists(cache):
    z = np.load(cache); L, A, G, T = z["L"], z["A"], z["G"], z["T"]
else:
    L, A, G, T = [], [], [], []
    for i, p, gt, _ in rows:
        try: L.append(load(f"{S}/level/{i}.jpg")); A.append(load(f"{S}/all/{i}.jpg"))
        except Exception: continue
        G.append(float(gt)); T.append(os.path.dirname(p) in test_days)
    L, A, G, T = np.stack(L), np.stack(A), np.array(G, np.float32), np.array(T)
    np.savez(cache, L=L, A=A, G=G, T=T)
print("train", (~T).sum(), "test", T.sum(), flush=True)
mean = torch.tensor([0.485, 0.456, 0.406], device=dev).view(1, 3, 1, 1); std = torch.tensor([0.229, 0.224, 0.225], device=dev).view(1, 3, 1, 1)
C = 224; R = 448  # central 448 px region (safe for 8° rotation of 512), downsampled 2x
def prep(x, ang=None, jitter=False):
    x = torch.from_numpy(x).to(dev).permute(0, 3, 1, 2).float() / 255
    if ang is not None: x = kornia.geometry.rotate(x, ang, mode="bicubic")
    o = (x.shape[-1] - R) // 2
    if jitter:
        dx, dy = np.random.randint(-12, 13, 2); x = x[..., o + dy : o + dy + R, o + dx : o + dx + R]
    else: x = x[..., o : o + R, o : o + R]
    # Same pipeline for every image, tilted or not: blur + area downsample hides the pixel/JPEG grid,
    # so the model can only read the tilt from the scene.
    x = kornia.filters.gaussian_blur2d(x, (5, 5), (1.0, 1.0))
    x = torch.nn.functional.interpolate(x, size=(C, C), mode="area")
    if jitter: x = x + 0.01 * torch.randn_like(x)
    return (x - mean) / std
m = torchvision.models.convnext_tiny(weights="DEFAULT"); m.classifier[2] = nn.Linear(768, 1); m = m.to(dev)
opt = torch.optim.AdamW(m.parameters(), lr=2e-4, weight_decay=0.05)
tr = np.where(~T)[0]; te = np.where(T)[0]
EPOCHS = int(sys.argv[2]) if len(sys.argv) > 2 else 12; B = 48
sched = torch.optim.lr_scheduler.OneCycleLR(opt, max_lr=2e-4, total_steps=EPOCHS * (len(tr) // B))
scaler = torch.amp.GradScaler()
def predict(X):
    m.eval(); out = []
    with torch.no_grad(), torch.autocast("cuda", dtype=torch.bfloat16):
        for k in range(0, len(X), 64):
            x = prep(X[k : k + 64]); p1 = m(x).float().squeeze(1); p2 = -m(torch.flip(x, [-1])).float().squeeze(1)
            out.append(torch.stack([p1, p2], 1).cpu())
    m.train(); return torch.cat(out).numpy()
for ep in range(EPOCHS):
    np.random.shuffle(tr); t0 = time.time(); tot = 0
    for k in range(0, len(tr) - B + 1, B):
        idx = np.sort(tr[k : k + B])
        th = np.where(np.random.rand(B) < 0.6, np.random.normal(0, 1.5, B), np.random.uniform(-8, 8, B)).astype(np.float32)
        flip = np.random.rand(B) < 0.5
        th_t = torch.from_numpy(th).to(dev)
        x = prep(L[idx], th_t, jitter=True)
        f = torch.from_numpy(flip).to(dev)
        x = torch.where(f.view(-1, 1, 1, 1), torch.flip(x, [-1]), x); y = torch.where(f, -th_t, th_t)
        x = x * (0.8 + 0.4 * torch.rand(B, 1, 1, 1, device=dev))
        with torch.autocast("cuda", dtype=torch.bfloat16):
            loss = nn.functional.smooth_l1_loss(m(x).float().squeeze(1), y)
        opt.zero_grad(); loss.backward(); opt.step(); sched.step(); tot += loss.item()
    P = predict(A[te]); pred = P.mean(1); gt = G[te]
    c = 1 if np.median(np.abs(pred - gt)) < np.median(np.abs(-pred - gt)) else -1
    e = np.abs(c * pred - gt)
    print(f"ep {ep} loss {tot / (len(tr) // B):.3f} test median err {np.median(e):.2f}° (nothing {np.median(np.abs(gt)):.2f}°) sign {c} {time.time() - t0:.0f}s", flush=True)
torch.save(m.state_dict(), f"{S}/level_convnext.pt")
P = predict(A[te]); np.save(f"{S}/test_pred.npy", P); np.save(f"{S}/test_gt.npy", G[te])
