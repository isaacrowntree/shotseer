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
