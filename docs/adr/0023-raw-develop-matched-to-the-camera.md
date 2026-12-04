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
  and newer Sony bodies keep black level, white level and as-shot white balance in plain tags of the raw IFD (0x7310,
  0xC61D, 0x7313). (Since replaced by craft-raw: see the addendum.)
- **Matching the look**: a hand-tuned global base curve per camera, or a per-photo fit against the camera's own
  JPEG of the same frame, which every ARW carries.

## Decision

1. **`src/rawdev`** develops raw photos for every *output* render; the grid, culling and thumbnails (edited tiles
   included, `develop::Base::Camera`) keep the fast embedded previews.
   - **Scene-linear RGB**, the camera's default crop, as stored (orientation applied later like every picture):
     - craft-raw's sensor data first wherever it reads the file (`rawdev::sensor`: every Sony mode and the Bayer makes
       the addendum lists; `rawdev::demosaic`: black level, as-shot WB, Malvar–He–Cutler with each
       interpolated value held inside its neighbours' range, so nothing overshoots or sharpens; colour noise
       reduction on R−G/B−G, radius by ISO; half size, the default whenever the output fits, from whole 2×2 quads:
       see the addendum);
     - then Core Image on a Mac for what craft-raw doesn't read (`apple::rawfilter`: boost 0, sharpness 0, detail 0,
       contrast 0, local tone map 0, luminance NR 0.10–0.40 and colour NR 0.45–0.75 by ISO, lens correction off,
       extended range on). `SIFTSHOT_RAW_ROUTE=coreimage|craftraw` forces one.
     - Siftshot's own develop goes first on a Mac too because on the owner's frames it matched the camera closer (skin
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
   Rust fallback preview caches the developed pixels of the last three photos (`DEV_CACHE`), so slider moves only
   render. 100% zoom stays the camera's pixels.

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
- Saturated light sources the camera clipped (purple and cyan club lights) keep their colour since the trail-colour
  addendum below (before it they rendered whiter, with more gradation, than the camera's JPEG).
- With `Edit.lens` off, the base keeps the vignetting divide (corners a little brighter than an uncorrected raw).
- Amends ADR 0016: "the gain arrives with the ARW raw develop" has arrived; ARWs now get Sony's full correction.

## Addendum: half size by default, and faster (stream RAWFAST, 2026-11-30)

Owner's decision: a half-size "superpixel" develop, "similar to what Sony does in camera anyway", is the default
whenever the output fits it.

- **Half size** (`demosaic::Mode::Half`): one pixel per 2×2 quad, green the mean of its two greens (centred on the
  quad), red and blue each moved the quarter pixel from its sample to the quad's centre (9/16, 3/16, 3/16, 1/16 over
  its own and the next quads on the far side), for whichever corner the CFA (re-indexed to the default crop's
  origin, odd or even) puts them in. Chroma NR at half the full-size radius, rounded up (the same reach on the
  sensor); the camera match is the same fitted model (still fitted on the plain quad means at 1024 px, so fits and
  full-size pictures are unchanged). An A7 V gives 3504×2336.
- **When**: `rawdev::half_serves`: the size asked for is at most the half-size long edge plus the margin
  `develop::render_sized` adds (2% + 4 px, `develop::decode_size`), which already grows with the crop (a 2048 px
  sharing export of a 50% crop needs ~4180 source px: full size). So the Edit view (2400/2560), shares (2560),
  sharing/web exports, Nexxara web sends, `look` and `siftshot render --size N` take half size whenever the cropped
  output fits; full size only when it really needs more.
- **Geometry**: `rawdev::tests::a_raw_develop_lands_on_the_camera_pictures_features` now also runs the half-size
  path (orientations 1, 6, 8; crop origins even and odd): features land within 0.06 px of the camera's render at
  that scale (limit 0.5); `demosaic::tests::half_size_channels_share_the_quads_centre` checks all four CFA phases.
- **Caches**: half-size develops are kept on disk in `<cache>/siftshot/rawdev/v<VERSION>/half/<content key>-r<NR>.rgb`
  (8-bit RGB as the camera match rendered it, before edits, orientation and the lens step; the header holds a key
  of the vignetting divided out, so an added lens profile refreshes it), least recently used first past 2 GB (~80
  photos of 24.5 MB; `SIFTSHOT_RAWDEV_HALF_MB`, 0 switches it off). A hit needs no sensor read: the Edit view's
  source, shares and web exports of a photo developed before come back in ~50 ms. The Rust preview keeps the last
  three photos' decoded pixels (`DEV_CACHE`). `VERSION` is 2 (half-size pictures changed).
- **Speed, same pictures**: the full-size path and the fit keep their arithmetic exactly (results to the bit):
  MHC reads a padded plane of the band's normalised samples instead of mirroring per tap; the chroma NR's two
  passes run in parallel (rows; columns a 256-column strip per task, row by row); the camera match is applied in
  staged vector loops (`fit::Model::apply_many`, tested equal to `apply` bit for bit); the fit's per-sample work
  (curve logs and table, the matrix's curve inverses, the cube's bases, ΔE) runs in parallel with every sum kept in
  its order; the camera's picture decodes while the sensor data is read. `stats` (for `render --json`) sorts by
  radix (the same order). Checked: `examples/rawdev.rs --identity` (full-size develop and render of DSC01019,
  DSC00946, DSC01112 against main: 0/255 difference), and `siftshot render --size 8192 --json` of four edited
  picks by main and by this build: byte-identical JPEGs and stats, raw and camera paths.
- A 3D LUT for the camera match was not used: it can't give the same pictures, and the per-pixel model is ~25 ns.

Measured on the M3 Pro **while other builds loaded it to 30–45** (so absolute times are about twice an idle
machine's; main and this build ran interleaved, file by file). `siftshot render` on 10 of the edited picks
(one process per photo, the owner's edits included, mean s):

| | main | now |
|---|---|---|
| full size (8192), fit first time | 3.65 | 3.04 |
| full size, fit cached | 2.92 | 2.28 |
| half size (sharing 2048), first time | 1.19 | 0.94 |
| half size, cached (now: from the half-size cache) | 0.77 | 0.48 |
| camera's picture, full size | 2.20 | |

The Edit view's source (`--preview`, 2560 rung, 5 picks): first open 694 → 425 ms, fit cached 224 → 179 ms, again
(disk cache) 228 → 53 ms. Per step (`--profile`, DSC01019, wall): chroma NR rows 379 → 67 ms, fit included 1160 →
566 ms, full develop with the fit cached 574 → 394 ms, `render_sized` 8192 705 → 458 ms and 2560 156 → 46 ms. What
remains at full size is applying the camera match (~25 ns a pixel, ~0.3 s of 33 M pixels on a loaded machine), and
outside rawdev the edit's own tone, Pop and Mist (≈1.2 s of a loaded full-size render) and the JPEG encode.

## Addendum: coloured lights keep their colour (stream RAWFAST, 2026-11-30)

Owner's request: light trails and LEDs the camera's JPEG clipped to white (purple, pink, blue) should stay coloured
where the raw still holds their colour, brightest at the core, instead of bleaching like the camera.

- `fit::Model` keeps the curve's **knee** (where the fitted knots end and the shoulder starts: the camera begins to
  clip) and the camera's **white point** (cached models are `SRDM2`; `rawdev::VERSION` 3, `develop::RENDER_VERSION` 4).
- Below the knee nothing changes (skin, mid-tones, shadows: the same values to the bit, `below_the_knee_nothing_changes`).
- Above it (any channel past the knee after the matrix), `Model::trail`: the pixel is rendered as the fitted mapping
  (curve and cube) renders it exposed down to the knee, i.e. the camera's own unclipped rendering of that colour,
  then brightened in linear light so its brightest channel follows the curve. Hue and saturation stay those at the
  knee, where it equals the per-channel mapping (no seam, no blend region); brightness rises towards the core;
  nothing leaves sRGB (the curve keeps every channel in 0…1).
- **Whitening**, by mixing towards the grey of the brightest channel (which keeps the hue): as the raw's middle
  channel goes from 0.25 of the sensor's white to clipping (one clipped channel still leaves a colour, two don't),
  and, for a light the raw holds, only from 2 stops past the camera's white point over 3 more. Where the raw clipped
  in every channel (its smallest channel from 0.5 to 1 of white) it goes back to the per-channel white, as before.
- The fit's ΔE (the fallback threshold) is measured on the per-channel camera match, so which photos develop
  doesn't change.
- Tests (`rawdev::fit::tests`): a saturated purple source unclipped in the raw and clipped in the camera's picture
  keeps its hue within 5° from the knee to 3 stops over it, stays saturated (> 0.6, where the per-channel shoulder
  had fallen under 0.5) and never gets darker as it brightens; a source the raw clipped stays neutral white.
- Seen at 100% (before / after, no lens step): DSC01123's red arc a little deeper red; DSC00962's and DSC00954's
  purple washes stay purple instead of pink-white, with white cores fading into them where the raw clipped.

## Addendum: the sensor data read by craft-raw (stream HDR, 2026-12-03)

Owner's decision: "re-litigate ADR 0023: use proper third-party code". The in-house Sony ARW decoder (`rawdev::arw`:
lossless JPEG tiles, uncompressed, ARW2) is replaced by LightCraft's `craft-raw` (MIT OR Apache-2.0, `craft-libs` at
the same pinned revision as `craft-gainmap`; features `arw nef cr2 cr3 raf rw2 orf pef srw`, plus `dng jxl`). What
stays Siftshot's: the demosaic, the camera match, the HDR gain plane, the caches and Core Image as the Mac's fallback.
`rawdev::sensor` (named `arw` until 2026-12-03) only turns craft-raw's `RawImage` into the same `Mosaic` (default crop inside the active area, black
per CFA position with row/column deltas folded into the samples, white, CFA phase at the crop's origin, as-shot white
balance), so everything downstream is unchanged.

**Measured before deleting** (7 of the owner's A7 V lossless frames, ISO 100–6400, orientations 1, 6, 8, copies):
- the mosaic: every sample of the whole frame, crop (12, 8) 7008×4672, black, white, CFA, white balance identical;
- `rawdev --identity`: full-size develop and render 0/255 different on all 7;
- ΔE to the camera (ΔE00 1.01 / 1.29 / 0.67 / 1.00 / 1.77 / 1.75 / 1.95) and the five-place geometry identical;
- time: mosaic read 30–45 → 45–51 ms (the whole file is read), a develop no slower (interleaved, 14 runs each:
  573 → 523 ms, fit cached 389 → 326 ms, inside the machine's noise).

**Geometry guards** (crops, subjects, keep-outs and spots are fractions of the camera picture's frame, so a decoder's
crop must be that frame; both refuse to the camera's picture, Core Image on a Mac):
- a full-size camera JPEG (90% of the crop's long edge or more) must be exactly the crop's size (`same_frame`): craft-raw
  frames a Pentax K-1 PEF as its active area, 7380×4932, where the camera's is 7360×4912;
- the raw's picture, through the fitted match, may land at most 0.2 px of the 1024 px fit copy off the camera's
  (`frame_shift`, the middle 60%, gradient block matching): catches a crop placed from the image size alone on a
  reduced preview (an A6000 ARW2 off by 2.0 px of 1024, ≈12 px; a G9 RW2, a GFX 50S RAF). The owner's frames: 0.00–0.08.

**Sony's raw types** (real files: the owner's library, raw.pixls.us and rawdb.dnglab.org CC0 samples; ΔE00 of the fit):

| Type (TIFF compression, SonyRawFileType) | Status | In the app |
|---|---|---|
| Lossless compressed L (7, type 4), full frame and APS-C | supported, real files (A7 V, A7 IV, A1) | develops from raw, pixel-identical to before; ΔE 0.67–1.95 (A7 V), 1.39 (A7 IV), 5.05 (A1, Core Image 5.33) |
| Lossless compressed M / S (7, YCbCr) | supported, real files (A7 IV M and S) | develops from raw: linear RGB, no demosaic (`Mosaic::rgb`), half size a 2×2 mean; frame = the camera's (centre 0.01 px; Core Image's M was 4 px off) |
| Compressed RAW 2 / HQ, ARW 6.0 (32766, type 6) | supported, real A7 V files (Compressed FF and APS-C, HQ APS-C) | develops from raw (new: the old decoder never read it); ΔE 0.83–1.01, frame same, centre ≤ 0.1 px |
| Uncompressed (1, type 0), 12- and 14-bit | supported, real files (A7 IV, A7 III, A7R II); synthetic test | develops from raw (the A7R II sample's fit is ΔE 11, over the limit for Core Image too: camera picture) |
| Compressed ARW2 / cRAW (32767, 8 bits a pixel, type 2) | supported, real files (A7 IV, A7 III, A6000); synthetic test | develops from raw where the frame checks pass (A6000: crop placed 12 px off, refused → Core Image / camera picture) |
| SR2 (DSC-R1, encrypted SR2SubIFD) | decoded, untested beyond one file | its only preview is 640 px, under the fit's 1024: camera picture |
| SRF (DSC-F828, four colours) | not supported (RGBE CFA) | Core Image on a Mac, else the camera picture |

**Other makes now developed off the Mac** (when the fit is under ΔE 8 and both frame checks pass): Canon CR2 (5D III,
same frame, ΔE 1.23) and CR3 (R6, ΔE 0.73, centre 0.00 px), Nikon NEF (the Z 6 sample fails the fit for both routes),
and any Bayer RAF / RW2 / ORF / PEF / SRW whose frame matches. The camera picture for the fit comes from craft-raw's
preview reader where Siftshot's TIFF reader finds none large enough (CR2's strip, CR3, RAF, RW2, ORF). Not developed:
X-Trans RAF, compressed ORF (craft-raw refuses), and files whose frame doesn't match (above). A file craft-raw fails on
is remembered by path, size and time, so `readable` says no without probing again. Siftshot doesn't read CR3/RAF/RW2
orientation (`media::read_meta`), a gap the camera-picture path has too.

**DNG too**: `dng.rs` (DNGs without a full preview, rendered with the file's own profile) reads the file through
craft-raw and `sensor::mosaic`, and keeps only the rendering; `ljpeg.rs` is gone. The test DNG in `tests/e2e.rs` now
carries `DNGVersion`, as every real DNG does, and is built with craft-raw's lossless-JPEG encoder. A DefaultCropSize or
ActiveArea that doesn't fit is craft-raw's to correct (the whole active area, `RawNotices::default_crop_adjusted`),
so those hostile files now develop at a safe size instead of being refused; the test checks the size.

**Distortion before the fit** (2026-12-03): the camera's picture is in the corrected geometry wherever the camera
corrected distortion (Nikon's Z lenses always, Sony's with Lens Comp. on), so the fit copy of the raw is warped by
the same correction the export's lens step applies, then matched. One rule for every make, by what the file's data
is: a file's own warp (DNG opcodes, and the ones craft-raw derives from Nikon's NEFInfo) already holds the camera's
framing and is used as written; a model of the lens alone (Sony's raw parameters, profiles, lensfun) is framed by the
auto-fill, which lands Sony's exports within 0.1 px of the camera's picture. On samples: Nikon Z6 develops at
ΔE00 1.10 (was the camera's picture, ΔE 9.7), A1 2.46 (5.05), A7R II through Core Image at 1.65 (was the camera's
picture), the owner's A7 V frames unchanged (Lens Comp. off). Fit cache `VERSION` 4.

`cargo run --release --example rawdev -- --survey <folder>` prints, per file, the Sony raw type, whether craft-raw's
route read it, its frame against the camera's JPEG, the route that developed it and the fit's ΔE (or that the app uses
the camera's picture; `SIFTSHOT_LOG=warn` says why): the owner's check on test frames shot in each of the A7 V's modes.

## Addendum: X-Trans, CR3/RAF metadata and Sony's records from LightCraft's libraries (2026-12-04)

Owner's decision, after a review of what Siftshot still reads itself where `craft-libs` already does: use
craft-develop for X-Trans, craft-metadata for the files Siftshot's TIFF reader can't open, and craft-raw for Sony's
lens records. Checked on the owner's 611 A7 V ARWs and on raw.pixls.us CC0 samples (X-T3, X-T4, X-T50, EOS R6, G9),
plus rotated copies (exiftool, Orientation 6 and 8).

- **X-Trans develops on every OS** (`rawdev::sensor::xtrans`): craft-develop's sensor stage (levels, white balance
  before its X-Trans demosaic, the default crop) hands over linear camera RGB as `Mosaic::rgb`; everything after is
  Siftshot's. OpcodeList3 is cleared first: craft-develop would lay the RAF's lens warp on the picture and Siftshot's
  lens step would lay it again (the first measurement found exactly that: frames 1.3 px of 1024 off). Against Core
  Image on the Mac, ΔE00 over the whole picture: X-T3 1.47 (Core Image 1.46), X-T4 1.39 (1.37), X-T50 4.04 (4.63);
  geometry the same to 0.05 px; 0.6–1.1 s against 1.0–1.8 s. Off the Mac these had the camera's picture only.
- **CR3 and RAF metadata** (`media::read_meta`, `lens::exif::read_other`): Siftshot's TIFF walk returned nothing for
  them, so their shot time was the file's modification time (an import filed them under the day they were copied),
  with no camera, lens, exposure or orientation. `craft-metadata` reads the first MB. Every sample now lands in its
  shot day with time, offset, sub-second, camera, lens and exposure; rotated copies read 6 and 8 and render upright.
  The lens is identified, so their corrections apply: the RAF's own tables (craft-raw) for the X-T3 and X-T4,
  lensfun for the X-T50 and the R6. Not read for these makes: the camera's own correction settings.
- **Where the file doesn't say whether the camera corrected distortion** (CR3, RAF), the fit tries the warp, then
  none (`rawdev::match_camera`): the R6's JPEG isn't corrected (with the warp, 3 px of 1024 off; without, it develops,
  fit ΔE 0.61). Files that say are fitted as before.
- **Embedded previews** (`preview::embedded`): craft-raw's preview reader where Siftshot's TIFF walk finds nothing as
  large as asked. `siftshot render --camera-picture` failed for every CR3, RAF and RW2 sample before; all render now,
  upright.
- **Sony's lens records** (`lens::exif::sony_records`): read through craft-raw's `RawInfo::lens_metadata` (the raw
  IFD's tags, the encrypted SR2SubIFD copy when the raw IFD lacks one, malformed records dropped) instead of Siftshot's
  own tag reading; darktable's conversion (`SonyParams::radial`) stays, as craft-raw validates its own only on the
  A7R IVA, A7R VI and A7CR. On all 611 ARWs the tables are identical value for value, and `siftshot info` reports the
  same lens, source and corrections for every file. craft-raw needs the whole file, so the correction data moved out
  of `exif::read` (a few KB, all the catalog and the lens list need) into `exif::corrections`, read only where a
  correction is worked out; that also stopped the catalog reading every non-Sony raw whole for its DNG opcodes.
- Fit cache `VERSION` 5 (the fit's lens inputs changed for CR3 and RAF).

Still the camera's picture: the G9 RW2 sample (frame 0.95 px of 1024 off, as before). RW2's ISO (Panasonic's own tag)
isn't read.
