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

Recall 5/5, precision 5/5: the moving person and a 20 %-deep speck sitting in the textured half are not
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

## Lightroom spots
`lightroom-retouch-areas.md`: how `crs:RetouchAreas` / `crs:RetouchInfo` are written (verified against
the catalog's own values): X/Y normalised to the stored (unoriented, uncropped) image, radius `SizeX` a
fraction of the long edge, `OffsetY` is the source's absolute Y. Our sensor coordinates map directly.

## Next
- Removal in the edit: `develop::Edit.spots` (centre, radius, hardness, depth, heal offset), divide by
  `exp(−a·P(ρ))` in linear light in both `develop.rs` and `gldevelop.ts`, heal fallback for opaque
  specks or hairs; "Remove dust" per photo and per day in the viewer; e2e parity check.
- "Visualize spots" overlay (circles, plus a high-contrast residual view via a mipmap ratio in WebGL) and a
  Dust filter chip in the day view.
- Aperture model per speck: radius ≈ √(a² + (k/N)²), darkening × area conserved, to predict faint wide
  blobs at f/1.8–2.8 from narrow-aperture maps and say when a speck is too faint to matter.
- Body map across days (seed a day's candidates with the body's known specks; report specks appearing
  and disappearing over time).
- `spot → crs:RetouchAreas` pure function for the XMP writer (format notes are done).
- Real-photo HTML report at several apertures; speed on Windows natively and the Mac.
- Weak spots: fit radius of very wide blobs is limited by the window (≤ ~40 px at half size); specks
  within 2 radii of the frame edge are not judged; days with few smooth frames find little.
