# Lightroom / Camera Raw spot removal in XMP: crs:RetouchAreas and crs:RetouchInfo

Researched 2026-11-22. Facts marked [verified] were checked against real sidecars or by arithmetic; [claimed] means one source says so; [uncertain] means open.

## Sources

- exiftool XMP crs table: https://exiftool.org/TagNames/XMP.html#crs (RetouchAreas = "struct+ -> RetouchArea Struct"; RetouchInfo = "string/+")
- Real sidecars:
  - ACR 9.1.1 (Nikon D800, PV 6.7), with RetouchAreas and RetouchInfo: https://github.com/trimmer-io/go-xmp/blob/master/samples/retouch.xmp
  - ACR 10.0 (D850), heal with HealVersion, with RetouchInfo: https://github.com/PorkyMo/analysis/blob/master/UpdateXMPFiles/_DSC0098.xmp
  - ACR 17.2 (Canon 7D), clone Mask/Paint, heal_patchmatch with pm_* pixel boxes:
    https://github.com/havassy/fotoblog/tree/main/assets/images (konitsa_hid.xmp, kravica_vizeses.xmp, lovcen_njegos.xmp, visegrad_hidadrinan.xmp, portitsa_szurdok.xmp, svetijovan_kaneo.xmp)
  - exiftool dump of RetouchInfo with a trailing `opacity = ...`: https://github.com/bep/imagemeta/blob/main/gen/testdata_exiftool/images/bep/sunrise.tif.json
- Measurement study on 11,965 Lightroom Classic 13 heals (film-scan DNGs) that proves the coordinate transform and radius normalisation against Lightroom's own pm_target pixel boxes:
  - Part 3: https://github.com/go-go-golems/go-go-parc/blob/main/Projects/2026/11/07/ (file "PROJECT REPORT - Film Dust Dataset - Part 3 - Proving the Coordinate Transform - A Technical Deep Dive.md")
  - Part 0 (Dabs token grammar, SpotType census, fill_method=firefly), in the same directory
- darktable lightroom.c (master, spot import rewritten Oct 2026 in commit c720a957): https://github.com/darktable-org/darktable/blob/master/src/develop/lightroom.c and https://github.com/darktable-org/darktable/commit/c720a957455534f7fe95be2daf28bb01817e6466 ; older importer: https://github.com/darktable-org/darktable/blob/release-4.8.0/src/develop/lightroom.c
- John R. Ellis on LR coordinate systems (Adobe forum): https://community.adobe.com/t5/lightroom-classic-ideas/p-correct-copying-of-crops-and-local-adjustments/idi-p/12428734
- Third-party readers and writers, used as corroboration only: lightcraft crs_masks.rs (https://github.com/storytold/lightcraft/blob/main/crates/engine/src/crs_masks.rs), autoshade retouch.rs (https://github.com/skymanbp/autoshade/blob/main/src/retouch.rs), go-xmp crs types.go. Maple's docs/xmp-canonical-format.md (zubair-io/Maple) writes a NON-Adobe variant (Method="circle", Mask/CircularGradient, crs:Radius, crs:SourceY) and claims upright-frame coordinates with width-relative radius. That contradicts the evidence below, so do not copy it.

## 1. Serialisation [verified]

`crs:RetouchAreas` is an `rdf:Seq`. In every Adobe sample from ACR 9.1 to 17.2, each `rdf:li` holds one `rdf:Description`. `rdf:parseType="Resource"` was never seen, but it is legal RDF, so readers should accept it. The area's simple fields are attributes. `crs:Masks` is a nested element holding an `rdf:Seq`. An Ellipse mask is an attribute-only `<rdf:li .../>`. A Paint mask is `<rdf:li><rdf:Description ...><crs:Dabs><rdf:Seq><rdf:li>d x y</rdf:li>...`. Readers should accept both attribute and element forms, which is what darktable does: `_rdf_prop` tries `xmlGetProp` and then a child element, and `_rdf_resource` handles an li with or without an rdf:Description.

ACR 9.1.1 (no HealVersion, numbers to 6 decimals, Seed="+2"):
```xml
<crs:RetouchAreas>
 <rdf:Seq>
  <rdf:li>
   <rdf:Description
    crs:SpotType="heal"
    crs:SourceState="sourceSetExplicitly"
    crs:Method="gaussian"
    crs:SourceX="0.260958"
    crs:OffsetY="0.189526"
    crs:Opacity="1.000000"
    crs:Feather="0.000000"
    crs:Seed="+2">
   <crs:Masks>
    <rdf:Seq>
     <rdf:li
      crs:What="Mask/Ellipse"
      crs:MaskValue="1.000000"
      crs:X="0.290216"
      crs:Y="0.190122"
      crs:SizeX="0.005845"
      crs:SizeY="0.005845"
      crs:Alpha="0.000000"
      crs:CenterValue="1.000000"
      crs:PerimeterValue="0.000000"/>
    </rdf:Seq>
   </crs:Masks>
   </rdf:Description>
  </rdf:li>
 </rdf:Seq>
</crs:RetouchAreas>
<crs:RetouchInfo>
 <rdf:Seq>
  <rdf:li>centerX = 0.290216, centerY = 0.190122, radius = 0.005845, sourceState = sourceSetExplicitly, sourceX = 0.260958, sourceY = 0.189526, spotType = heal</rdf:li>
 </rdf:Seq>
</crs:RetouchInfo>
```
ACR 10.0 adds `crs:HealVersion="+2"` after Method. ACR 17.2 writes plain numbers (`Opacity="1"`, `Seed="2"`, `HealVersion="2"`), adds MaskActive, MaskBlendMode, MaskInverted and MaskSyncID to the mask, and writes NO RetouchInfo in the sidecar. The dust-study catalog had `RetouchInfo = { }` on every row.

ACR 17.2 clone brush stroke (konitsa_hid.xmp):
```xml
<rdf:Description crs:SpotType="clone" crs:SourceState="sourceAutoComputed" crs:Method="gaussian"
   crs:HealVersion="2" crs:SourceX="0.823435" crs:OffsetY="0.341533" crs:Opacity="1" crs:Feather="0.5" crs:Seed="2">
 <crs:Masks><rdf:Seq><rdf:li><rdf:Description crs:What="Mask/Paint" crs:MaskActive="true" crs:MaskBlendMode="0"
    crs:MaskInverted="false" crs:MaskSyncID="992681..." crs:MaskValue="1" crs:Radius="0.004253" crs:Flow="1" crs:CenterWeight="0.5">
  <crs:Dabs><rdf:Seq><rdf:li>d 0.804531 0.336614</rdf:li><rdf:li>d 0.804756 0.336961</rdf:li>...
```
The Dabs stream is stateful. It holds `d x y` (a dab), `r R` (the radius from now on), `f F` (flow) and `h H` (hardness, probably), according to the dust study's Part 0 census of 201k dab tokens.

Field list (exiftool RetouchArea struct): Feather, Masks (CorrectionMask struct), Method, OffsetY, Opacity, Seed, SourceState, SourceX, SpotType. The undocumented HealVersion also occurs, plus pm_* and fill_method for the Remove tool. There is no SourceY and no OffsetX in real Adobe output. **OffsetY is the absolute source Y**, despite its name. Evidence: the paired RetouchInfo `sourceY` equals OffsetY in every sample. darktable, lightcraft and autoshade all read it as absolute.

### RetouchInfo string [verified]
One `rdf:li` string per circular spot, with keys in this fixed order: `centerX = f, centerY = f, radius = f, sourceState = word, sourceX = f, sourceY = f, spotType = heal|clone`. Some versions append `, opacity = f` (sunrise.tif dump). RetouchInfo lists circles only. Brush and Remove spots appear only in RetouchAreas. Its values equal X, Y, SizeX, SourceX and OffsetY exactly.

## 2. Coordinates [verified for orientation and crop; strongly indicated for lens and Upright]
- Values are normalised [0,1] fractions of the image as stored: sensor or underlying orientation, unrotated, origin at the top-left pixel corner, with x over width and y over height. **EXIF/XMP orientation is ignored.** The dust study tested 10,694 heals against Lightroom's pm_target pixel box. With the identity mapping the median error was 0.25 px and 99.86% fell within 2 px. Undoing the orientation put them more than 1,400 px off (98.8% of those photos were rotated). John Ellis describes the same behaviour for all crops and local adjustments: "(0, 0) represents the upper-left corner of the underlying image before any orientation".
- The reference rectangle for camera raws is the default-cropped active area. The 7D samples have pm_whole_image = left 10, top 5, right 5194, bottom 3461, which is 5184x3456 = tiff:ImageWidth/Length. For example, X=0.46699*5184+10 = 2430.9, against a pm_target centre of 2431. darktable: "Lightroom normalizes to the raw as cropped by rawspeed".
- The user crop is ignored: CropLeft=0.013 on that file, yet X maps to the uncropped grid.
- Lens profile and Upright: lovcen_njegos.xmp has LensProfileEnable=1 (EF 16-35 mm), PerspectiveUpright=1 and a crop. Its X/Y still map linearly into the raw-grid pm_target box (0.426007*5184+10 = 2218.4 vs box centre 2218.5, and Y 200.1 vs 200). Spots therefore live in pre-lens-correction, pre-Upright raw space. This rests on one file. It would not matter much for a small spot near the centre, but this spot sits near the top edge, where 16 mm distortion is large.

## 3. Radius / SizeX [verified]
`r_px = SizeX * max(W, H)` of that reference rectangle, applied isotropically, which is why SizeX == SizeY for a circle. The proof: pm box half-size / r has median 1.032 with IQR 1.022-1.046 over 3,705 circles under long-side normalisation, while every other candidate is multimodal by aspect ratio (dust study Part 3). The test includes portrait-stored 3432x9778 strips, so it separates long side from width. Spot-check on kravica: 0.00466*5184 = 24.2 px, which reproduces the box 2406..2456 / 1816..1865 exactly. With the short side it would be 16 px. Brush `Radius` is presumably the same unit (darktable assumes so). Note that for camera raws the sensor width is the long side, so "width" readers such as lightcraft and autoshade agree in practice.

## 4. Field ranges and values
- Opacity: 0..1 [verified: 0.1753 and 0.3316 seen]. Feather: 0..1 at area level [verified: 0, 0.103, 0.302, 0.5, 0.512]. The UI shows 0-100. Note that local-adjustment masks use a different 0-100 Feather. darktable models it as "the share of the radius the edge fades over", feathering inside the radius [claimed, fitted at 0.5].
- SpotType: `heal`, `clone`, and `heal_patchmatch` (the LR 13+ Remove tool; content-aware). Generative Remove is `heal_patchmatch` plus `fill_method="firefly"` and `pm_clio_model_version`. heal_patchmatch has no SourceX/OffsetY. Its fill lives in the pm_patch blob (catalog .lrcat-data RocksDB, or an .acr sidecar per darktable), not in the XMP.
- Method: `gaussian` for heal and clone [verified]; `poisson` seen on heal_patchmatch in the catalog [claimed, dust Part 0]. The 17.2 heal_patchmatch sidecar has no Method.
- SourceState: `sourceAutoComputed`, `sourceSetExplicitly` [verified].
- HealVersion: `2` (ACR 10+; absent in 9.1.1). Meaning undocumented [uncertain]. Probably the heal algorithm revision.
- Seed: a small integer (2 or 4 seen). Undocumented [uncertain]; presumably the RNG seed for the automatic source search.
- Mask fields on spots: What, MaskValue, X, Y, SizeX, SizeY, Alpha (rotation, 0), CenterValue 1, PerimeterValue 0, plus MaskActive, MaskBlendMode, MaskInverted and MaskSyncID (17.x), and MaskID (catalog). MaskVersion was not seen on spots.

## 5. darktable import (master, lightroom.c)
```c
// Lightroom normalizes to the raw as cropped by rawspeed and masks to the
// whole sensor. Both are in sensor orientation
static void _lr_to_mask(const dt_image_t *img, const float x, const float y, float out[2])
{
  out[0] = (x * (img->width - img->crop_x - img->crop_right) + img->crop_x) / img->width;
  out[1] = (y * (img->height - img->crop_y - img->crop_bottom) + img->crop_y) / img->height;
}
...
  // a Lightroom spot radius is relative to the long side, a circle radius or
  // brush border to the short side of the whole sensor
  const float rscale = MAX(cw, ch) / MIN(img->width, img->height);
...
    const float soft = s->feather / 2.0f;
    circle->radius = radius * (1.0f - soft);
    circle->border = radius * soft;
```
- Area: `SourceX` / `OffsetY` give the source of the first mask centre or first dab. Every mask is offset by the same delta.
- Skipped: masks with MaskActive=false, MaskInverted=true or MaskValue<=0 (erase strokes), and SpotType other than heal/clone.
- Feather and Opacity are clamped to 0..1.
- RetouchAreas overrides RetouchInfo.
- The RetouchInfo parser is order-strict: centerX, centerY, radius, sourceState, sourceX, sourceY, then optional spotType.
- The _read_dabs parser skips the leading letter but does NOT handle `r`/`f`/`h` tokens. It would read `r 0.011` as a dab x with no y, then drop it, because it requires two numbers. Radius changes mid-stroke are therefore ignored.
- The older darktable (4.8) spots importer swapped x/y for orientation > 4 and copied the radius unscaled. That contradicts the evidence above. The new code drops that swap.

## Remaining uncertainty
- Lens/Upright space: supported by one sidecar, not by Adobe documentation.
- For non-raw files (JPEG/TIFF) the reference is presumably the stored pixel grid, but this is not verified. The dust study measured DNGs with no DefaultCrop.
- The default-crop reference for camera raws rests on the 7D pm_whole_image offsets and darktable's statement. For DNGs it should be the DefaultCrop area (untested; the scans had none).
- The exact semantics of HealVersion, Seed and Method, and darktable's feather mapping (fitted, not documented).
- Whether Paint `Radius` is long-side normalised: assumed by analogy, not measured separately.

## Reading Lightroom's spots back as hand spots (stream DUST2, J5-11, 2026-11-29)

When a photo has no Shotseer edit, `xmp::lightroom_edit` (through `develop::initial_edit`) now reads Lightroom's
spot removal back as **hand spots** (`dust::Spot { auto: false, depth: 0 }` healing their whole disc), so the develop
panel, exports, thumbnails and Publish show it. Shotseer still never writes over Lightroom's `crs:` (a sidecar's
`crs:RetouchAreas` without shotseer's marker stays Lightroom's: `retouch` keeps it and says so).

What maps cleanly:
- **Heal and clone circles** (`SpotType` heal/clone with one live `Mask/Ellipse`): centre `X`, `Y` are the same
  sensor fractions as a shotseer spot (§2); `SizeX` over the long edge (§3) is the disc's radius, which is where a
  hand spot's feather ends (`remove::HAND_REACH` = 2/3: healed fully to 2/3 of the radius, feathered to it); the
  absolute source (`SourceX`, `OffsetY`) becomes the heal offset over the long edge, kept where Lightroom put it
  (`Heal::fixed`). A **heal** is colour matched to its surround when read (`dust::hand::heal` with that source,
  cached per photo and sidecar), as Lightroom heals; a **clone** copies (gain 0). Element-form and
  `rdf:parseType="Resource"` items read too.
- **`crs:RetouchInfo`** strings (ACR before 17 wrote the circles twice) when there's no `RetouchAreas`.
- A hand spot shotseer writes reads back as the same spot (`lr_spots` writes a hand spot's disc as its own size).

What doesn't, and is listed under "not carried" (the develop panel's Lightroom badge, an export's note):
- **Brush strokes** (`Mask/Paint` with `Dabs`): a hand spot is a disc; a stroke would be a chain of discs, but the
  Dabs stream's radius/flow/hardness tokens (§1) aren't pinned down, so a stroke is said, not guessed.
- **The Remove tool** (`heal_patchmatch`, generative or not): its fill lives in the catalog or an `.acr` file, not
  the XMP.
- Not listed, approximate: **Opacity** below 1 and **Feather** other than shotseer's fixed one are carried as
  full-strength, shotseer-feathered heals (the disc and source are right; edge softness and strength differ).
- Without the photo's size (no frame) the source offset can't be placed: the spots are said, not read.

Tests: `xmp::tests::lightroom_heal_circles_read_back_as_hand_spots`, `lightroom_retouch_info_and_resource_items_read_back`,
`hand_spots_round_trip_through_lightrooms_retouch_areas`, `develop::tests::lightroom_heal_spots_render_matched_in_colour`.
