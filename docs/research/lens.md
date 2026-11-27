# Lens detection and correction

Research for "auto lens detection and profiles" (ADR 0016). Where a camera file says which lens
took it, what correction data exists in the file or in open databases, what Lightroom does, and how
siftshot avoids correcting a picture twice. Synthetic tests only so far; the real-file checks to run
are at the end.

## 1. Lens identity

| Where | What | Notes |
|---|---|---|
| EXIF 2.3 `LensModel` (0xA434), `LensMake` (0xA433), `LensSpecification` (0xA432, called LensInfo by ExifTool: min/max focal, f-number at each) | the lens name and range | Sony, Nikon Z, Canon R, Fujifilm and phones all write these now. Sony writes `----` (or nothing) and an all-zero spec for a lens without contacts [ExifTool EXIF tags][exif-tags] |
| `FocalLength` (0x920A), `FocalLengthIn35mmFilm` (0xA405), `FNumber` (0x829D) | per shot | manual lenses: absent or 0 |
| `SubjectDistance` (0x9206) | focus distance, m | few bodies write it; Sony's focus position lives in enciphered maker-note blocks (Tag9xxx) [ExifTool Sony][sony-tags] |
| Sony maker notes `LensType` (0xB027), `LensType2`, `LensSpec` | numeric lens ids | 0xB027 = 65535 for every E-mount/adapted lens, so not useful for E-mount; EXIF LensModel is the reliable name [ExifTool Sony][sony-tags] |
| Nikon maker notes `LensData` (enciphered), Canon `LensType`/`LensModel` in CameraSettings, Fujifilm `LensModel` | brand ids | all brands also fill EXIF LensModel on current bodies |

Decision: identity is EXIF LensModel + focal length. An adapted lens through a smart adapter
(Sigma MC-11, Metabones) reports its own name and is treated like any other; a lens with no name or
no focal length is **unknown, and unknown is never corrected**. The camera's crop factor comes from
lensfun's camera list, else FocalLengthIn35mmFilm / FocalLength.

## 2. Correction data inside the files

### Sony ARW

The raw SubIFD carries Sony's own correction for its lenses (and for third-party lenses that send
data to the body) [ExifTool EXIF tags][exif-tags]:

| Tag | Name | Values |
|---|---|---|
| 0x7031 | VignettingCorrection | 256 Off, 257 Auto, 272 Auto (ILCE-1), 511 no params |
| 0x7032 | VignettingCorrParams | int16s[17]: count, then knots |
| 0x7034 | ChromaticAberrationCorrection | 0 Off, 1 Auto, 255 no params |
| 0x7035 | ChromaticAberrationCorrParams | int16s[33]: count (2·n), n red, n blue |
| 0x7036 | DistortionCorrection | 0 Off, 1 Auto, 17 Auto fixed by lens, 255 no params |
| 0x7037 | DistortionCorrParams | int16s[17]: count, then knots |

Sony doesn't document the encoding. darktable's "embedded metadata" lens mode
(`src/iop/lens.cc`, `_init_coeffs_md_v2`; `src/common/exif.cc`, `_check_lens_correction_data`)
decodes it, validated against Sony's own JPEGs [darktable lens.cc][dt-lens], [darktable exif.cc][dt-exif]:
`nc` knots at radius `(i + 0.5) / (nc − 1)` of the half-diagonal; the source radius multiplier is
`d · 2⁻¹⁴ + 1` (distortion), red and blue multiplied by `c · 2⁻²¹ + 1` (lateral CA); the pixel is
divided by `2^(0.5 − 2^(v · 2⁻¹³ − 1))` (vignetting). siftshot uses exactly this.

The camera's "Lens Comp." menu settings are in the maker notes: 0x2011 VignettingCorrection,
0x2012 LateralChromaticAberration, 0x2013 DistortionCorrectionSetting (int32u: 0 Off, 2 Auto)
[ExifTool Sony][sony-tags]. A lensfun bug report shows a real dump (Off / Auto / Auto) and notes
that pictures with in-camera shading correction need different data [lensfun bug 78][lf-78].

### Is the embedded JPEG already corrected?

Yes, wherever Lens Comp. is Auto: the ARW's full-size preview is Sony's rendering of the shot, made
with the same settings as the camera JPEG. Our own looks research found it (`docs/research/README.md`,
"Learned Sony looks": "register pairs (the camera corrects lens distortion)"): the preview and a
neutral raw development don't overlay until distortion is undone. Many E-mount lenses force
distortion correction on (0x7036 = 17, the menu item greyed out).

So for a picture the camera rendered (the ARW preview siftshot edits today, a JPEG, a HEIF),
siftshot corrects **only the parts the maker notes say were Off**, and nothing when they don't say
(other brands: their settings aren't read yet). That is the no-double-correction rule.

### DNG

DNG 1.3+ opcode lists (OpcodeList1/2/3, tags 0xC740 / 0xC741 / 0xC74E, always big-endian) are part
of normative DNG processing [ExifTool EXIF tags][exif-tags], [DNG spec 1.7][dng]:

* **WarpRectilinear** (id 1): per plane (1 or 3: CA), `kr0…kr3, kt0, kt1`, then the optical centre
  (cx, cy, fractions). For a destination pixel at normalised radius r (1 = the corner farthest from
  the centre), the source is at `centre + offset · (kr0 + kr1 r² + kr2 r⁴ + kr3 r⁶)` plus tangential
  terms (siftshot ignores kt: Adobe's converter writes 0 for camera lenses).
* **FixVignetteRadial** (id 3): `k0…k4`, centre; gain `1 + k0 r² + … + k4 r¹⁰`.

Adobe DNG Converter writes Sony's correction as these opcodes (OpcodeList3 warp, OpcodeList2
vignette), as do phones. A DNG preview rendered by the converter has them applied. siftshot's own
raw development (`dng.rs`, used when a DNG has no usable preview) does not apply them, so for those
siftshot applies the opcodes in the lens step.

### Other brands (brief)

* **Fujifilm** RAF maker notes: `GeometricDistortionParams`, `ChromaticAberrationParams`,
  `VignettingParams` (knots + values; X-Trans I–III 11 knots, IV–V 9), decoded by darktable
  [darktable exif.cc][dt-exif].
* **Olympus/OM** `0x150a` distortion (4 coefficients), `0x150c` CA; **Panasonic** RW2 IFD0 `0x0119`
  DistortionInfo (Ru = Rd + scale (a Rd³ + b Rd⁵ + c Rd⁷)) [darktable exif.cc][dt-exif].
* **Nikon** (NEF maker notes `DistortionInfo`, `VignetInfo`) and **Canon** (CR3 `CTMD`/maker-note
  lens data and the DLO data in DPP) keep theirs in partly enciphered or undocumented blocks.

Only Sony and DNG are implemented: they are what this library holds. The others follow the same
`Radial` model (knots or polynomial → curve) when files arrive.

## 3. Open databases: lensfun

lensfun (https://lensfun.github.io) is the open lens database: ~1,000 lenses with distortion
(`ptlens`, `poly3`, `poly5`), TCA (`linear`, `poly3`) and vignetting (`pa`) per focal length (and
aperture, distance for vignetting). 56 XML files, 5.2 MB at master (checked Nov 2026, GitHub tree API).
Its models and coordinate systems are documented in `libs/lensfun/modifier.cpp`
[lensfun modifier.cpp][lf-mod]: distortion and TCA in Hugin's units (r = 1 at half the shorter side
of the calibration sensor), vignetting with r = 1 at its corner, crop factor and aspect ratio from
the calibration.

**Licences** [lensfun README][lf-readme]: library LGPL-3, applications GPL-3, **database CC BY-SA
3.0**. What that means for MIT siftshot:

* siftshot uses **none of lensfun's code**: the XML is parsed and the published models are
  re-implemented (formulas are not copyrightable; the implementation is ours). No LGPL obligations.
* The database is data under CC BY-SA. Downloading it at run time to the user's machine and reading
  it is use, not redistribution by us; ShareAlike binds *adaptations of the database* that are
  shared. siftshot doesn't modify or republish it. Corrected photos are not adaptations of the
  database.
* Bundling it in the installer would be redistribution (allowed, with attribution and the licence,
  and it stays CC BY-SA as a separate work: "mere aggregation"), but ADR 0003 already says heavy,
  fast-moving data are components fetched at their latest. So: **a component, downloaded from the
  lensfun repository's newest commit, credited (name, licence, link) in its description**. Nothing
  of lensfun is in siftshot's repo.

Checksums: GitHub publishes each file's git blob id in the commit's tree; every file is verified
against `sha1("blob <len>\0" + content)` (the components rule: everything checked against what the
source publishes). Two API calls per check (unauthenticated limit 60/h).

## 4. Adobe (Lightroom / Camera Raw)

* Adobe's lens profiles (LCP files) are proprietary, shipped inside Lightroom/ACR; their format is
  documented (XMP/`stCamera:`), but the profiles may not be redistributed. siftshot doesn't read or
  ship them.
* Lightroom's settings: `crs:LensProfileEnable` (0/1), `crs:LensProfileSetup` ("LensDefaults" lets
  Lightroom choose the profile for the lens; "Auto" / "Custom" name one), `crs:LensProfileName`,
  `crs:LensProfileFilename`, `crs:LensProfileDigest` (written by Lightroom when it picks one),
  `crs:AutoLateralCA` (Remove Chromatic Aberration) [Adobe: Correct lens distortions][adobe-lc].
* For many mirrorless raws (Sony included) Lightroom applies a **built-in lens profile** from the
  file itself, always, and since about 10.3 users report profile corrections and CA removal turned
  on at import by default [Adobe community thread][adobe-forum].

Decision: when a photo has a siftshot edit, its sidecar gets `crs:LensProfileEnable=1`,
`crs:LensProfileSetup="LensDefaults"` and `crs:AutoLateralCA=1` in Auto, or `0` / `0` when the
user turned correction off: the same merge rules as every other setting (Lightroom's own values
win unless still siftshot's or just changed in siftshot). siftshot never writes
`LensProfileName`/`Filename`/`Digest`: it can't know which Adobe profile matches.

## 5. Design (implemented)

* `src/lens/exif.rs` reads identity, Sony settings and data, DNG opcodes (kilobytes per file).
* `src/lens/model.rs`: one radial model (`Radial`: per-colour source-radius multiplier curve +
  vignetting gain curve) that Sony knots, DNG polynomials and lensfun models are all converted to;
  `Correction` lays it on a frame (optical centre through the EXIF orientation, auto-fill zoom so
  barrel correction leaves no empty corners) as a 64-entry table `(m_r, m_g, m_b, gain)` over the
  output radius.
* Precedence: (a) the file's data, (b) lensfun for what the file lacks, (c) nothing; each case says
  why (`Report::note`, shown in the viewer and by `siftshot info`).
* Applied first, in linear light, before straighten/crop and tone, in `develop::render` and the
  WebGL preview (same table, same lookup: `src/lens/mod.rs correct` ⇔ `glens.ts lensSample`).
* Dust stays in sensor coordinates: `Correction::sensor_to_output` maps a speck through the
  orientation and the distortion (inverse by fixed-point iteration).
* `Edit.lens`: `auto` (default) or `off`.

## 6. Measurements (synthetic, Apple M-series, Nov 2026)

Synthetic only (no real photos on this Mac). Full table in ADR 0016. Highlights: a barrel +
lateral CA + 35 % vignetting test lens corrected from 12.4 to 0.18 mean 8-bit error; dot positions
2.82 px → 0.009 px; a dust speck mapped through orientation and distortion within 0.09 px; the
export path and the shader agree within one level; 33 MP export correction 0.5–0.7 s (rayon, a
loaded M3 Pro); the WebGL shader costs nothing measurable (0.60 vs 0.61 ms/frame at 2400 × 1600,
headless Chrome on ANGLE Metal). All 56 lensfun files downloaded from master matched their git blob
ids (`git hash-object`), and the parser reads 1,580 lenses and 1,059 cameras from them; the A7 IV,
FE 85mm F1.4 GM, FE 24-70mm F2.8 GM and E 18-135mm are matched by name.

## 7. Real-file checks to run (owner's shoots)

1. `siftshot info DSC*.ARW` on a set covering: a native lens with Lens Comp. all Auto (expect
   "Already corrected in camera"), the same lens with Shading/CA/Distortion set to Off where the
   body allows (expect "Corrected from the file's own lens data"), a lens with distortion forced
   (0x7036 = 17), a manual lens (expect "Lens not identified"), an adapted lens via a smart adapter.
2. Off vs Auto pair: develop the Off shot in siftshot, compare with the Auto shot's preview
   (registration of straight lines near the corners, corner brightness): the residual should be
   small. If systematically off, the preview may cover a slightly different area than the raw
   (Sony's 0x7038 SonyRawImageSize): scale the knots.
3. `exiftool -a -G1 -SubIFD:all -Sony:VignettingCorrection -Sony:DistortionCorrectionSetting` on the
   same files, to confirm the tags read match.
4. A DNG from Adobe DNG Converter with "embedded preview: none": the warp opcodes are applied
   (straight lines near the edges), the same DNG with a full preview: untouched.
5. Lightroom: write sidecars for an edited ARW with Auto and with Off, Read Metadata from Files,
   check Lens Corrections → Profile shows Enable/Remove CA as written.
6. When the ARW raw develop lands (ROADMAP): every ARW becomes a "raw develop" picture, so the
   Sony data applies in full; re-run check 2 against Sony's JPEG.

[exif-tags]: https://exiftool.org/TagNames/EXIF.html
[sony-tags]: https://exiftool.org/TagNames/Sony.html
[dt-lens]: https://github.com/darktable-org/darktable/blob/master/src/iop/lens.cc
[dt-exif]: https://github.com/darktable-org/darktable/blob/master/src/common/exif.cc
[lf-78]: https://sourceforge.net/p/lensfun/bugs/78
[dng]: https://helpx.adobe.com/camera-raw/digital-negative.html
[lf-mod]: https://github.com/lensfun/lensfun/blob/master/libs/lensfun/modifier.cpp
[lf-readme]: https://github.com/lensfun/lensfun/blob/master/README.md
[adobe-lc]: https://helpx.adobe.com/camera-raw/desktop/using/correct-lens-distortions-camera-raw.html
[adobe-forum]: https://community.adobe.com/t5/lightroom-classic-discussions/how-to-turn-off-lens-corrections-on-import/td-p/12320010
