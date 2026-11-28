"""Culling signals vs human quality scores on public IQA datasets (docs/research/faces.md, "IQA").

Datasets come from the pyiqa mirror (huggingface.co/datasets/chaofengc/IQA-PyTorch-Datasets),
extracted into a scratch folder, never committed. Run with `uv run --no-project --with scipy
--with xlrd python -I iqa.py …` (scipy reads LIVE's .mat files, xlrd BID's .xls).

  iqa.py list <dataset> <extracted dir> <out list.tsv>
      dataset: bid | livec | koniq | gfiqa | aadb. Writes "path<TAB>mos" (LIVE's .bmp files must
      be converted to .png beside them first; the list points at the .png).
  cargo run --release --example faceeval -- signals <list.tsv> <signals.tsv> [--engine vision|onnx]
  iqa.py stats <list.tsv> <signals.tsv>
      Spearman / Pearson of every signal (and the burst rule's quality score) with the MOS,
      pairwise accuracy on pairs whose MOS differ by more than one standard deviation of the
      dataset, and (BID) how well sharpness separates the worst-rated third from the rest.
"""
import csv, glob, math, os, random, sys


def rank(v):
    order = sorted(range(len(v)), key=lambda i: v[i])
    r = [0.0] * len(v)
    i = 0
    while i < len(order):
        j = i
        while j + 1 < len(order) and v[order[j + 1]] == v[order[i]]:
            j += 1
        for k in range(i, j + 1):
            r[order[k]] = (i + j) / 2.0
        i = j + 1
    return r


def pearson(x, y):
    n = len(x)
    if n < 3:
        return float("nan")
    mx, my = sum(x) / n, sum(y) / n
    sxy = sum((a - mx) * (b - my) for a, b in zip(x, y))
    sxx = sum((a - mx) ** 2 for a in x)
    syy = sum((b - my) ** 2 for b in y)
    return sxy / math.sqrt(sxx * syy) if sxx > 0 and syy > 0 else float("nan")


def spearman(x, y):
    return pearson(rank(x), rank(y))


def auc(pos, neg):
    if not pos or not neg:
        return float("nan")
    allv = sorted([(v, 1) for v in pos] + [(v, 0) for v in neg])
    r = rank([v for v, _ in allv])
    rp = sum(r[i] + 1 for i, (_, l) in enumerate(allv) if l)
    return (rp - len(pos) * (len(pos) + 1) / 2) / (len(pos) * len(neg))


def pairwise(x, y, margin, n=20000, seed=1):
    rnd = random.Random(seed)
    idx = list(range(len(x)))
    hit = tot = 0
    for _ in range(n * 5):
        a, b = rnd.choice(idx), rnd.choice(idx)
        if abs(y[a] - y[b]) <= margin or x[a] == x[b]:
            continue
        tot += 1
        hit += (x[a] > x[b]) == (y[a] > y[b])
        if tot >= n:
            break
    return hit / tot if tot else float("nan")


def list_dataset(name, root, out):
    rows = []
    if name == "bid":
        import xlrd

        sh = xlrd.open_workbook(os.path.join(root, "BID", "DatabaseGrades.xls")).sheet_by_index(0)
        for i in range(1, sh.nrows):
            num, mos = sh.row_values(i)[:2]
            if num == "" or mos == "":
                continue
            p = glob.glob(os.path.join(root, "BID", "ImageDatabase", f"DatabaseImage{int(num):04d}.*"))
            if p:
                rows.append((p[0], float(mos)))
    elif name == "livec":
        import scipy.io as sio

        d = os.path.join(root, "LIVEC")
        names = sio.loadmat(os.path.join(d, "Data", "AllImages_release.mat"))["AllImages_release"]
        mos = sio.loadmat(os.path.join(d, "Data", "AllMOS_release.mat"))["AllMOS_release"][0]
        for n, m in zip(names, mos):
            f = os.path.join(d, "Images", n[0][0])
            if f.lower().endswith(".bmp"):
                f = f[:-4] + ".png"
            if os.path.exists(f):
                rows.append((f, float(m)))
    elif name == "koniq":
        meta = glob.glob(os.path.join(root, "**", "koniq10k_scores_and_distributions.csv"), recursive=True)
        # The archive holds the full 1024x768 set and a 512x384 copy; the scores are for the former.
        imgs = {os.path.basename(p): p for p in glob.glob(os.path.join(root, "**", "1024x768", "*.jpg"), recursive=True)}
        for r in csv.DictReader(open(meta[0])):
            if r["image_name"] in imgs:
                rows.append((imgs[r["image_name"]], float(r["MOS"])))
    elif name == "gfiqa":
        meta = glob.glob(os.path.join(root, "**", "*.csv"), recursive=True)
        imgs = {os.path.basename(p): p for p in glob.glob(os.path.join(root, "**", "*.png"), recursive=True)}
        imgs.update({os.path.basename(p): p for p in glob.glob(os.path.join(root, "**", "*.jpg"), recursive=True)})
        for m in meta:
            for r in csv.reader(open(m)):
                if len(r) >= 2 and r[0] in imgs:
                    try:
                        rows.append((imgs[r[0]], float(r[1])))
                    except ValueError:
                        pass
    elif name == "aadb":
        # Scores: AADBinfo.mat from github.com/aimerykong/deepImageAestheticsAnalysis (the authors'),
        # placed in the extracted dir; the 1,000-image test set (AADB_newtest_originalSize.zip).
        import scipy.io as sio

        m = sio.loadmat(os.path.join(root, "AADBinfo.mat"))
        imgs = {os.path.basename(p): p for p in glob.glob(os.path.join(root, "**", "*.jpg"), recursive=True)}
        for n, sc in zip(m["testNameList"][0], m["testScore"][0]):
            if n[0] in imgs:
                rows.append((imgs[n[0]], float(sc)))
    else:
        sys.exit(f"unknown dataset {name}")
    with open(out, "w") as f:
        for p, m in rows:
            f.write(f"{p}\t{m}\n")
    print(f"{len(rows)} images listed")


def stats(list_path, sig_path):
    mos = {}
    for line in open(list_path):
        p, m = line.rstrip("\n").split("\t")
        mos[p] = float(m)
    sig = list(csv.DictReader(open(sig_path), delimiter="\t"))
    rows = [r for r in sig if r["file"] in mos and r["sharpness"]]
    y = [mos[r["file"]] for r in rows]
    sd = math.sqrt(sum((v - sum(y) / len(y)) ** 2 for v in y) / len(y))

    def col(k, f=float):
        return [f(r[k]) if r[k] != "" else None for r in rows]

    sharp = col("sharpness")
    cd, cb = col("clipped_dark"), col("clipped_bright")
    # The burst rule's per-frame quality (src/cull.rs `quality`).
    quality = [math.sqrt(max(s, 0)) * (1 - min(b * 2, 0.6)) * (1 - min(d * 1.5, 0.5)) for s, b, d in zip(sharp, cb, cd)]
    signals = {
        "log sharpness": [math.log1p(s) for s in sharp],
        "quality (burst rule)": quality,
        "detail": col("detail"),
        "Vision aesthetics": col("aesthetic"),
        "face capture quality": col("face_quality"),
        "face sharpness (log)": [math.log1p(v) if v is not None else None for v in col("face_sharpness")],
    }
    aes = col("aesthetic")
    if any(a is not None for a in aes):
        qn = rank(quality)
        an = rank([a if a is not None else -2 for a in aes])
        for w in (0.15, 0.3, 0.5):
            signals[f"quality rank + {w} x aesthetics rank"] = [(1 - w) * q + w * a for q, a in zip(qn, an)]
    # The burst rule's own score (src/cull.rs `rank`, without the later-frame term): quality relative
    # to the best frame, here the dataset's 99th percentile (capped at 1, like `Verdict::score`), plus
    # w_aesthetic x aesthetics (-1..1) and w_face_quality x the main face's capture quality (0..1).
    qref = sorted(quality)[int(0.99 * (len(quality) - 1))] or 1.0
    rel = [min(q / qref, 1.0) for q in quality]
    fq = col("face_quality")
    signals["burst score, no extra terms"] = rel
    for w in (0.15, 0.3, 0.5):
        if any(a is not None for a in aes):
            signals[f"burst score, w_aesthetic {w}"] = [r + w * a if a is not None else r for r, a in zip(rel, aes)]
    if sum(f is not None for f in fq) >= 10:
        for w in (0.15, 0.3):
            signals[f"burst score, w_face_quality {w}"] = [r + w * f if f is not None else r for r, f in zip(rel, fq)]
            if any(a is not None for a in aes):
                signals[f"burst score, aesthetic 0.15 + face q {w}"] = [
                    r + 0.15 * (a or 0.0) + w * (f or 0.0) for r, a, f in zip(rel, aes, fq)
                ]
    print(f"{len(rows)} images with signals (of {len(mos)} listed); MOS sd {sd:.2f}")
    print(f"{'signal':40} {'n':>6} {'SRCC':>7} {'PLCC':>7} {'pairs':>7}")
    for name, v in signals.items():
        keep = [i for i, a in enumerate(v) if a is not None]
        if len(keep) < 10:
            continue
        xs, ys = [v[i] for i in keep], [y[i] for i in keep]
        print(f"{name:40} {len(keep):>6} {spearman(xs, ys):>7.3f} {pearson(xs, ys):>7.3f} {pairwise(xs, ys, sd):>7.3f}")
    # Worst-rated third vs the rest: does sharpness find them (the soft / misfire side of culling)?
    cut = sorted(y)[len(y) // 3]
    for name in ("log sharpness", "quality (burst rule)"):
        v = signals[name]
        low = [a for a, m in zip(v, y) if m <= cut]
        high = [a for a, m in zip(v, y) if m > cut]
        print(f"worst third (MOS <= {cut:.2f}) vs rest, AUC of {name}: {auc(high, low):.3f}")


if __name__ == "__main__":
    if sys.argv[1] == "list":
        list_dataset(sys.argv[2], sys.argv[3], sys.argv[4])
    elif sys.argv[1] == "stats":
        stats(sys.argv[2], sys.argv[3])
