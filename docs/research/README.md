# Research notes

Experiments behind shotseer's choices, measured on a real library (about 39k shots, 4k exports).

## Culling (taste/)
Exports were matched back to originals by camera file name and shot time (92% of 4,062), giving
"which frame did I keep" ground truth: 12.7k shots, 1.4k picks, 596 bursts with a mixed choice.

| Best frame of a burst | Matches the photographer's pick |
|---|---|
| Random | 36.8% |
| Sharpest | 41.9% |
| SigLIP 2 taste model / pairwise / + faces (YuNet, eyes, smile) | 39.5–41.4% |
| **Sharpness + later-frame preference (shipped)** | **45.5%**, never a soft frame |

Most bursts are 2–3 near-identical frames with one exported, so exact agreement is capped; what
matters is never choosing a bad frame and ranking the day. Whole-day ranking: taste + sharpness puts
23% of the day's picks in its top-k (random 11%). The blur rule ("under 40% of its burst's sharpest")
cut false rejects on exported photos from 9.8% to 0.5%.

The taste model now retrains itself when picks, flags or embeddings change, and the share of a day it
suggests is learned (median share you kept over culled days; 15% until three days exist). Face checks on
the Mac use Apple Vision; both engines measured on Closed Eyes in the Wild in [faces.md](faces.md), with
the gaps against Lightroom, Aftershoot, Narrative and others and the commands for a real library.

## Learned Sony looks (looks/)
Every ARW embeds Sony's full-size rendering of itself. A 17³ LUT fitted per look (Creative Look
from the maker notes, DRO off) from a neutral LibRaw development to that rendering, evaluated on
held-out photos:

| Look | ΔE2000 median | p95 |
|---|---|---|
| VV2 | 1.90 | 9.5 |
| IN | 1.98 | 12.0 |
| FL | 2.00 | 10.0 |
| Standard | 2.18 | 13.1 |
| SH | 2.18 | 8.0 |

18 training photos per look at 438 px. Next: register pairs (the camera corrects lens distortion),
mask clipped highlights, 33³ LUTs, more data, DRO modelled separately.

## Tags (Nov 2026)
Judged by eye: 4 random photos for each of the 24 most common tags (96 checks), then every shown
tag on 24 fresh random photos.

- Reliable (3–4 of 4 right): partner/couple dancing, dance performance on stage, people dancing at
  a party, people at a party, wedding, bride and groom, full body shot, posed photo, backlit
  silhouette, golden hour, low light, ocean waves, landscape, beach.
- Wrong 3–4 of 4, now hidden: DJ performing and singer on stage (dancers on stage), selfie (photos
  taken by someone else), lake (the sea), motion blur (culling measures sharpness better), dance class.
- Salsa / bachata / kizomba / ballroom can't be told apart in a still: merged into "partner dancing".
- After the fix: 84% of shown tags are right on fresh photos; about a third of photos get no tag
  (SigLIP isn't confident about anything in them), which beats a wrong one.

## Horizon (Nov 2026)
Ground truth: 7,872 photos straightened by hand in Lightroom (CropAngle in the catalog). The typical
correction is small (median 0.38°), so a useful tool must be accurate to a few tenths of a degree.

| On 400 random straightened photos | median error vs your correction |
|---|---|
| Leave it alone | 0.38° |
| Line detection (Hough; Lightroom-Upright-style), when it fires (26%) | 0.98° |
| GeoCalib (ECCV 2024), all photos | 0.99° |
| GeoCalib, its 25% most confident | 0.50° |

Both fail on people photographed with no horizon or true verticals (beds, tree trunks), where
GeoCalib guesses up to 22°.

A ConvNeXt-Tiny trained on the photographer's own corrections (level each photo with its
Lightroom angle, re-tilt at random, 7.1k photos, test on 719 from held-out days) reached r = 0.33
with those corrections and cut the error on ≥1° cases from 2.47° to only 2.35°. Two traps on the
way: the model first learned to read the rotated pixel/JPEG grid instead of the scene (fixed by
blurring and downsampling every image after rotating), and shotseer's angle runs opposite to
Lightroom's CropAngle (now pinned by a unit test).

Conclusion then: in this library almost every straightened photo is of people (10 of 719 held-out
photos have a horizon), and how level a person shot looks is a judgement call that neither physics
(GeoCalib) nor learning recovers.

### Auto straighten, second round (Nov 2026, `src/horizon.rs`)
Public ground truth this time, all scored by `horizon/score.py` (exact commands in its docstring):
- **MegaDepth-2k** (GeoCalib's benchmark, 2,000 Flickr photos of landmarks, roll from the SfM
  reconstruction aligned to gravity; median |roll| 1.4°) — the closest to a photographer's photos.
- **LaMAR-2k** (2,000 phone frames, indoor and outdoor, roll from the device; strong pitch).
- **People**: 150 Unsplash Lite photos of people (licence: internal use, Unsplash dataset terms),
  composed by photographers and expected level: any correction ≥ 1° counts as a false correction.
- **Rotated seascapes**: 119 Unsplash sea/ocean photos rotated by known angles (±0.3…6°); most turn
  out to have no visible horizon (aerials, waves), so the right answer there is often "no horizon".
- Synthetic tilted horizons at -8…8°.

Horizon Lines in the Wild (HLW) needs a request form and York Urban has 102 images; MegaDepth-2k and
LaMAR-2k come with gravity for every photo, which is what straightening needs (downloaded from
the GeoCalib authors' benchmark release; images under their original Flickr / LaMAR terms, used
for evaluation only, never committed).

MegaDepth-2k, photos whose true correction is within 10° (n = 1,756; leaving them alone: 1.17°):

| Method | acts on | median error when it acts | ≤1° when it acts | made worse | median error, all | people: corrections ≥1° |
|---|---|---|---|---|---|---|
| Shipped Hough (`develop::auto_straighten` before) | 28% | 1.40° | 41% | 44% | 1.30° | 6% |
| Apple Vision `VNDetectHorizonRequest` | 38% | 3.07° | 18% | 67% | 1.55° | 19% |
| GeoCalib, every photo | 100% | 0.34° | 84% | 9% | 0.34° | 75% |
| GeoCalib, roll uncertainty ≤ 1° | 47% | 0.24° | 97% | 1% | 0.51° | 1% |
| **shotseer `horizon` (new)** | **59%** | **0.24°** | **90%** | **5%** | **0.46°** | **3%** |
| new, only when GeoCalib agrees within 1° | 54% | 0.21° | 96% | 2% | 0.46° | 1% |
| new, else Vision | 72% | 0.32° | 77% | 16% | 0.48° | 20% |
| new, only when Vision agrees | 25% | 0.23° | 87% | 5% | 1.05° | 0% |

LaMAR-2k (n = 1,552, leaving alone 3.10°): old Hough acts on 13% (2.24° when it acts, 37% made
worse); Vision 52% (2.47°, 42% worse); new 53% (0.19°, 92% within 1°, 3% worse); GeoCalib
0.27° on every frame, 57% with roll uncertainty ≤ 1° (0.19°, 99% within 1°); new where GeoCalib agrees
49% (0.18°, 98%). Rotated seascapes:
new acts on 19% (the ones with a visible horizon), 0.11° median, none made worse; old 23% / 0.40° /
19% worse; Vision 32% / 0.38° / 21% worse; GeoCalib 1.91° (seascapes without structure are its weak
spot). Synthetic horizons -8…8°: new exact to 0.01°; old refused anything past 3°; Vision refuses
anything under 1° and rounds to 1/8°.

What the earlier research and the shipped detector missed:
- **Keystone.** With the camera pitched, verticals converge; the shipped code took the tilt of the
  single strongest vertical, which is the roll plus the keystone at that line's position. The new
  detector fits every vertical's lean as `α + β·x` and reads the roll from the vertical through the
  centre (`atan α`), so pitch no longer looks like roll. Most of its MegaDepth answers come from
  verticals (814 of 1,051 answers, 165 more where horizon and verticals agree).
- **Large tilts were refused.** Anything over 3° was treated as perspective; real 3–10° tilts got
  no help. Now up to 10° (`MAX_TILT`); larger is treated as a deliberate angle.
- **"Already level" and "not sure" were the same `None`.** The result now carries a confidence and
  its source, and 0 means "level", so the app can say "No horizon found".
- **Any long line counted.** A table edge or a receding wall won over the horizon. Now a horizon
  must be collinear segments across ≥ 35% of the width, and a second long line at another tilt
  (perspective) lowers the confidence unless the horizon clearly dominates.
- **Apple Vision is not an advantage here.** It only answers above 1°, follows receding façades on
  architecture and answers on a fifth of people photos (up to 7.8° on a hand holding a bottle, an
  elephant, a vase of flowers). No Mac-only route: the same detector runs on Windows and macOS.
- **GeoCalib** (Apache-2.0 code, CC-BY 4.0 weights, 116 MB, ~0.7 s per photo on M3 Pro MPS) is the
  most accurate over all photos but must be gated (75% false corrections on people otherwise);
  gated, it is no better than the new detector, and agreement between the two only lifts "within
  1°" from 90% to 96%. Worth it later as an ONNX component on both platforms if that last step
  matters; not now.

Known false corrections that remain (3% of people photos): reeds or a stick taken for verticals, a
sloping hillside taken for a horizon. Speed: ~90 ms per photo single-threaded including the
1024 px decode (M3 Pro, under load).

Reproduce (all in `horizon/`, scratch paths for data): `cargo run --release --example horizon_eval --
list.txt > p_new.tsv` (shotseer), `swiftc -O vhorizon.swift` then `vhorizon list.txt` (Apple Vision; Edit
angle = minus its angle), `gc_run.py list.txt out.tsv` (GeoCalib, `pip install
git+https://github.com/cvg/GeoCalib`, MPS), `rotate_set.py`, `synth_horizon.py`, `combos.py` (the
combinations), `score.py <set> <truth> name=pred.tsv…`, `thumbsheet.py` (contact sheets with the
implied level line).

The Lightroom convention holds end to end: Edit angle + = clockwise, a horizon running down to the
right by t° is levelled by -t, CropAngle = -angle (`develop` and `horizon` tests, `xmp::lr_crop`).

### Auto straighten, third round: the sea horizon (Dec 2026)
The owner's golden-hour beach frames (2026-12-06, Sony A7 V, through a Black Pro-Mist filter)
were refused on almost every frame with a plain sea horizon. Why, from `examples/horizon_debug.rs`
(draws what the detector saw):
- **A misty horizon makes no line segments.** The diffusion filter spreads the sky/sea edge over
  several pixels at a few grey levels; the LSD-style segments need a gradient above ~2 levels per
  pixel, so the horizon broke into short pieces or vanished. What remained was the surf and the
  shoreline (bright water on dark sand: a far stronger edge).
- **A person across the middle and the sun's glare on it** cut what was left into pieces that
  covered under 35% of the width, or left a rival line (the surf) at another tilt: confidence ×0.4.
- **When it did answer, it was often the shoreline** (DSC01707, 01808–01812: 0.3–0.6° off),
  which recedes and isn't level.

The fix is a second horizon route, `band_horizon`: in 40 strips down the frame, the steps between
two bands (brightness and blue-against-red, 4 rows each side so a soft edge still steps) that have
calm sky above them (nothing in the 10% of the height above steps a third as much); RANSAC over
pairs of strips for the line most strips bear out with a like step; the highest well-supported
line wins (the horizon is the top of the water; surf, shoreline and pool edges come below);
refined column by column to sub-pixel and fitted with Tukey's biweight. Columns behind a person
(Vision's person segmentation on a Mac, `diagnose_photo`) or in blown glare don't count against
it. A sure sea horizon also outranks verticals it disagrees with (palms and people lean).
`SHOTSEER_HORIZON_BANDS=0` runs the line route alone, for comparisons.

On the 50 picks of that day with a visible sea horizon: before, 8 answered (5 of them on the
shoreline or surf); after, 40 answered, every one checked level by eye on the levelled frame
(horizon against a ruled line). Still refused: a horizon seen only along part of the frame
(behind palms, a crowd), one past the 10° limit (DSC01780, 10.5°), and frames where the
shoreline is far stronger than a faint front-lit horizon (DSC01691). No new answer on the day's
frames without a horizon (photo booth, pool, bar). Apple's `VNDetectHorizonRequest` stays out
(round two: 3° median error, nothing under 1°). A segmentation of sky and sea (SAM 3 or similar)
would add a sky mask where the sky isn't calm (clouds, palm fronds) and tell the sea from a wall;
the band route already covers the hazy, occluded case without it.
