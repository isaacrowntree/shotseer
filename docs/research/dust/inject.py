"""Inject physically plausible sensor dust into real photos, with ground truth.

A speck is a particle on the sensor's cover glass. Its shadow on the photosites is the particle's
footprint (a disc, or a thin hair) convolved with the cone of light through the aperture: a uniform
disc of radius b = k / N px (k grows with the particle's height above the photosites, N is the
f-number). So narrow apertures give small dark specks, wide ones broad faint blobs whose darkening x
area stays constant: radius ~ sqrt(a^2 + (k/N)^2). The shadow multiplies linear light:
    linear_out = linear_in * (1 - opacity * (footprint (*) disc_b))

Every photo of a "day" is one body: same sensor size, the same specks at the same sensor positions,
its own f-number (from the source photo's EXIF), some stored as portraits (EXIF orientation 6, the
pixels in sensor orientation). Writes <out>/<day>/*.jpg (dusted), <out>/<day>-clean/*.jpg (the same
pipeline without dust, the reference for removal) and <out>/<day>.gt.json.

  python3 -I inject.py <selection.tsv> <images-dir> <out-dir> [--seed 1] [--days dustA,dustB]

selection.tsv rows: day, photo id, url, width, height, f-number, make, model, description
(images-dir/<photo id>.jpg). Dataset images are untrusted input: read only through Pillow.
"""
import argparse, json, os, sys
import numpy as np
from PIL import Image, TiffImagePlugin
from scipy.signal import fftconvolve

W, H = 4000, 2667  # sensor (landscape), px
BODY = ("EVALCAM", "Dust Body 1", "EV0001")


def srgb_to_lin(v):
    return np.where(v <= 0.04045, v / 12.92, ((v + 0.055) / 1.055) ** 2.4)


def lin_to_srgb(v):
    v = np.clip(v, 0, None)
    return np.where(v <= 0.0031308, v * 12.92, 1.055 * v ** (1 / 2.4) - 0.055)


def disc(r, ss=4):
    """Antialiased uniform disc of radius r (px), normalised to sum 1."""
    n = int(np.ceil(r)) + 1
    g = -n - 0.5 + (np.arange((2 * n + 1) * ss) + 0.5) / ss
    y, x = np.meshgrid(g, g, indexing="ij")
    m = ((x * x + y * y) <= r * r).astype(np.float64)
    size = 2 * n + 1  # block-average the supersampled mask down to px
    m = m[: size * ss, : size * ss].reshape(size, ss, size, ss).mean((1, 3))
    return m / max(m.sum(), 1e-12)


def footprint(sp, pad):
    """Particle footprint (opacity per px) on a patch centred on the speck, size 2*pad+1."""
    n = 2 * pad + 1
    ss = 4
    g = (np.arange(n * ss) + 0.5) / ss - pad - 0.5  # px offsets from centre pixel centre
    y, x = np.meshgrid(g, g, indexing="ij")
    fx, fy = sp["x"] * W % 1, sp["y"] * H % 1  # subpixel offset of the centre
    x, y = x - (fx - 0.5), y - (fy - 0.5)
    if sp["kind"] == "hair":
        # a gently curved thin fibre: points along a quadratic arc
        t = np.linspace(-0.5, 0.5, 400)
        L, c, th = sp["length"], sp["curve"], sp["theta"]
        px, py = t * L, c * L * (t * t - 0.25)
        cx, cy = px * np.cos(th) - py * np.sin(th), px * np.sin(th) + py * np.cos(th)
        d = np.full(x.shape, 1e9)
        for i in range(0, len(t), 4):
            d = np.minimum(d, np.hypot(x - cx[i], y - cy[i]))
        m = (d <= sp["width"] / 2).astype(np.float64)
    else:
        m = (np.hypot(x, y) <= sp["a"]).astype(np.float64)
    m = m.reshape(n, ss, n, ss).mean((1, 3))
    return m * sp["opacity"]


def attenuation(sp, fnum):
    """(patch, x0, y0): darkening share per px, in sensor px, for one speck at f-number fnum."""
    b = sp["k"] / fnum
    ext = sp["a"] if sp["kind"] != "hair" else sp["length"] / 2 + sp["width"]
    pad = int(np.ceil(ext + b)) + 3
    f = footprint(sp, pad)
    a = fftconvolve(f, disc(b), mode="same")
    a = np.clip(a, 0, 1)
    x0 = int(np.floor(sp["x"] * W)) - pad
    y0 = int(np.floor(sp["y"] * H)) - pad
    return a, x0, y0


def make_specks(rng):
    sp = []
    # ordinary specks: small particles at different heights
    for i in range(14):
        sp.append(dict(kind="speck", x=rng.uniform(0.06, 0.94), y=rng.uniform(0.06, 0.94), a=float(rng.uniform(1.2, 5.0)),
                       opacity=float(rng.uniform(0.35, 0.95)), k=float(rng.uniform(25, 70))))
    # two opaque clumps
    for i in range(2):
        sp.append(dict(kind="opaque", x=rng.uniform(0.1, 0.9), y=rng.uniform(0.1, 0.9), a=float(rng.uniform(6, 9)), opacity=1.0,
                       k=float(rng.uniform(20, 35))))
    # two hairs
    for i in range(2):
        sp.append(dict(kind="hair", x=rng.uniform(0.15, 0.85), y=rng.uniform(0.15, 0.85), a=0.0, opacity=0.9,
                       length=float(rng.uniform(50, 140)), width=float(rng.uniform(1.0, 2.0)), curve=float(rng.uniform(-0.3, 0.3)),
                       theta=float(rng.uniform(0, np.pi)), k=float(rng.uniform(15, 30))))
    # one speck hard against the frame edge
    sp.append(dict(kind="speck", x=0.012, y=rng.uniform(0.2, 0.8), a=3.0, opacity=0.8, k=40.0))
    for i, s in enumerate(sp):
        s["id"] = i
        s["x"], s["y"] = float(s["x"]), float(s["y"])
    return sp


def to_upright(x, y, o):
    return {2: (1 - x, y), 3: (1 - x, 1 - y), 4: (x, 1 - y), 5: (y, x), 6: (1 - y, x), 7: (1 - y, 1 - x), 8: (y, 1 - x)}.get(o, (x, y))


def smooth_share(lum, cx, cy, half=33):
    """Share of a (2*half+1)^2 window around (cx, cy) whose fine gradient is under 2 % (dust.rs's idea)."""
    y0, y1 = max(cy - half, 1), min(cy + half + 1, lum.shape[0] - 1)
    x0, x1 = max(cx - half, 1), min(cx + half + 1, lum.shape[1] - 1)
    p = lum[y0 - 1 : y1 + 1, x0 - 1 : x1 + 1]
    gx = np.abs(p[1:-1, 2:] - p[1:-1, :-2]) / 2
    gy = np.abs(p[2:, 1:-1] - p[:-2, 1:-1]) / 2
    rel = np.hypot(gx, gy) / np.maximum(p[1:-1, 1:-1], 1e-3)
    return float((rel < 0.02).mean())


def load_sensor(path, portrait):
    im = Image.open(path)
    im.draft("RGB", (W, W))
    im = im.convert("RGB")
    tw, th = (H, W) if portrait else (W, H)
    s = max(tw / im.width, th / im.height)
    im = im.resize((max(tw, round(im.width * s)), max(th, round(im.height * s))), Image.LANCZOS)
    l, t = (im.width - tw) // 2, (im.height - th) // 2
    im = im.crop((l, t, l + tw, t + th))
    if portrait:
        im = im.transpose(Image.ROTATE_90)  # stored in sensor orientation; EXIF 6 turns it upright
    return np.asarray(im, dtype=np.float64) / 255.0


def save(arr, path, fnum, orient, when):
    im = Image.fromarray(np.clip(np.round(arr * 255), 0, 255).astype(np.uint8))
    ex = Image.Exif()
    ex[0x010F], ex[0x0110], ex[0x0112] = BODY[0], BODY[1], orient
    sub = ex.get_ifd(0x8769)
    sub[0x829D] = TiffImagePlugin.IFDRational(round(fnum * 10), 10)
    sub[0x9003] = when
    sub[0xA431] = BODY[2]
    im.save(path, quality=95, subsampling=0, exif=ex.tobytes())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("selection")
    ap.add_argument("images")
    ap.add_argument("out")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--days", default="dustA,dustB")
    a = ap.parse_args()
    rng = np.random.default_rng(a.seed)
    specks = make_specks(rng)
    rows = [l.rstrip("\n").split("\t") for l in open(a.selection)]
    for day in a.days.split(","):
        sel = [r for r in rows if r[0] == day and os.path.exists(os.path.join(a.images, r[1] + ".jpg"))]
        dd, cd = os.path.join(a.out, day), os.path.join(a.out, day + "-clean")
        os.makedirs(dd, exist_ok=True)
        os.makedirs(cd, exist_ok=True)
        gt = dict(sensor=[W, H], body=" ".join(BODY), specks=specks, photos=[])
        t = 9 * 3600
        for i, r in enumerate(sel):
            portrait = int(r[4]) > int(r[3])
            fnum = float(r[5]) if r[5] else 8.0
            img = load_sensor(os.path.join(a.images, r[1] + ".jpg"), portrait)
            lin = srgb_to_lin(img)
            lum = lin @ np.array([0.2126, 0.7152, 0.0722])
            T = np.ones((H, W))
            hits = []
            for s in specks:
                p, x0, y0 = attenuation(s, fnum)
                ys, xs = slice(max(y0, 0), min(y0 + p.shape[0], H)), slice(max(x0, 0), min(x0 + p.shape[1], W))
                pp = p[ys.start - y0 : ys.stop - y0, xs.start - x0 : xs.stop - x0]
                T[ys, xs] *= 1 - pp
                depth = float(p.max())
                r_half = float(np.sqrt((p >= depth / 2).sum() / np.pi))
                cx, cy = int(s["x"] * W), int(s["y"] * H)
                ux, uy = to_upright(s["x"], s["y"], 6 if portrait else 1)
                bg = float(np.median(lum[max(cy - 40, 0) : cy + 41, max(cx - 40, 0) : cx + 41]))
                hits.append(dict(id=s["id"], depth=depth, r_px=r_half, r=r_half / W, ux=ux, uy=uy,
                                 smooth=smooth_share(lum, cx, cy), bg=bg, clipped=bool(bg > 0.9 or bg < 0.01)))
            dusted = lin * T[..., None]
            t += int(rng.uniform(40, 400))
            when = f"2026:11:20 {t // 3600:02d}:{t // 60 % 60:02d}:{t % 60:02d}"
            name = f"DSC{i + 1:05d}.jpg"
            o = 6 if portrait else 1
            save(lin_to_srgb(dusted), os.path.join(dd, name), fnum, o, when)
            save(img, os.path.join(cd, name), fnum, o, when)
            gt["photos"].append(dict(name=name, source=r[1], fnumber=fnum, orientation=o, hits=hits))
            print(day, name, f"f/{fnum}", "portrait" if portrait else "", flush=True)
        json.dump(gt, open(os.path.join(a.out, day + ".gt.json"), "w"), indent=1)


if __name__ == "__main__":
    sys.exit(main())
