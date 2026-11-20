import sys, io, subprocess, numpy as np, rawpy, os
from PIL import Image, ImageDraw
exec(open("fit.py").read().split("N = 17")[0].split("SIZE = ")[0])  # styles
N = 17
def enc(x): return np.clip(np.power(np.clip(x, 0, None), 1 / 2.4), 0, 1) * (N - 1)
def apply(lut, x):
    u = enc(x); i0 = np.minimum(np.floor(u).astype(int), N - 2); f = u - i0
    out = np.zeros_like(x)
    for dx in (0, 1):
        for dy in (0, 1):
            for dz in (0, 1):
                w = (f[:, 0] if dx else 1 - f[:, 0]) * (f[:, 1] if dy else 1 - f[:, 1]) * (f[:, 2] if dz else 1 - f[:, 2])
                idx = (i0[:, 0] + dx) * N * N + (i0[:, 1] + dy) * N + (i0[:, 2] + dz)
                out += w[:, None] * lut[idx]
    return np.clip(out, 0, 1)
rows = []
for look in ["VV2", "IN"]:
    files = sorted(styles[look]); rng = np.random.default_rng(0); test = [str(f) for f in rng.permutation(files)][:6]
    path = test[1]; lut = np.load(f"lut_{look}.npy")
    with rawpy.imread(path) as r:
        lin = r.postprocess(gamma=(1, 1), no_auto_bright=True, output_bps=16, use_camera_wb=True, output_color=rawpy.ColorSpace.ProPhoto, half_size=True, user_flip=0)
    h, w = lin.shape[:2]; lin = lin[: h - h % 4, : w - w % 4].astype(np.float32).reshape(h // 4, 4, w // 4, 4, 3).mean(axis=(1, 3)) / 65535
    pred = apply(lut, lin.reshape(-1, 3)).reshape(lin.shape)
    tgt = Image.open(io.BytesIO(subprocess.run(["exiftool", "-b", "-JpgFromRaw", path], capture_output=True).stdout)).convert("RGB").resize((lin.shape[1], lin.shape[0]), Image.LANCZOS)
    a, b = tgt, Image.fromarray((pred * 255).astype(np.uint8))
    row = Image.new("RGB", (a.width * 2 + 8, a.height + 24), (20, 20, 20)); row.paste(a, (0, 24)); row.paste(b, (a.width + 8, 24))
    d = ImageDraw.Draw(row); d.text((6, 5), f"Sony in-camera {look} ({os.path.basename(path)})", fill=(230, 230, 230)); d.text((a.width + 14, 5), f"siftshot learned {look} from the RAW", fill=(255, 190, 80))
    rows.append(row)
W = max(r.width for r in rows); c = Image.new("RGB", (W, sum(r.height for r in rows)), (0, 0, 0)); y = 0
for r in rows: c.paste(r, (0, y)); y += r.height
c.save("compare.jpg", quality=88); print(c.size)
