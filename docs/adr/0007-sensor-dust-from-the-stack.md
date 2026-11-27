# 0007. Sensor dust is found by stacking a body's photos, in sensor coordinates, over smooth areas only

- Status: accepted
- Date: 2026-11-22

## Context

Dust on the sensor's filter stack shades the same sensor pixels in every photo a body takes until it
moves or the sensor is cleaned. It shows on bright smooth areas (sky, water, walls), most at narrow
apertures: the speck's shadow is the dust blurred by the light cone, so at f/2 it spreads into a faint
wide blob and at f/16 it is small and dark. Lightroom's "Visualize Spots" leaves finding it to the user,
one photo at a time. [focalcut](https://github.com/isaacrowntree/focalcut) (a video tool by the same author) finds lens dust by stacking frames with people
masked out and divides it out.

## Decision

1. **Per body, per day.** Photos are grouped by camera body (EXIF make, model and BodySerialNumber when
   the camera writes one; the Sony A7 V doesn't, so two bodies of one model would share a map) and
   analysed one day folder at a time (`dust::day`), cached in `.siftshot/dust-v<N>/<day>.json` keyed by
   the day's file names, sizes and times (ADR 0001: a new detector version rebuilds).
2. **Sensor coordinates.** Photos are decoded without their EXIF orientation (`preview::decode_unoriented`),
   so portrait and landscape shots vote on the same pixels; results are reported in sensor fractions and,
   per photo, in that photo's upright frame (`dust::to_upright`).
3. **Half the full embedded JPEG** (DCT 1/2 scaling: ~3500 px for a 33 MP Sony), where a narrow-aperture
   speck is still several pixels across and a day decodes in seconds.
4. **Only smooth areas vote**: few strong fine-scale gradients in a 33 px window, not clipped, not near
   black. Texture is excluded, not just people. The background is a blur over smooth pixels only.
5. **Stack, then verify.** Mean log residual per pixel over the photos where it was smooth (narrow and
   wide apertures in separate stacks) gives candidates; each candidate is then fitted in every photo
   (quadratic background, radial profile, SNR). Dust = confirmed in ≥ 3 photos and ≥ half of those that
   could show it, across ≥ 3 scenes (or 2 scenes and ≥ 5 photos): a burst of one subject is one vote.
6. Work in linear light (sRGB-decoded) and log: a speck is a multiplication, the same dip whatever the
   brightness. Removal divides by the fitted transmission, as focalcut does (`dust::remove`, the same
   maths in the WebGL preview), and heals only what is too opaque to divide on a smooth surround.
7. Spots live in the edit in sensor coordinates (`develop::Edit.spots`), like Lightroom's
   `crs:RetouchAreas`, so the same spot is right on every photo of the body whatever its orientation.

## Consequences

- A day with few smooth narrow-aperture photos finds little alone; it is seeded with the body's specks
  from the library's other days (`dust::body`), confirmed there on less evidence.
- Sony's in-camera lens correction moves pixels in the embedded JPEG, so a speck's position can shift a
  little between lenses; the per-photo fit recentres within half a radius.
- Fallback: a photo that can't be decoded is skipped; a folder outside a library is analysed without a
  cache unless `--state` names one.
