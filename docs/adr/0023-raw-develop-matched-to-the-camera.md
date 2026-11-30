# 0023. Raw photos are developed from their sensor data, matched per photo to the camera's own JPEG

- Status: accepted (stream RAWDEV, 2026-11-30; owner's direction: the camera JPEG is the colour proof)
- Date: 2026-11-30

## Context

Until now every render of a raw (exports, `siftshot render`, Publish's JPEGs, Copy picture, the Edit view) started
from the JPEG the camera embedded in the raw, or the camera's Fine JPEG beside it (`develop::pixels_of`). That
picture already carries the camera's sharpening ("Sharpness: Normal"), its noise reduction and JPEG compression.
The owner's club look brightens dark flash frames by +0.4 to +1.5 EV and pulls Blacks to −65, which magnifies the
sharpening halos, noise and compression blocks: skin turned "crunchy", on one woman "so much it makes her look
old". Pop and Sheen were ruled out (faces are kept out of both; renders with and without them are identical on faces).

The owner approved the current edits on the camera's rendering and insists skin tones stay as shot, so a raw base
must match the camera's tone and colour closely, and land on exactly the same frame (crops, the subject mask, face
keep-outs and spot healing are fractions of it).

Options looked at:
- **Core Image's RAW engine** (`CIRAWFilter`, macOS): supports the owner's Sony ILCE-7M5 (listed as "Sony Alpha
  ILCE-7M5" among 942 models on macOS 27.2; native size 7008×4672 = Sony's default crop). Sharpness and detail can
  be set to 0, noise reduction tuned, output scene-linear (boost 0). Apple's colour, not Sony's.
- **A Rust raw decoder off the Mac**: `rawler` and `rawloader` are LGPL (refused by `deny.toml`); LibRaw bindings are
  LGPL/CDDL. LightCraft's own decoders are MIT OR Apache-2.0 but live in a 37k-line workspace that isn't published
  as a crate. The A7 V's "Lossless Compressed RAW 2" is tiled lossless JPEG (4 components, one 2×2 quad per sample),
  which `src/ljpeg.rs` already decodes for DNG, and newer Sony bodies keep black level, white level and as-shot white
  balance in plain tags of the raw IFD (0x7310, 0xC61D, 0x7313). So an in-house ARW reader is small.
- **Matching the look**: a hand-tuned global base curve per camera, or a per-photo fit against the camera's own
  JPEG of the same frame, which every ARW carries.

## Decision

1. **`src/rawdev`** develops raw photos for every *output* render; the grid, culling and thumbnails (edited tiles
   included, `develop::Base::Camera`) keep the fast embedded previews.
   - **Scene-linear RGB**, the camera's default crop, as stored (orientation applied later like every picture):
     - the in-house Sony ARW decoder first wherever it reads the file (`rawdev::arw`: lossless compressed,
       uncompressed and compressed "ARW2"; `rawdev::demosaic`: black level, as-shot WB, Malvar–He–Cutler with each
       interpolated value held inside its neighbours' range, so nothing overshoots or sharpens; colour noise
       reduction on R−G/B−G, radius by ISO; half size and below from whole 2×2 quads);
     - then Core Image on a Mac for every other camera (`apple::rawfilter`: boost 0, sharpness 0, detail 0,
       contrast 0, local tone map 0, luminance NR 0.10–0.40 and colour NR 0.45–0.75 by ISO, lens correction off,
       extended range on). `SIFTSHOT_RAW_ROUTE=coreimage|arw` forces one.
     - The in-house route goes first on a Mac too because on the owner's frames it matched the camera closer (skin
       ΔE00 1.1–1.9 against 1.2–2.5), ran about 1.3–2× faster, kept more fine detail without halos (Core Image's demosaic
       is softer), and renders the same on every OS.
   - **The camera match** (`rawdev::fit`), per photo, with the embedded JPEG as the proof: both pictures area-
     averaged to 1024 px on the long edge and softened (3×3 binomial) so detail, sharpening and blocks drop out;
     pixels the camera clipped (any channel ≥ 250) and near-black ones (all < 3) left out; then
     `display = T(M · rgb) + cube(…)`: a 3×3 matrix (WB and the camera's colour rendering, held towards identity),
     one monotone tone curve shared by the channels (binned in log exposure, pool-adjacent-violators), and a 9³
     residual cube over display RGB (shrunk means: the camera's saturated colours, which a matrix and one curve
     can't hold). Above where the camera starts clipping, a shoulder reaches near-white (0.975) at the camera's
     white point and eases on towards white, so the raw's extra highlight detail rolls off instead of copying the
     clip. Only the centre 85% counts, weighted down at edges.
   - The camera corrected vignetting on its sensor data, before its curve; siftshot's lens step multiplies linear
     light after it. So the fit sees the raw with Sony's vignetting gain applied, and the base is rendered as
     `display(T(gain · rgb)) ÷ gain` in linear light: the lens step's gain gives back exactly the camera's way.
   - A fit worse than ΔE76 8, an aspect more than 0.5% from the camera's picture, or any read failure falls back to
     the camera's picture; the failure is remembered per file in the process, so the lens step follows what was used.
   - The fitted model is cached per photo in `<cache>/siftshot/rawdev/v<VERSION>/<content key>-<route>.bin` (the
     thumbnails' content key: size + first and last 64 KB), so the Edit view and every export use the same fit and a
     moved photo keeps it. `rawdev::VERSION` keys the cache and the Edit view's developed source.
2. **Geometry**: the raw develop is the default crop, which for these Sony files is the frame of the embedded JPEG
   (7008×4672 from a 7168×5120 mosaic, origin 12, 8). `develop::Decoded { developed }` tells the lens step which
   picture it corrects: a raw develop takes every correction Sony's parameters hold (`lens::decide`'s Sony branch
   now also serves `Picture::RawDevelop`; distortion is what siftshot already applied to the camera picture of
   these files, Lens Comp. distortion being off), so the corrected frames coincide.
3. **Switch**: Settings `develop_from_raw` (on by default, Settings › General), `siftshot render --camera-picture`
   for one render, `SIFTSHOT_RAW_DEVELOP=0|1` overriding both. `develop::pixels_of` prefers a RAW's JPEG twin only
   when the raw isn't developed.
4. **The Edit view** gets its WebGL source from `thumb://…&d=1` (`Thumbs::get_developed`: the raw develop at the
   2560 rung, upright, cached on disk) and the matching lens table (`lens_correction` asks `rawdev::develops`); the
   Rust fallback preview caches the developed pixels per photo (`DEV_CACHE`). 100% zoom stays the camera's pixels.

## Consequences

Measured on the owner's frames (examples/rawdev.rs, no edit, lens correction on, both renders full size;
Apple M3 Pro, other builds sharing the machine). ΔE is measured at 1/6 size, so only tone and colour count:

| Frame | Fit vs camera JPEG (1024 px, unclipped) ΔE00 | Skin ΔE00 | Mid-grey ΔE00 (pixels) | Geometry, textured patches |
|---|---|---|---|---|
| DSC01019 (bearded man) | 1.16 | 1.19 | 1.85 (21.5k) | ≤ 0.26 px |
| DSC01075 | 1.10 | 1.88 | 12.9 (211: no neutral greys under purple light) | centre 0.05 px |
| DSC01082 (bald head) | 0.97 | 1.28 | 4.42 (3k) | ≤ 0.19 px |
| DSC01112 | 1.14 | 1.34 | 2.07 (37k) | ≤ 0.33 px |
| DSC01015 (two women) | 1.23 | 1.31 | 1.80 (4k) | ≤ 0.56 px |
| DSC00946 (portrait, orientation 6) | 0.67 | 1.12 | 2.18 (7.8k) | centre 0.04 px |
| DSC01088 (portrait, orientation 8) | 1.03 | 1.13 | 7.97 (584) | ≤ 0.45 px |

(Core Image instead: fit ΔE00 0.91–1.42, skin 1.20–2.52.) Tone: within ±1 L* of the camera from L* 0 to 70 on every
frame (mostly −0.2 to −0.8); above, coloured light sources the camera clipped come out darker and with detail (the
roll-off). The synthetic test `rawdev::tests::a_raw_develop_lands_on_the_camera_pictures_features` puts three
features at the same output pixel (≤ 0.35 px) from the raw and from the camera's picture, through a crop and a 3°
straighten, upright and in orientation 6. Time, `siftshot render --size 8192` one after another over 69 picks:
1.43 s per photo from the camera's picture, 2.51 s from the raw with fitting, 2.29 s with the fits cached.

- Exports of raws are slower than from the camera JPEG: about 0.9 s more per full-size photo once fitted (the fit
  adds about 0.2–0.9 s the first time per photo, then comes from the cache); a 70-photo full-size export about a
  minute longer. The Edit view's developed source takes about a second the first time per photo, then the disk cache.
- Older Sony bodies whose levels and WB are only in the encrypted SR2 block, and other makes, develop through Core
  Image on a Mac and fall back to the camera's picture elsewhere (as before). LightCraft's MIT/Apache decoders are the
  path to more makes off the Mac if they're ever published as a crate.
- Saturated light sources the camera clipped (purple and cyan club lights) render whiter and with more gradation
  than the camera's JPEG; that's the roll-off, not a mismatch in skin or mid-tones.
- With `Edit.lens` off, the base keeps the vignetting divide (corners a little brighter than an uncorrected raw).
- Amends ADR 0016: "the gain arrives with the ARW raw develop" has arrived; ARWs now get Sony's full correction.
