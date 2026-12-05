"""Score auto-straighten methods against ground truth (docs/research/README.md, Horizon).

Every prediction file is TSV `path<TAB>edit-angle-or-empty[<TAB>confidence]`, in shotseer's Edit
convention (degrees, + = clockwise, the angle that levels the photo; empty = no answer). Ground truth:

  lamar  : GeoCalib's LaMAR-2k benchmark (images.csv roll, radians). Its roll equals the Edit angle
           that levels the photo (checked against Apple Vision and the synthetic set).
  mega   : GeoCalib's MegaDepth-2k benchmark, same format.
  synth  : list.tsv path<TAB>tilt (+ = horizon down to the right): Edit angle = -tilt.
  rotated: list.tsv path<TAB>edit angle (level photos rotated by a known angle).
  people : no ground truth; professionally composed photos of people, expected level (±1°).

  python3 -I score.py <set> <truth-file> <name>=<pred.tsv> [...] [--max-tilt 10] [--conf 0.5]
"""
import argparse, csv, os, sys
import numpy as np


def truth(kind, f):
    if kind in ("lamar", "mega"):
        return {r["fname"]: float(np.degrees(float(r["roll"]))) for r in csv.DictReader(open(f))}
    if kind == "synth":
        return {os.path.basename(l.split("\t")[0]): -float(l.split("\t")[1]) for l in open(f) if l.strip()}
    if kind == "rotated":
        return {os.path.basename(l.split("\t")[0]): float(l.split("\t")[1]) for l in open(f) if l.strip()}
    if kind == "people":
        return {os.path.basename(l.strip()): 0.0 for l in open(f) if l.strip()}
    raise SystemExit(kind)


def preds(f, conf):
    out = {}
    for l in open(f):
        c = l.rstrip("\n").split("\t")
        a = float(c[1]) if len(c) > 1 and c[1] else None
        if a is not None and len(c) > 2 and c[2] and conf is not None and float(c[2]) < conf:
            a = None
        out[os.path.basename(c[0])] = a
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("set")
    ap.add_argument("truth")
    ap.add_argument("preds", nargs="+")
    ap.add_argument("--max-tilt", type=float, default=10.0, help="only photos whose true correction is within this (deg)")
    ap.add_argument("--conf", type=float, default=None, help="drop answers under this confidence (3rd column)")
    a = ap.parse_args()
    gt = truth(a.set, a.truth)
    keys = sorted(k for k, v in gt.items() if abs(v) <= a.max_tilt)
    print(f"{a.set}: {len(keys)} photos with |true correction| <= {a.max_tilt}°; leave-alone median error {np.median([abs(gt[k]) for k in keys]):.2f}°")
    print(f"{'method':28s} {'acts':>6s} {'med err (acts)':>15s} {'≤1° (acts)':>11s} {'worse':>6s} {'med err (all)':>14s} {'p90 all':>8s}")
    for spec in a.preds:
        name, f = spec.split("=", 1)
        p = preds(f, a.conf)
        ks = [k for k in keys if k in p]
        acts = [k for k in ks if p[k] is not None]
        err_act = np.array([abs(p[k] - gt[k]) for k in acts]) if acts else np.array([np.nan])
        err_all = np.array([abs((p[k] or 0.0) - gt[k]) for k in ks])
        # made worse: an answer more than 0.5° further from level than leaving it alone
        worse = np.mean([abs(p[k] - gt[k]) > abs(gt[k]) + 0.5 for k in acts]) if acts else 0.0
        if a.set == "people":
            big = np.mean([abs(p[k]) >= 1.0 for k in ks if p[k] is not None]) if acts else 0
            print(f"{name:28s} {len(acts) / len(ks):6.0%}   corrections ≥1°: {sum(abs(p[k]) >= 1.0 for k in acts)}/{len(ks)} = {sum(abs(p[k]) >= 1.0 for k in acts) / len(ks):.0%}"
                  f"  ≥2°: {sum(abs(p[k]) >= 2.0 for k in acts) / len(ks):.0%}  (n={len(ks)})")
            continue
        print(f"{name:28s} {len(acts) / max(len(ks), 1):6.0%} {np.median(err_act):14.2f}° {np.mean(err_act <= 1):10.0%} {worse:6.0%} {np.median(err_all):13.2f}° {np.percentile(err_all, 90):7.2f}°  (n={len(ks)})")


if __name__ == "__main__":
    sys.exit(main())
