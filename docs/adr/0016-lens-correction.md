# 0016. Lens correction: the file's own data first, lensfun as a downloaded component, never twice

- Status: proposed
- Date: 2026-11-27

## Context

Photographers expect lenses to be recognised and corrected (distortion, vignetting, lateral
chromatic aberration) without choosing a profile. Siftshot edits the camera's own rendering of an
ARW (its embedded full-size JPEG), which the camera has usually corrected already; DNGs without a
usable preview are developed from raw by `dng.rs`, which corrects nothing. Correction data exists in
three places: inside the files (Sony's raw correction parameters, DNG opcodes), in the open lensfun
database (CC BY-SA 3.0 data, LGPL code), and in Adobe's proprietary profiles. The research is in
`docs/research/lens.md`.

## Decision

1. **Detection** reads EXIF LensModel / LensMake / LensSpecification, focal length, aperture and
   subject distance, plus Sony's maker-note Lens Comp. settings. A lens the file doesn't name, or
   without a focal length, is unknown: **unknown is never corrected**.
2. **Never twice.** A camera-rendered picture (a raw's embedded preview, a JPEG/HEIF) is corrected
   only for the parts the file says the camera had off; when it doesn't say, nothing. A DNG preview
   counts as corrected (its renderer applied the opcodes); siftshot's own raw development, and an
   ARW raw develop when it exists, needs everything. Exports and edited files are left alone.
3. **Sources, in order**: (a) the file's own data (Sony 0x7032/0x7035/0x7037 decoded as darktable
   does; DNG WarpRectilinear / FixVignetteRadial), (b) **lensfun as the "lens-profiles"
   component** for what the file lacks, (c) nothing, with the reason shown in the viewer and in
   `siftshot info`.
4. **lensfun is data, not code.** Its models are re-implemented from its documentation; no lensfun
   code is linked or shipped, so LGPL doesn't apply. The database is downloaded by the user's copy
   at the repository's newest commit (ADR 0003: latest, never bundled or pinned), each file checked
   against the git blob id GitHub lists, swapped in like every component, and credited (name,
   CC BY-SA 3.0, link) in the component's description. Siftshot doesn't modify or republish it, so
   ShareAlike has nothing to attach to. Adobe's LCP profiles are not used. Licence rules (agreed with the OSS audit): never link lensfun's LGPL-3
   library; parse the XML in Rust; prefer the checksum-verified download at latest; if the database
   is ever shipped, it stays separate data files with attribution and its licence, and any adapted
   version of it stays CC BY-SA 3.0.
5. **One model, one table.** Every source becomes a radial model (per-colour source-radius
   multiplier + vignetting gain around the optical centre), laid out per photo as a 64-entry table
   with the auto-fill zoom folded in. The export path (`lens::correct`, rayon) and the WebGL
   preview (`glens.ts`, one pass: three texture reads and a uniform-array lookup) apply the same
   table the same way, in linear light, before straighten, crop and tone.
6. **Per photo**: `Edit.lens` = `auto` (default) | `off`.
7. **Lightroom**: an edited photo's sidecar gets `crs:LensProfileEnable`, `crs:LensProfileSetup =
   "LensDefaults"` and `crs:AutoLateralCA` (1 in Auto, 0 when off), merged like every other
   setting. Profile names are never written (siftshot can't know Adobe's).
8. **Dust stays in sensor coordinates**; `Correction::sensor_to_output` maps a speck through the
   orientation and the distortion.

## Consequences

- Today most ARWs show "Already corrected in camera": the gain arrives with the ARW raw develop
  (ROADMAP), where Sony's own data then applies in full, and for bodies set to Lens Comp. Off.
- The lens-profiles component needs GitHub (two API calls per check, 60/h unauthenticated); when it
  isn't installed or GitHub is unreachable, corrections come from the files alone (ADR 0001).
- Other brands' in-file data (Fujifilm, Olympus, Panasonic, Nikon, Canon) and their in-camera
  settings aren't read yet: their JPEGs are left as rendered; their DNGs work.
- Measured (synthetic tests `cargo test --lib lens::`, `examples/lensbench.rs` release, and the
  shader in headless Chrome/ANGLE Metal; Apple M3 Pro, while other builds shared the machine):

| Check | Result |
|---|---|
| Smooth pattern through barrel distortion + lateral CA + 35 % corner vignetting, corrected | mean error 12.4 → 0.18 (8-bit levels, inner 90 %) |
| Dot grid, worst dot position | 2.82 px → 0.009 px |
| Dust speck through EXIF orientation 6 + off-centre optical centre | moved 4.3 px; predicted within 0.09 px |
| Export (`lens::correct`) vs an emulation of the WebGL shader | ≤ 1 level everywhere |
| 33 MP (7008 × 4672) lens correction, export path (rayon) | 0.53–0.73 s (45–62 MP/s); straighten on the same frame 0.27–0.39 s |
| 1600 px Rust preview fallback | 70 ms |
| Table for a photo (64 entries + auto-fill search) | < 45 ms, once per photo |
| WebGL preview, 2400 × 1600, full develop shader | 0.60 ms/frame with lens on, 0.61 off: no measurable cost |
| Real lensfun database (56 files, 1,580 lenses, 1,059 cameras) | parsed in ~1 s (debug build), cached per installed version |

## Addendum (2026-11-30, ADR 0023)

The ARW raw develop exists (`rawdev`). A photo rendered from it is `Picture::RawDevelop` (the caller says so:
`lens::correction(…, developed)`, `develop::Decoded::developed`), and Sony's in-file parameters then apply in full
(distortion, vignetting, CA). Its vignetting is balanced so the result equals the camera's correction on the sensor
data (ADR 0023 §1). Thumbnails and the camera's picture keep the rule above.
