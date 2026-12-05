"""Dust evaluation on real photos with injected dust (see inject.py and eval-2026-11.md).

  # detection: runs `shotseer dust --json --no-save` on a day, timing and peak memory, scores vs ground truth
  python3 -I eval.py detect <shotseer-binary> <day-dir> <day.gt.json> [--out result.json]
  # removal baselines (no shotseer API needed): divide by the true shadow (oracle) or by the
  # shadow model shotseer's detection fitted (what dividing-out removal will do with those numbers)
  python3 -I eval.py baseline <day-dir> <day.gt.json> <detect.json> <out-dir> --mode oracle|fitted
  # removal quality of any upright renderings named like the day's photos (e.g. a develop export)
  python3 -I eval.py score <day-dir> <day.gt.json> <removed-dir> [--label NAME]
  # contact sheet of the worst/typical specks: clean | dusted | removed, per speck crop
  python3 -I eval.py sheet <day-dir> <day.gt.json> <removed-dir> <out.png>

All comparisons are in the upright photo (EXIF orientation applied), linear light for residuals and
CIELAB (D65) for colour differences. Untrusted images are only read through Pillow.
"""
import argparse, json, os, re, resource, subprocess, sys, time
import numpy as np
from PIL import Image, ImageDraw, ImageOps

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import inject as I  # noqa: E402

LN2 = np.log(2)


def upright(path):
    im = Image.open(path)
    o = im.getexif().get(0x0112, 1)
    return ImageOps.exif_transpose(im).convert("RGB"), o


def orient_plane(a, o):
    """Sensor-oriented plane → upright, like EXIF orientation (only 1, 3, 6, 8 used here)."""
    return {1: a, 3: a[::-1, ::-1], 6: np.rot90(a, -1), 8: np.rot90(a, 1)}.get(o, a)


def to_sensor(ux, uy, o):
    return {6: (uy, 1 - ux), 8: (1 - uy, ux), 3: (1 - ux, 1 - uy)}.get(o, (ux, uy))


def lab(rgb):
    """sRGB (0..1) → CIELAB D65."""
    lin = I.srgb_to_lin(rgb)
    m = np.array([[0.4124, 0.3576, 0.1805], [0.2126, 0.7152, 0.0722], [0.0193, 0.1192, 0.9505]])
    xyz = lin @ m.T / np.array([0.95047, 1.0, 1.08883])
    f = np.where(xyz > 0.008856, np.cbrt(xyz), 7.787 * xyz + 16 / 116)
    return np.stack([116 * f[..., 1] - 16, 500 * (f[..., 0] - f[..., 1]), 200 * (f[..., 1] - f[..., 2])], -1)


def shadow(gt, photo):
    """Darkening share per sensor px for one photo (the product of every speck's shadow) + per-speck patches."""
    W, H = gt["sensor"]
    T = np.ones((H, W))
    patches = []
    for s in gt["specks"]:
        p, x0, y0 = I.attenuation(s, photo["fnumber"])
        ys, xs = slice(max(y0, 0), min(y0 + p.shape[0], H)), slice(max(x0, 0), min(x0 + p.shape[1], W))
        T[ys, xs] *= 1 - p[ys.start - y0 : ys.stop - y0, xs.start - x0 : xs.stop - x0]
        patches.append((s, p, x0, y0))
    return 1 - T, patches


# ---------- detection ----------


def run_detect(binary, day):
    t0 = time.time()
    before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    # /usr/bin/time -l reports the child's own peak; ru_maxrss of children is a max over all children.
    p = subprocess.run(["/usr/bin/time", "-l", binary, "dust", day, "--json", "--no-save"], capture_output=True, text=True)
    secs = time.time() - t0
    m = re.search(r"(\d+)\s+maximum resident set size", p.stderr)
    peak = int(m.group(1)) if m else max(before, resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)
    if p.returncode != 0:
        raise SystemExit(p.stderr)
    return json.loads(p.stdout), secs, peak / 1e6


def gt_class(gt, s):
    """'findable': at least 3 photos where the speck is ≥ 1 % deep over a smooth, unclipped background."""
    good = [h for ph in gt["photos"] for h in ph["hits"] if h["id"] == s["id"] and h["depth"] >= 0.01 and h["smooth"] >= 0.6 and not h["clipped"]]
    edge = min(s["x"], s["y"], 1 - s["x"], 1 - s["y"]) < 0.02
    return "edge" if edge else ("findable" if len(good) >= 3 else "hard"), len(good)


def score_detect(gt, found):
    W, H = gt["sensor"]
    specks = [sp for b in found for d in [b] for sp in d["specks"]]
    used = set()
    rows = []
    for s in gt["specks"]:
        cls, n_good = gt_class(gt, s)
        rmax = max(h["r_px"] for ph in gt["photos"] for h in ph["hits"] if h["id"] == s["id"])
        best = None
        for j, d in enumerate(specks):
            dist = np.hypot((d["x"] - s["x"]) * W, (d["y"] - s["y"]) * H)
            if dist <= 4 + 1.5 * max(rmax, d["r"] * W) and (best is None or dist < best[1]):
                best = (j, dist)
        if best:
            used.add(best[0])
        rows.append(dict(id=s["id"], kind=s["kind"], cls=cls, good_photos=n_good, found=bool(best), err_px=best[1] if best else None,
                         det=specks[best[0]] if best else None))
    fps = [d for j, d in enumerate(specks) if j not in used]
    return rows, fps


def cmd_detect(a):
    gt = json.load(open(a.gt))
    days, secs, peak_mb = run_detect(a.binary, a.day)
    bodies = [b for d in days for b in d["bodies"]]
    rows, fps = score_detect(gt, bodies)
    n = len(gt["photos"])
    find = [r for r in rows if r["cls"] == "findable"]
    out = dict(day=a.day, photos=n, seconds=secs, per_photo_ms=1000 * secs / n, peak_mb=peak_mb,
               recall_findable=f"{sum(r['found'] for r in find)}/{len(find)}", found_total=sum(r["found"] for r in rows),
               gt_total=len(rows), false_positives=len(fps), rows=rows, fps=fps, raw=days)
    for r in rows:
        d = r["det"]
        print(f"  #{r['id']:2d} {r['kind']:6s} {r['cls']:8s} good={r['good_photos']:2d} "
              + (f"FOUND err {r['err_px']:.1f}px r {d['r'] * gt['sensor'][0]:.1f}px depth {100 * d['depth']:.1f}% seen {d['seen']}/{d['measurable']}" if d else "missed"))
    for f in fps:
        print(f"  FP at {100 * f['x']:.1f}% {100 * f['y']:.1f}% r {f['r'] * gt['sensor'][0]:.1f}px depth {100 * f['depth']:.1f}% seen {f['seen']}/{f['measurable']} "
              + ",".join(h["photo"] for h in f["hits"][:6]))
    print(f"{a.day}: {n} photos, {secs:.1f}s ({out['per_photo_ms']:.0f} ms/photo), peak {peak_mb:.0f} MB; "
          f"findable found {out['recall_findable']}, all found {out['found_total']}/{len(rows)}, false positives {len(fps)}")
    if a.out:
        json.dump(out, open(a.out, "w"), indent=1)


# ---------- removal ----------


def profile(rho, hard):
    return np.exp(-LN2 * rho ** (2 * hard))


def cmd_baseline(a):
    """Write upright removals: oracle (true shadow divided out) or fitted (shotseer's per-photo fits divided out)."""
    gt = json.load(open(a.gt))
    det = json.load(open(a.detect))
    os.makedirs(a.out, exist_ok=True)
    W, H = gt["sensor"]
    hits = {}
    for b in det["raw"][0]["bodies"] if "raw" in det else det[0]["bodies"]:
        for s in b["specks"]:
            for h in s["hits"]:
                hits.setdefault(h["photo"], []).append(h)
    for ph in gt["photos"]:
        img, o = upright(os.path.join(a.day, ph["name"]))
        lin = I.srgb_to_lin(np.asarray(img, dtype=np.float64) / 255)
        uh, uw = lin.shape[:2]
        if a.mode == "oracle":
            A, _ = shadow(gt, ph)
            A = orient_plane(A, o)
        else:
            A = np.zeros((uh, uw))
            long = max(uw, uh)
            yy, xx = np.mgrid[0:uh, 0:uw]
            for h in hits.get(ph["name"], []):
                cx, cy, r = h["x"] * uw, h["y"] * uh, max(h["r"] * long, 0.5)
                R = int(4 * r + 4)
                ys, xs = slice(max(int(cy) - R, 0), min(int(cy) + R, uh)), slice(max(int(cx) - R, 0), min(int(cx) + R, uw))
                rho = np.hypot(xx[ys, xs] + 0.5 - cx, yy[ys, xs] + 0.5 - cy) / r
                A[ys, xs] = 1 - (1 - A[ys, xs]) * (1 - h["depth"] * profile(rho, h["hard"]))
        out = lin / np.maximum(1 - A, 0.02)[..., None]
        Image.fromarray(np.clip(np.round(I.lin_to_srgb(out) * 255), 0, 255).astype(np.uint8)).save(
            os.path.join(a.out, os.path.splitext(ph["name"])[0] + ".png")
        )
        print(ph["name"], flush=True)


def removed_path(d, name):
    """A rendering of `name` in `d`: same name, or the same stem as a (lossless) PNG."""
    for p in (os.path.join(d, name), os.path.join(d, os.path.splitext(name)[0] + ".png")):
        if os.path.exists(p):
            return p
    return None


def speck_regions(gt, ph, o, shape):
    """Per speck: (upright bbox slices, upright shadow patch) for the photo."""
    W, H = gt["sensor"]
    A, patches = shadow(gt, ph)
    out = []
    Au = orient_plane(A, o)
    for s, p, x0, y0 in patches:
        m = np.zeros((H, W), bool)
        ys, xs = slice(max(y0, 0), min(y0 + p.shape[0], H)), slice(max(x0, 0), min(x0 + p.shape[1], W))
        m[ys, xs] = p[ys.start - y0 : ys.stop - y0, xs.start - x0 : xs.stop - x0] > 0.003
        mu = orient_plane(m, o)
        yy, xx = np.nonzero(mu)
        if len(yy) == 0:
            continue
        out.append((s, mu, (yy.min(), yy.max() + 1, xx.min(), xx.max() + 1)))
    return out, Au


def dilate(m, r):
    from scipy.ndimage import binary_dilation

    return binary_dilation(m, iterations=r)


def cmd_score(a):
    gt = json.load(open(a.gt))
    clean_dir = a.day.rstrip("/") + "-clean"
    per = []
    t_all = []
    for ph in gt["photos"]:
        rp = removed_path(a.removed, ph["name"])
        if not rp:
            continue
        clean, o = upright(os.path.join(clean_dir, ph["name"]))
        dusted, _ = upright(os.path.join(a.day, ph["name"]))
        rem = Image.open(rp).convert("RGB")
        c = np.asarray(clean, dtype=np.float64) / 255
        d = np.asarray(dusted, dtype=np.float64) / 255
        r = np.asarray(rem, dtype=np.float64) / 255
        if r.shape != c.shape:
            per.append(dict(photo=ph["name"], error=f"size {r.shape} vs {c.shape}"))
            continue
        regions, Au = speck_regions(gt, ph, o, c.shape)
        Lc, Ld, Lr = lab(c), lab(d), lab(r)
        any_speck = np.zeros(c.shape[:2], bool)
        for s, m, (y0, y1, x0, x1) in regions:
            pad = max(8, (y1 - y0) // 2)
            Y0, Y1, X0, X1 = max(y0 - pad, 0), min(y1 + pad, c.shape[0]), max(x0 - pad, 0), min(x1 + pad, c.shape[1])
            mm = m[Y0:Y1, X0:X1]
            ring = dilate(mm, pad) & ~mm
            any_speck[Y0:Y1, X0:X1] |= dilate(mm, pad)
            h = next(h for h in ph["hits"] if h["id"] == s["id"])
            de_d = np.linalg.norm(Ld[Y0:Y1, X0:X1] - Lc[Y0:Y1, X0:X1], axis=-1)
            de_r = np.linalg.norm(Lr[Y0:Y1, X0:X1] - Lc[Y0:Y1, X0:X1], axis=-1)
            core = Au[Y0:Y1, X0:X1] >= 0.5 * Au[Y0:Y1, X0:X1].max() if mm.any() else mm
            # signed luminance error in the ring: + = brighter than the clean photo (halo after over-division)
            dl_ring = (Lr[Y0:Y1, X0:X1, 0] - Lc[Y0:Y1, X0:X1, 0])[ring]
            per.append(dict(photo=ph["name"], id=s["id"], kind=s["kind"], depth=h["depth"], smooth=h["smooth"], fnumber=ph["fnumber"],
                            de_before=float(de_d[mm].mean()), de_after=float(de_r[mm].mean()), de_core_after=float(de_r[core].mean()),
                            de_max_after=float(de_r[mm].max()), ring_dl=float(dl_ring.mean()) if dl_ring.size else 0.0,
                            ring_de=float(de_r[ring].mean()) if ring.any() else 0.0))
        # damage outside every speck (should be the encoder's noise only)
        out_m = ~any_speck
        de_out = np.linalg.norm(Lr - Lc, axis=-1)[out_m]
        de_out_d = np.linalg.norm(Ld - Lc, axis=-1)[out_m]
        t_all.append(dict(photo=ph["name"], de_outside=float(de_out.mean()), de_outside_dusted=float(de_out_d.mean()), de_outside_p99=float(np.percentile(de_out, 99))))
    rows = [p for p in per if "id" in p]
    vis = [p for p in rows if p["de_before"] >= 1.0]
    summ = dict(label=a.label, specks=len(rows), visible=len(vis))
    if vis:
        summ.update(
            de_before_median=float(np.median([p["de_before"] for p in vis])),
            de_after_median=float(np.median([p["de_after"] for p in vis])),
            de_after_p90=float(np.percentile([p["de_after"] for p in vis], 90)),
            share_below_1=float(np.mean([p["de_after"] < 1.0 for p in vis])),
            share_worse=float(np.mean([p["de_after"] > p["de_before"] for p in vis])),
            ring_dl_median=float(np.median([p["ring_dl"] for p in vis])),
            ring_de_p90=float(np.percentile([p["ring_de"] for p in vis], 90)),
        )
        for kind in ("speck", "opaque", "hair"):
            k = [p for p in vis if p["kind"] == kind]
            if k:
                summ[f"{kind}_de_after_median"] = float(np.median([p["de_after"] for p in k]))
                summ[f"{kind}_de_before_median"] = float(np.median([p["de_before"] for p in k]))
        tex = [p for p in vis if p["smooth"] < 0.3]
        if tex:
            summ["textured_de_after_median"] = float(np.median([p["de_after"] for p in tex]))
            summ["textured_de_before_median"] = float(np.median([p["de_before"] for p in tex]))
    if t_all:
        summ["de_outside_mean"] = float(np.mean([t["de_outside"] for t in t_all]))
        summ["de_outside_p99_max"] = float(np.max([t["de_outside_p99"] for t in t_all]))
    print(json.dumps(summ, indent=1))
    worst = sorted(vis, key=lambda p: -p["de_after"])[:8]
    for p in worst:
        print(f"  worst: {p['photo']} speck {p['id']} ({p['kind']}, f/{p['fnumber']}, depth {100 * p['depth']:.0f}%, smooth {p['smooth']:.2f}) "
              f"ΔE {p['de_before']:.2f} → {p['de_after']:.2f} (max {p['de_max_after']:.1f}), ring ΔL {p['ring_dl']:+.2f}")
    if a.out:
        json.dump(dict(summary=summ, specks=rows, photos=t_all), open(a.out, "w"), indent=1)


def cmd_sheet(a):
    gt = json.load(open(a.gt))
    clean_dir = a.day.rstrip("/") + "-clean"
    tiles = []
    want = set(a.photos.split(",")) if a.photos else None
    for ph in gt["photos"]:
        if want and ph["name"] not in want:
            continue
        rp = removed_path(a.removed, ph["name"]) if a.removed != "-" else None
        clean, o = upright(os.path.join(clean_dir, ph["name"]))
        dusted, _ = upright(os.path.join(a.day, ph["name"]))
        rem = Image.open(rp).convert("RGB") if rp and os.path.exists(rp) else None
        regions, _ = speck_regions(gt, ph, o, None)
        for s, m, (y0, y1, x0, x1) in regions:
            h = next(h for h in ph["hits"] if h["id"] == s["id"])
            if h["depth"] < a.min_depth:
                continue
            cy, cx = (y0 + y1) // 2, (x0 + x1) // 2
            half = max(24, int(1.2 * max(y1 - y0, x1 - x0)))
            box = (cx - half, cy - half, cx + half, cy + half)
            row = [im.crop(box).resize((160, 160), Image.NEAREST if half < 80 else Image.LANCZOS) for im in [clean, dusted] + ([rem] if rem else [])]
            tiles.append((f"{ph['name'][3:8]} #{s['id']} {s['kind'][:4]} f/{ph['fnumber']:g} {100 * h['depth']:.0f}%", row))
    tiles = tiles[: a.max]
    cols = 3
    ncol = len(tiles[0][1]) if tiles else 3
    tw, th = 160 * ncol + 8, 178
    sheet = Image.new("RGB", (cols * tw, ((len(tiles) + cols - 1) // cols) * th), (30, 30, 30))
    dr = ImageDraw.Draw(sheet)
    for i, (label, row) in enumerate(tiles):
        X, Y = (i % cols) * tw, (i // cols) * th
        for j, t in enumerate(row):
            sheet.paste(t, (X + j * 160, Y + 16))
        dr.text((X + 2, Y + 2), label, fill=(230, 230, 230))
    sheet.save(a.out_png)
    print(a.out_png, len(tiles), "tiles (clean | dusted" + (" | removed)" if ncol == 3 else ")"))


def main():
    ap = argparse.ArgumentParser()
    sp = ap.add_subparsers(dest="cmd", required=True)
    p = sp.add_parser("detect")
    p.add_argument("binary"), p.add_argument("day"), p.add_argument("gt"), p.add_argument("--out")
    p = sp.add_parser("baseline")
    p.add_argument("day"), p.add_argument("gt"), p.add_argument("detect"), p.add_argument("out"), p.add_argument("--mode", default="oracle")
    p = sp.add_parser("score")
    p.add_argument("day"), p.add_argument("gt"), p.add_argument("removed"), p.add_argument("--label", default=""), p.add_argument("--out")
    p = sp.add_parser("sheet")
    p.add_argument("day"), p.add_argument("gt"), p.add_argument("removed"), p.add_argument("out_png")
    p.add_argument("--photos"), p.add_argument("--min-depth", type=float, default=0.03), p.add_argument("--max", type=int, default=36)
    a = ap.parse_args()
    {"detect": cmd_detect, "baseline": cmd_baseline, "score": cmd_score, "sheet": cmd_sheet}[a.cmd](a)


if __name__ == "__main__":
    main()
