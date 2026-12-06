# 0032. Face retouch: wrinkles softened in the mid band on facial skin only, the mask from a pluggable source

- Status: accepted (2026-12-06; the owner's request: "for the beach looks, create a separate tool that can be
  done with our look but also separately chosen: a small beauty filter for faces specifically, able to use the
  segment from Meta [SAM 3] to make very targeted wrinkle decreasing")
- Date: 2026-12-06
- Amends: ADR 0019 (process versions), ADR 0024 (masks kept in the upright photo), ADR 0028 (looks' tools)

## Context

Front-lit beach portraits (the A7 V's DSC017xx, golden hour) show every line round the eyes and on the forehead.
Lightroom's answers are a brush or a "Face Skin" person mask with negative Texture/Clarity ("Soften Skin"), which
are easy to overdo: negative Clarity reads as plastic, and Adobe made Texture precisely so that medium-sized
detail can be reduced without touching the fine detail ([Adobe, "Introducing the Texture control"][texture]).
Retouchers do it by frequency separation: the picture split into a texture layer (pores, fine hairs, the edges of
features) that is kept, and lower layers worked on; a wrinkle is not erased but its *shadow* is dodged, the crease
lightened, so the skin stays skin ([ExpertPhotography, frequency separation][fs]; [PHLEARN][phlearn];
[Fstoppers][fstoppers]). The owner wants it per face, never on eyes, lips, hair or sunglasses, separate from the
looks but carried by them, and with a later route through Meta's SAM 3 segmentation (another agent is evaluating
its licence and Apple-silicon speed; it is not downloaded or integrated here).

## Decision

### The tool: Edit's "Face retouch" section, process 6

Two sliders, 0…100: **Wrinkles** (`Edit::retouch`) on all facial skin and **Under-eyes** (`retouch_eyes`), added
to it under each eye. A new process version (6) carries the constants (`Process::retouch_*`); 0 renders as
before. It is its own copy tool (`Tool::Retouch`, "Face retouch", in `COPY_TOOLS`) and a tool a look may carry
(`LOOK_TOOLS`), so a beach look can bring it, or it can be chosen alone. Agents set it with `--params
'{"retouch": 40, "retouch_eyes": 60}'` (`suggest::Look`: unset keeps the photo's own). It is saved with the edit
and so travels in `shotseer:Edit` in the sidecar.

### The maths (`develop::retouch`, mirrored by the GPU passes `rdown` and `retouch`)

On the developed picture, before Mist and Halation, on display-space luminance:

1. `m` = the facial-skin map placed in the output × a per-pixel skin test (hue 22° ± 40°, some saturation,
   not near black), so hair over the forehead, sunglasses or a beard drop out at the render's own resolution.
2. Two **normalised** blurs over the skin alone, `B = blur(l·m) / blur(m)`, at radii that are shares of the main
   face's width (0.3% and 2.5%): the eyes, hair and background never pull the skin's blurs, so there is no halo
   at the eyes or the face's edge (what an edge-aware filter would buy, at grid cost).
3. Above the fine radius (`l − B_fine`) is texture: kept whole (pores stay). Below the coarse (`B_coarse`) is
   the face's shape and light: kept whole. The band between, `d = B_fine − B_coarse`, is the wrinkles.
4. `l' = l − amount · k · d / (1 + (d / 0.1)²)`, `k` = 1 where `d < 0` (creases, lifted: the dodge) and 0.55
   where `d > 0` (ridges, flattened less); the coring leaves strong differences (a cheekbone, a nostril's
   shadow) alone. The new luminance scales every channel by one factor (hue and saturation kept).

Grids as Mist's (cell means, Gaussian on the grid, bilinear), each about 4 cells of sigma; the CPU builds them
only round the skin, so a 33 MP export costs little more than its faces.

### The mask: `develop::skin`, a `SkinSource`

A `SkinMap` covers the **upright photo** (as the keep-outs and the person matte do), sampled through the edit's
crop, straighten and turns (`matte::OutputMap`), so crops and rotations keep it on the faces. Red: the skin
(the face's outline, the forehead to an estimated hairline 0.85 eye distances above the brows where the engine
gives only the jaw, less eyes and lids, brows, lips and nostrils with margins, eroded then feathered so it is
zero at those edges; sunglasses: what isn't skin round the eyes and reaches past their margins, opened so
lashes drop out and grown by a frame's width, so a skin-coloured frame is left alone, `EYEWEAR`); green: the
under-eye zones; plus the main face's width, which sets the radii. Faces much
smaller than the main one fade out (the radii follow the main face). Made once per photo from the camera's
picture at 2048 px and cached by content in `<cache>/shotseer/skin/v1`.

The source is a trait, `SkinSource`. Now: `Landmarks` (Apple Vision's face landmarks on a Mac,
`faces::Regions` from `VNFaceLandmarks2D`'s regions; the ONNX face mesh's outlines elsewhere). **The SAM 3
seam:** a segmentation source implements the same trait, returning its "facial skin" segment as `skin` (the
landmarks' under-eye zones as `eyes`) and its id for the cache key; nothing in the retouch, the GPU or the UI
changes. Until it is chosen (licence, speed), landmarks are the only source.

## Consequences

- No face engine, or no face: the retouch does nothing (said in the tooltip, never an error, ADR 0001).
- Checked on the owner's picks of 2026-12-06 (`examples/retouchcheck.rs`, read-only): faces found on 60 of 71;
  at 100 the synthetic wrinkle band drops 63% with the pores kept (99.8%); on the real faces lines and
  blemishes soften while lashes, brows, lips, sweat highlights and the sunglasses stay. Vision found one face
  on a sand texture (DSC01707): harmless unless the retouch is set on that photo, and what SAM 3 should fix.
- Process 6 is a merge point with any other tool that bumps `PROCESS` at the same time: the rows are added,
  never edited; the later one becomes 7 and copies 6's constants.
- The Edit view fetches the map (`skin_mask`) the first time the retouch is used on a photo; the first fetch
  waits on Vision (about a second).

[texture]: https://blog.adobe.com/en/publish/2019/05/14/from-the-acr-team-introducing-the-texture-control
[fs]: https://expertphotography.com/frequency-separation-photoshop
[phlearn]: https://phlearn.com/tutorial/the-amazing-power-of-frequency-separation-retouching-in-photoshop/
[fstoppers]: https://fstoppers.com/post-production/ultimate-guide-frequency-separation-technique-8699?page=1
