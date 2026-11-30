# The people lift's edges, holes and bright subjects (stream MATTEEDGE, 2026-11-30)

Measured on the owner's 69 club picks (Sony ILCE-7M5, 2026-11-29/30), read only: each pick's newest saved
step in `people` mode (roles and all, as the owner saw it), rendered in memory. ADR 0027.

```sh
cargo run --release --example liftscan -- <out> picks.txt [--look]   # flags, tiles, renders
cargo run --release --example mattedump -- <out> <photo>…            # matte, labels, the edit's matte, per-person lift
```

## Root cause (DSC01123's skirt)

Vision's segmentation is one blob over her and the man. `people::layout` gave her body the torso quad from
her shoulders to her hips (and legs straight down within her hips' span); her skirt and legs past that line,
on the frame's left edge, were claimed by no body and became a person of their own with no head, which the
roles called crowd ("0.00 of the best score"). `people::selected` kept the lifted labels, blurred 0.4% of the
matte and `smoothstep(0.2, 0.8)`: the whole 2.3 EV falloff fell across the skirt in about 0.5% of the long
edge, along the claim's straight hip line. Not a matte threshold, a keep-out or the lit-background tightening:
the matte and the surroundings' darkness are smooth there; the step is the label boundary.

## The scan (`examples/liftscan.rs`)

The edit rendered as it is (A) and with the mask's EV at ~0 (B), Pop, Sheen, Mist, Halation, roll-off and
Blacks off in both (they act on brightness, so their difference is texture, not lift): `L = log2(A/B)`.

- **edge**: a chain (≥ 3% of the long edge) where L changes faster than 0.5 EV per 1% of the long edge, the
  photo the same surface all across it (every channel of B within 0.6 EV from 1.2% before the step to 1.2%
  past it: a skirt, a shoulder; not a person's outline, a cap against a wall of the same brightness or a thin
  light trail), the lift changing ≥ 0.6 EV within 1%, visibly (≥ 15 of 255 display levels) and hard (its
  steepest tenth ≥ 2.5 EV per 1%: a 2.3 EV step feathered over less than ~1.2% of the long edge);
- **hole**: a dip ≥ 0.6 EV under the most lifted within 2%, enclosed by pixels lifted ≥ 0.4 EV more, the photo
  inside within 1 EV of the ring round it;
- **split skin**: one connected patch of visible skin with ≥ 15% of it lifted and ≥ 15% more than 1 EV under.

Calibration: the cuts the owner reported measure 3.7–6.9 EV per 1% (DSC01123 6.9, DSC01104 5.2, DSC01053
5.2–5.9). The people lift's own feather round an outline (`matte::SOFT`, `GROW`) measures 0.55–0.75, and
the softest remaining after the fix 2.0 (a 4% chain in DSC01163's dark cloth). Without the hardness test and
the same-surface test the scan flagged those feathers over every dim purple wall (37 to 61 of 69 on main,
by variant).

## Before and after

| | Flagged |
|---|---|
| main (9e26ebd) | 11 of 69: DSC00959, 00960, 00972, 01053 (forearm smear and hole), 01082 (two holes), 01104 (shoulder, forearm), 01115 (hand on her back, hole in his shirt), **01123 (the skirt, 6.9 EV per 1%)**, 01168, 01190 (split skin), 01218 (hole) |
| this stream | 0 of 69 |

DSC01088, DSC01112 (the owner's "too white in half her body"), DSC01033 (the arm) are clean in both: their
complaint is the lift's amount and a missed limb, not an edge (below).

## Who is lifted, and by how much

`lift` = the EV a lifted person keeps over the falloff at their point (before: the whole falloff, the matte's
`ease` there; after: less what `matte::tame` takes back). Exposures as saved.

| Frame (exposure) | Person | Before | After |
|---|---|---|---|
| DSC01112 (+0.71) | the woman | 0.90 (inside the matte; her part outside it 0) | 0.17: p95 (brightest channel) 0.556 → darkened 0.73 EV to the knee, evenly |
| | the man | 0.57 | −0.15 (the same 0.73 EV: no edge between them, measured as one) |
| DSC01123 (+1.40) | the woman | 1.87 (skirt below the hip line: 0) | 1.24 (p95 0.323, darkened 0.63 EV), skirt whole |
| | the man (headless piece) | 2.07 | 1.44 |
| DSC01019 (+1.10) | the man | 1.27 | 0.91 (p95 0.330, 0.36 EV) |
| DSC01015 (+0.70) | three women | 2.20, 2.02, 2.28 | 1.86, 1.68, 1.94 (p95 0.428, 0.34 EV) |
| DSC01159 (+1.40) | her, her partner, two pieces | 2.11, 2.06, 2.12, 2.11 | 1.67, 1.61, 1.67, 1.67 (p95 0.283, 0.44 EV) |
| DSC01088 (+1.51) | the woman, the man | 1.76, 2.30 | 1.68, 2.22 (p95 0.204, 0.08 EV) |

People touching with no edge between them share one brightness (no one lifted in parts), so a bright subject
and a dark partner each get their own only where the photo separates them (the unit test's pair).

## Not fixed: DSC01033's arm

Vision's segmentation has no pixel of the motion-blurred arm and its pose finds no body for her at all (four
turns, lifted). The arm lies over the bright light behind her; the edge-aware limb growth needs a pose, and
growing by brightness alone lifted the light with it, so it was dropped. Next step: a pose on the edit's
developed render (the keep-outs already look there) or depth.
