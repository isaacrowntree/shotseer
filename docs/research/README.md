# Research notes

Experiments behind siftshot's choices, measured on a real library (about 39k shots, 4k exports).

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
blurring and downsampling every image after rotating), and siftshot's angle runs opposite to
Lightroom's CropAngle (now pinned by a unit test).

Conclusion: in this library almost every straightened photo is of people (10 of 719 held-out
photos have a horizon), and how level a person shot looks is a judgement call that neither physics
(GeoCalib) nor learning recovers. siftshot ships Lightroom's manual Straighten tool (draw along
what should be level) instead of an automatic guess. Worth revisiting on a library with more
landscapes, where GeoCalib's physical horizon estimate has something to work with.
