import sys, os, io, glob, subprocess, numpy as np, rawpy, scipy.sparse as sp, scipy.sparse.linalg as spl
from PIL import Image
from skimage.color import deltaE_ciede2000, rgb2lab
root = sys.argv[1]; LIB = sys.argv[2]  # a year folder of the library, e.g. <library>/2026
styles = {}
for line in open(f"{root}/styles.tsv"):
    c = line.rstrip("\n").split("\t")
    if len(c) >= 4 and c[2] == "Off": styles.setdefault(c[1], []).append(os.path.join(LIB, os.path.basename(c[3]), c[0]))
SIZE = (438, 292)
def pair(path):
    cache = f"{root}/data/{os.path.basename(path)}.npz"
    if os.path.exists(cache):
        z = np.load(cache); return z["x"], z["y"]
    with rawpy.imread(path) as r:
        lin = r.postprocess(gamma=(1, 1), no_auto_bright=True, output_bps=16, use_camera_wb=True,
                            output_color=rawpy.ColorSpace.ProPhoto, half_size=True, user_flip=0)
    jpg = subprocess.run(["exiftool", "-b", "-JpgFromRaw", path], capture_output=True).stdout
    tgt = Image.open(io.BytesIO(jpg)).convert("RGB")
    x = np.asarray(Image.fromarray((lin / 256).astype(np.uint8) if False else lin.astype(np.float32)).resize(SIZE, Image.BOX) if False else None)
    # area-average downscale in float
    def down(a, size):
        h, w = a.shape[:2]; th, tw = size[1], size[0]
        a = a[: h - h % th, : w - w % tw] if (h % th or w % tw) else a
        return a.reshape(th, a.shape[0] // th, tw, a.shape[1] // tw, 3).mean(axis=(1, 3))
    x = down(lin.astype(np.float32) / 65535.0, SIZE)
    y = down(np.asarray(tgt.resize((SIZE[0] * 8, SIZE[1] * 8), Image.BOX), dtype=np.float32) / 255.0, SIZE)
    # central 80% (lens corrections differ at the edges)
    cy, cx = int(SIZE[1] * 0.1), int(SIZE[0] * 0.1)
    x, y = x[cy:-cy, cx:-cx].reshape(-1, 3), y[cy:-cy, cx:-cx].reshape(-1, 3)
    np.savez(cache, x=x, y=y); return x, y
N = 17
def enc(x): return np.clip(np.power(np.clip(x, 0, None) * 1.0, 1 / 2.4), 0, 1) * (N - 1)
def design(x):
    u = enc(x); i0 = np.minimum(np.floor(u).astype(int), N - 2); f = u - i0
    rows, cols, vals = [], [], []
    n = len(x)
    for dx in (0, 1):
        for dy in (0, 1):
            for dz in (0, 1):
                w = (f[:, 0] if dx else 1 - f[:, 0]) * (f[:, 1] if dy else 1 - f[:, 1]) * (f[:, 2] if dz else 1 - f[:, 2])
                idx = (i0[:, 0] + dx) * N * N + (i0[:, 1] + dy) * N + (i0[:, 2] + dz)
                rows.append(np.arange(n)); cols.append(idx); vals.append(w)
    return sp.csr_matrix((np.concatenate(vals), (np.concatenate(rows), np.concatenate(cols))), shape=(n, N ** 3))
def smooth():
    r, c, v = [], [], []; k = 0
    for i in range(N):
        for j in range(N):
            for l in range(N):
                for (a, b, d) in ((1, 0, 0), (0, 1, 0), (0, 0, 1)):
                    if i + a < N and j + b < N and l + d < N:
                        r += [k, k]; c += [i * N * N + j * N + l, (i + a) * N * N + (j + b) * N + (l + d)]; v += [1, -1]; k += 1
    return sp.csr_matrix((v, (r, c)), shape=(k, N ** 3))
L = smooth()
print(f"{'look':10} {'train':>5} {'test':>4}  ΔE2000 median   p95   (identity baseline median)")
for look in ["VV2", "IN", "FL", "Standard", "SH"]:
    files = sorted(styles.get(look, []))
    if len(files) < 8: continue
    rng = np.random.default_rng(0); files = [str(f) for f in rng.permutation(files)][:24]
    test, train = files[:6], files[6:]
    X = []; Y = []
    for f in train:
        try: x, y = pair(f); X.append(x); Y.append(y)
        except Exception as e: print("skip", f, e)
    X = np.concatenate(X); Y = np.concatenate(Y)
    A = design(X); lam = 0.3
    M = sp.vstack([A, lam * L]).tocsr()
    lut = np.stack([spl.lsqr(M, np.concatenate([Y[:, ch], np.zeros(L.shape[0])]), atol=1e-6, btol=1e-6, iter_lim=400)[0] for ch in range(3)], 1)
    des, base = [], []
    for f in test:
        x, y = pair(f)
        pred = np.clip(design(x) @ lut, 0, 1)
        ident = np.clip(np.power(np.clip(x, 0, 1), 1 / 2.2), 0, 1)  # naive neutral render for reference
        lab_t = rgb2lab(y.reshape(-1, 1, 3)); des.append(deltaE_ciede2000(lab_t, rgb2lab(pred.reshape(-1, 1, 3))).ravel())
        base.append(deltaE_ciede2000(lab_t, rgb2lab(ident.reshape(-1, 1, 3))).ravel())
    d = np.concatenate(des); b = np.concatenate(base)
    print(f"{look:10} {len(train):5} {len(test):4}  {np.median(d):6.2f}        {np.percentile(d, 95):5.2f}   ({np.median(b):.1f})", flush=True)
    np.save(f"{root}/lut_{look}.npy", lut)
