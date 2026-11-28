# Sensor dust (Nov 2026)

Detection is in `src/dust.rs` (ADR 0007); `siftshot dust <day-or-library> [--json] [--state DIR] [--no-save]`.

## Synthetic test (`cargo test dust`)
12 photos 900×600 at f/11, smooth sky gradient above, busy texture below, 1 % noise, a dark "person"
moving through the sky, a third of the photos stored as portrait (orientation 6). Specks multiplied in
linear light with a Gaussian profile:

| Speck (r px, depth) | Found at | r | depth | seen |
|---|---|---|---|---|
| 3, 25 % | ±0.5 px | 2.8 | 26.4 % | 12/12 |
| 2, 15 % | ±0.5 px | 2.1 | 14.3 % | 12/12 |
| 6, 8 % | ±0.5 px | 5.7 | 8.4 % | 12/12 |
| 12, 4 % | ±0.5 px | 13.1 | 3.9 % | 12/12 |
| 18, 3 % | ±1.5 px | 17.3 | 3.2 % | 9/12 |

(Detector v1's numbers; v3 keeps recall and precision here, `cargo test dust -- --nocapture` prints
its fits.) Recall 5/5, precision 5/5: the moving person and a 20 %-deep speck sitting in the textured half are not
reported; a clean sensor reports nothing.

## Speed on Apple Silicon (M3 Pro, 2026-11-27)
`cargo run --release --example faceeval -- speed <scratch dir> 40` writes 40 synthetic 7008×4672 JPEGs
(a Sony A7 V's size) and runs `dust::day` over them: 24–25 s for the folder, 600–630 ms per photo, all
12 cores. Measured while other builds loaded the machine (load average ~100): an upper bound; rerun
idle. Windows natively is still to measure.

## Real photos: 2026-11-21 (beach baptism), Sony ILCE-7M5
23 ARWs (f/4.5–f/8), 6.5 s for the day from WSL reading D: over 9P (24 threads). Three specks, all
checked by eye as real dust in the sky:

| Sensor x, y | radius (of long edge) | depth | photos |
|---|---|---|---|
| 18.2 %, 11.1 % | 0.28 % | 9.3 % | 9/9 |
| 6.0 %, 23.3 % | 0.57 % | 6.2 % | 6/6 |
| 74.3 %, 12.7 % | 0.49 % | 3.8 % | 5/5 |

Before the "scenes" vote, three false positives came from bursts of one subject (an arm, the folds of a
white shirt), each in 3 frames shot within 2 s; two more sat on the frame's top edge. Both rules are now
in. A Python prototype's stack of the same day (`/tmp` only) showed a few fainter dots in the sky that the
detector doesn't report yet (≤ 2–3 % deep, f/7.1–8, seen in few smooth frames).

A real Lightroom catalog checked had 985 manual heal/clone spots on 295 photos, but most are skin
retouching on portraits, not dust: not usable as dust ground truth.

## Removal (Nov 2026): `dust::remove`, `dust::fix`
A speck multiplies linear light by `T(ρ) = exp(−a·P(ρ))`, so `develop::Edit.spots` (sensor
coordinates like `crs:RetouchAreas`: centre, half-depth radius of the long edge, hardness, depth,
optional heal) are divided out per channel in linear light, before geometry and tone, in both
renderers: `dust::remove::apply` (exports, `develop_preview`) and `gldust.ts` (`spots()` in the
WebGL shader). Where less than half the light got through (`depth ≥ 0.5`) and the surround is
smooth, the core is healed instead: a source patch (24 directions × 3 distances) whose ring
matches the target's best once a per-channel log gain and a shared gradient are fitted out, blended
in over 1–1.5 × the heal reach. In texture dividing keeps the photo's own detail, so a speck there
is healed only when opaque (≥ 97 %). The 8-bit result is rounded with a per-pixel dither (without
it, the radius-dependent gain rounds whole rings alike: contours of 0.2 level).

"Remove dust" (`dust::fix::spots_for`) re-measures each of the day's specks in the photo itself
(grid fit, then a continuous sub-pixel refinement of centre, radius and hardness); where texture
hides it, its aperture model predicts it; where that says it is under 0.5 % deep, it is skipped.

Synthetic proof (`cargo test dust`, numbers in 8-bit levels of green; the sky's own noise is
~1.3; shot noise grows where a speck darkens; mean signed error per ring 0.5 radii wide):

| Case | before: core / worst ring | after: core / worst ring | after core RMS |
|---|---|---|---|
| true profile, 6 specks r 3–26 px, 3–35 %, sky + texture | −1.9 … −30.6 / 0.9 … 7.8 | ≤ 0.26 / ≤ 0.22 | 0.48–0.69 |
| found by the stack (12 photos, f/11), re-measured in a 13th, r 1.4–13 px | −3.9 … −25.3 / 1.8 … 12.3 | ≤ 0.21 / ≤ 0.25 | 0.41–0.71 |
| f/2.8 photo, specks predicted from the f/8–16 map (r 5–50 px, 0.4–3.7 %) | −0.3 … −2.0 | ≤ 0.46 (the 0.6 % blob left: under the limit) | ≤ 0.68 |
| healed, 95 % and 70 % on a sky gradient | −120 / 39, −68 / 34 | 0.20 / 0.14, 0.06 / 0.11 | 0.99, 0.80 |
| 90 % in texture (divided, texture back) | −77 / 24 | −0.15 / 0.10 | 1.21 (healing: 13) |

Contact sheet by eye: `cargo run --release --example dustsheet -- <dir>` (dusty · removed · truth ·
error ×8 · "Visualize spots" before/after): no core, ring or halo visible even in the ×8 views.

**GPU ⇄ Rust parity**: `cargo run --release --example dustparity -- <dir>` then
`node app/frontend/scripts/glparity.mjs <dir>` renders the same edits through the real WebGL
shader in headless Chrome and the Rust renderer: spots only (landscape and portrait, divide +
heal) max 1 level, mean 0.004; straightened −3°, +0.4 EV, +15 contrast: max 2, mean 0.25.
`cargo test` also runs `app/frontend/scripts/gldust-check.mjs` (placement in the TS against values
the Rust test pins). The UI e2e (`e2e/tests/ui.rs`, Stream T) should add a step: "Remove dust" on
a fixture photo, then its existing GPU-vs-export parity comparison with spots in the edit.

## Real photos with injected dust (Stream EVAL's harness, Nov 2026)
`docs/research/dust/eval-2026-11.md` on the EVAL branch: 54 Unsplash photos resized to one 4000 ×
2667 sensor, 19 physically modelled specks per day (ordinary, 2 opaque clumps, 2 hairs, one at
the edge), day A (sky, sea, walls, f/1.8–32), day B (people, wide open), and A's dust-free twin.
Scored by EVAL's `eval.py` (CIELAB ΔE76 inside each shadow, against the clean twin); all
builds here in this branch's own target dir. `c0` = this branch's first commit (0bc8f11),
`now` = after the fixes below (091ab85).

| Day A | main | c0 | now |
|---|---|---|---|
| findable specks found | 9 / 16 | 8 / 16 | **12 / 16** (both opaque, deep #11, hair #17) |
| removal ΔE median (before 2.10) | 1.92 (hits only) | 1.32 | **1.31** |
| ΔE p90 | 9.8 | 9.9 | **3.9** |
| pairs made worse | | 21.7 % | **16.5 %** |
| opaque specks ΔE (before 12.4) | 12.4 | 12.4 | **2.5** |
| dust-free twin: worst brightening | | 11 levels (a texture false positive divided out) | **4** |
| f/32 photo: worst pixel | | 21 levels (over-corrected) | 5 (left alone: the map can't speak for f/32) |
| library `dust --remove` peak memory (detect + remove, 30 × 10.7 MP) | | 0.97 GB | **0.81 GB** |

Day B (people, f/1.4–4): 4 / 17 found both times; removal median 1.96 → 1.96. EVAL's own 1.7 GB
"remove + render" peak is its driver rendering every photo at full size in parallel; the
library never renders to remove dust.

What changed, each with a test that failed first: smoothness is judged on a closing of the
luminance near compact deep holes, so opaque and deep specks no longer mask themselves
(`finds_opaque_and_deep_specks`); hairs are found as lines and taken out as chains of dabs
(`finds_and_removes_a_hair`, core −18.6 → 0.01 levels); every spot is checked in its photo (a
prediction must look more like the speck than like nothing; a false speck on a clean photo is
never divided out: `a_speck_that_isnt_there_is_never_divided_out`); no prediction more than a
stop past the narrowest aperture a speck was seen at (`no_extrapolation_past_the_narrowest_aperture_seen`).
Still open: the texture false positive itself is still reported (78.5 %, 89.5 % in 4 scenes),
hair #16, day B's faint wide blobs, ordinary specks' median (1.07 vs 1.00 at c0: some
predictions in texture are now refused).

## Backgrounds at the frame's edge (detector v4, Nov 2026)
The background under each photo (and the stack's wide surround) was the mean of the smooth pixels
under a Gaussian window. Where the frame cuts that window off, the mean of a gradient sits at the
window's centroid, so a sky darkening towards an edge left a dark band there in every photo: in the
synthetic days (`synth::scene`, brighter to the right and down) about 120 of ~150 stack candidates
lay along the top and left edges, each fitted in every photo. Now, within the 3r blocks where the
window is cut off, a plane fitted to the same weighted pixels takes over from the mean (normalised
convolution of order 1, `masked_gauss_coarse`); in the open nothing changes. Candidates in the
synthetic days: 127 → 27, 160 → 29, 180 → 22, 148 → 17, 133 → 8, 274 → 145, none along an
edge. `gradients_and_vignetting_leave_no_edge_candidates`: 184 edge candidates → 0 with gradients
and 30 % corner vignetting; with 60 % (−1.3 EV, uncorrected and wide open) 400 → ~20 remain (a
quadric fit removed those too, but its block-to-block noise raised the stack's noise along the
edges of real photos and cost a speck on day B). Stream EVAL's days A, B and both clean twins
(54 photos): the same specks found and the same false positives as v3.

## Aperture model and body map
`dust::Aperture` per speck from its hits: `r(N)² = a0² + (k/N)²` (a line in 1/N²), `A·r²`
conserved; with one aperture only, `k` defaults to 0.022 (1.5 mm of filter over 36 mm, which the
real A7 V specks fit). It predicts the f/1.4–2.8 blobs from f/8 maps and says when they are under
0.5 % (`MIN_DEPTH`). `dust::body` merges a library's cached days per body: every speck's days,
"appeared" and "gone" (looked for, measurable where the model says it should show, seen in under a
quarter), and seeds a day's analysis with the body's present specks (confirmed on 2 photos, any
scene: what makes a day with few smooth frames find them).

## Speed and memory
Synthetic day (`examples/dustbench.rs`): 23 JPEGs of 7008 × 4672 (a 33 MP Sony's embedded preview,
q92, EXIF f/2–f/11), 6 specks; `dust::day`, no cache; Apple M3 Pro (12 cores), macOS 27.2.
Measured while other builds kept the load average at 60–130, so CPU time (user + sys) is the
fair comparison; both binaries built from their commits in the same target dir.

| Build | CPU time (user + sys) | Peak memory | Wall (under load) | Found |
|---|---|---|---|---|
| main (`f9e63eb`) | 36.0–38.6 s | 2.51–2.84 GB | 5.7–7.1 s | 6/6 |
| this branch, CPU decode (`SIFTSHOT_CPU_DECODE=1`; Windows' path) | 31.2–32.5 s (−14 %) | 1.56–1.67 GB (−40 %) | 5.8–9.2 s | 6/6 |
| this branch, ImageIO hardware decode (macOS default) | 26.9–27.1 s (−27 %) | 1.57–1.66 GB (−40 %) | 5.0–6.5 s | 6/6 |

Before the real-photo fixes (opaque specks, hairs, the in-photo check) this branch took 15 s
(ImageIO) / 20 s (CPU) and 1.0–1.7 GB here; the closing that lets deep specks be seen, run where
a texture-heavy day has dark detail, is most of the difference. (Earlier, at lower load: main 5.9 s wall for the same day.)

What changed: box blurs without transposes (running column sums over row bands); the stack's
background blur at 1/4 size (it is smooth at σ = 16); pass 1 keeps measurements, not pixels, and
works 4 photos at a time (`SIFTSHOT_DUST_PAR`); pass 2 prepares only the regions the fits can
reach (bit-identical to the whole-photo prep; whole photo when candidates are many) and fits a
photo's candidates in parallel; the grid fit is one pass per radius with the error in closed
form; on macOS the half-size decode goes to ImageIO (the media engine, DCT-scaled, 4 at a time:
~30 ms and a fifth of the CPU of `jpeg-decoder`, ~400 MB of decoder buffers on top),
`SIFTSHOT_CPU_DECODE=1` forces the CPU decoder. `SIFTSHOT_DUST_TIMES=1` prints where a day's
time goes. Recall stays 6/6 with the same 6 reports.

GPU: the per-pixel work left is small (pass 1 is decode + a few separable blurs, pass 2 a few
hundred tiny fits), so a Metal/wgpu port would mostly move data; the decoder was the cost worth
moving to hardware. Windows: the same CPU path (no regression); its hardware route is WIC's
DCT-scaled JPEG decode (`IWICBitmapSourceTransform`), not built yet.

## Real photos: what to run
On a day folder in a library (nothing is changed without `--remove`):
```sh
siftshot dust <day> --no-save                    # specks found, per body (no cache written)
SIFTSHOT_DUST_TIMES=1 /usr/bin/time -l siftshot dust <day> --no-save   # timings, peak memory
siftshot dust <day> --sheet /tmp/dust-sheet      # every speck before/after, by aperture
siftshot dust <day> --remove                     # save the spots in each photo's edit
siftshot xmp <day> --dry-run                     # the crs:RetouchAreas Lightroom would get
```
Check on the sheet: no ring or halo in "visualize (removed)"; healed cores match their
surroundings; f/2–2.8 photos get only the specks the map predicts are visible.

## Lightroom spots
`lightroom-retouch-areas.md`: how `crs:RetouchAreas` / `crs:RetouchInfo` are written (verified against
the catalog's own values): X/Y normalised to the stored (unoriented, uncropped) image, radius `SizeX` a
fraction of the long edge, `OffsetY` is the source's absolute Y. Our sensor coordinates map directly.
The XMP writer (`xmp::lr_spots`, `retouch_xml`) writes each spot as an ACR 17 heal circle: same
centre, radius out to where the speck takes < 0.5 % (1.2–3.5 half-depth radii), feather 0.5,
source = our heal source or 2.5 radii beside it towards the centre. siftshot owns
`crs:RetouchAreas` only while it is absent or exactly what it wrote (`siftshot:Retouch` hash):
spot removal done in Lightroom is never replaced.

## Next
- Real photos: the commands above on several days and apertures; tune `HEAL_FROM`, `MIN_DEPTH`
  and the edge rule on them.
- Windows: WIC scaled decode for the dust pass; timings natively.
- Hairs and other long shapes: a brush-like spot (the detector finds round specks only; a hand-placed
  spot with a large heal reach covers a short hair).
- Weak spots, partly addressed: wide blobs are now fitted at half size when over 24 px (no 40 px
  window limit); specks within 2 radii of the frame edge are accepted on stronger evidence (≥ 5
  photos, ≥ 80 % of those that could show it, ≥ 4 scenes; untested on real edges, where two false
  positives came from before); days with few smooth frames are seeded from the body map. The body
  map's seeds don't invalidate a day's cache: re-run a day (`--no-save`, or delete its cache) to
  use specks found on later days.
