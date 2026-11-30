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

## Stream CROWDBLUR: a motion blur into the next person (DSC01001)

The man in white beside her is a headless piece (label 4, 18% of the frame) with her raised arm and
a light streak. No pixel step from her to his shirt exceeds `EDGE_FREE` (bottleneck 0.024): her arm's
motion blur is a ramp. Tried, on the camera's picture lifted where dark (512 px):

| Measure | his shirt | DSC01123's skirt piece | verdict |
|---|---|---|---|
| RGB change across a window of 1% / 2% (bottleneck) | 0.13 / 0.16 | 0.14 / 0.17 | no: the skirt goes from white to shadow (0.83 → 0.38) |
| chromaticity change across a window of 1% (bottleneck) | 0.06 | 0.01–0.05, flecks ≥ 0.08 at the frame's edge | close; anything past a colour change (legs under a skirt) would go |
| chromaticity change **summed** along the gentlest path (`hue_travel`) | 0.08–0.17 | 0.00–0.03 | kept: a ramp counts in full, shading not at all |

Seeds where the summed change is ≥ 0.08 (`HUE_FAR`), in pieces ≥ 0.2% of the frame. Her raised arm is
in his piece, blurred over the purple haze that is seeded too, so the edge-aware distance (Euclidean
over a ramp) gave its forearm to the crowd: −1.4 to −2.2 EV. Adding the hue change to that distance
(350 px per unit) drew a cut across the forearm instead (its hue drifts along the blur). Kept: with
no edge on the way, under half `HUE_FAR` of hue travel is the lifted's whoever is nearer, fading out
by `HUE_FAR` (the arm 0.013–0.047, the shirt 0.076–0.17, the hand's tip 0.18).

Roles: her pose has no wrist on the held arm; the man's pose (label 1, 0.7% of the frame) has his
hand on her, at 0.28 of the best score and scale 0.70: partner; his larger piece (label 3, a head
alone, 0.38) runs along label 1 for 33% of the long edge: partner by joining a partner.

| DSC01001 lift (EV, output) | main | this stream |
|---|---|---|
| the man in white (shirt, jeans) | −0.67, −0.56 | −1.97, −1.52 |
| her back, her raised arm | −0.71, −0.65 | 0.00, 0.00 |
| the man in glasses (face, chest) | −0.44, −0.44 | 0.00, 0.00 |

The other six frames checked (DSC01123, 01104, 01112, 01053, 00962, 01159) render the same (01112
within 4 of 255 levels); `liftscan` 0 of 69 flagged with `--edit saved` and with the owner's steps.

Before, the light streak in his piece was hers and set her brightness (p95 0.74 → everyone darkened
0.72 EV); now her own p95 is 0.28, under the knee, so she keeps the whole lift.

## Stream UICLUB: the scan becomes the lift check (`develop::liftcheck`, ADR 0028)

`examples/liftscan.rs`'s scan moved into the library and runs in every `people` suggestion's check (and
every adaptive look). Two things changed on the way.

**Split skin needed a skin test.** On the night of 2026-12-01 it flagged "split skin" on orange laser lines
(DSC01288 at (0.78, 0.08), DSC01294 at (0.85, 0.71)) and on the dark brown above a man's head (DSC01315 at
(0.62, 0.14)): skin was `skin_weight > 0.3` on any visible pixel, a hue band with no upper saturation and
no brightness. Now skin is hue 0–45°, HSV saturation 0.15–0.75 (lasers are past it), display luminance at
least 0.18 (lit skin, not hair or a room) and inside a person (Vision's matte of the photo, mapped into the
render; off a Mac there's no matte and the rest decides).

**The render is sized on the crop.** The example decoded at 1024 px and then cropped, so a tight crop was
scanned at a few hundred pixels. The check decodes so the cropped output is at least its size and brings it
there (`SCAN_PX` = 768).

Measured with `liftscan --edit history` (the step the owner saw), today's code and a checkout of 05ba64e's
people code (the lift the scan was written against; its renders scanned by today's scan):

| | 512 px | 768 px | 1024 px |
|---|---|---|---|
| 69 club picks, today's lift | 0 | 0 | 0 |
| 11 picks of 2026-12-01, today's lift | 0 (was 3 split skin) | 0 | 0 |
| 69 picks, 05ba64e's lift | 11, DSC01218's small hole lost | 13: all 11 of the reference + DSC01006, DSC01161 | 13: all 11 + DSC01154, DSC01161 |
| median time per photo (renders, matte, scan) | ~0.19 s | ~0.22 s | ~0.32 s |

The reference is the old scan on the old lift: DSC00959, 00960, 00972, 01053, 01082, 01104, 01115, 01123,
01168, 01190, 01218. DSC01190's split skin is still found (with its edge); DSC01161's split skin on the old
lift is new (at (0.27, 0.96), the frame's foot; not reviewed).
