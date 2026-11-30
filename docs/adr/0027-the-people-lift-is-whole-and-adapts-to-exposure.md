# 0027. The people lift is whole, follows the photo's edges and adapts to how bright each person is

- Status: accepted (stream MATTEEDGE, 2026-11-30; owner's reports: a hard curved line across a white skirt
  (DSC01123), a vertical cut on a bare shoulder and a lifted band across a forearm (DSC01104), dark smears on
  a forearm and sleeve (DSC01053), "misses the man's arm", "missed her left arm" (DSC01033), and "a woman with
  too much exposure get even more exposure … she looks too white in only half of her body" (DSC01112))
- Date: 2026-11-30
- Amends: ADR 0024 (the lift that follows the people), ADR 0026 (`develop::people`)

## Context

ADR 0026 split Vision's person segmentation by the bodies Vision finds: each body claims shapes round its
skeleton (a torso quad, capsules for arms and thighs, its head), legs carried down, then along itself half a
shoulder width; what no body claims is a person of its own with no head (crowd unless it scores). The edit's
matte (`people::selected`) kept only the lifted people's labels, blurred 0.4% of the matte and put through
`smoothstep(0.2, 0.8)`: a step of the whole falloff (−2.3 EV) over a few pixels, wherever two claims met.

Root cause of DSC01123: one blob of segmentation for her and the man; her torso claim ends at a straight hip
line; the rest of her skirt and legs became a headless piece, called crowd. The cut ran along the claim's
line, not along anything in the photo. The same mechanism made DSC01104's shoulder cut and the forearm band
(two claims meeting on skin), and DSC01115's hand on a back (the hand claimed by no lifted body). The holes
(DSC01053's forearm and sleeve, DSC01082, DSC01115's shirt) were holes in Vision's segmentation that the lift
kept. And the lift was the full falloff for anyone lifted, so a flash-lit person near clipping inside the
matte kept the whole exposure while their part outside it fell 2.3 EV (DSC01112).

## Decision

### Who each pixel is: edge-aware, generous to the lifted (`people::selected`)

- Claims are guesses near where they meet: within `CONTESTED` (3% of the long edge) of another label a pixel
  is decided by an **edge-aware distance** (`geodesic`: each step costs its length plus `EDGE_COST` × the colour
  change above `EDGE_NOISE`, on the camera's picture lifted where dark, softened by a pixel) from the
  people's cores, the lifted `GENEROUS`ly (1.5×).
- **Crowd starts only at an edge of the photo**: a crowd core the lifted reach by a path whose every colour
  step is under `EDGE_FREE` (`bottleneck`) is theirs, as is anything on such a path (the same skirt, skin or
  garment continuing, folds and shading included), and a crowd seed must sit on a flat surface (not the ramp
  every outline has). Where the photo shows the bodies' separation the change follows it; the result is then
  softened by `matte::SOFT` (0.8% of the long edge), like the matte.
- **Limbs**: each lifted body's arms (to the hand) and thighs from joints at `LIMB_GROW` (0.15) join where the
  photo is brighter than the surroundings and continues from the person without an edge (a pose's guess at a
  hand landing on a lit wall is refused: DSC00962).
- **No holes**: gaps under `CLOSE` (1%) closed; enclosed holes filled up to `HOLE_SMALL` (0.4% of the frame),
  or up to `HOLE_MAX` (3%) when the photo inside is as bright as round it or the segmentation calls it person;
  a bigger, darker hole outside the segmentation is the room between an arm and the body and stays out.

### The lift adapts to exposure (`matte::tame`, `Mask::darkening`)

- Each lifted body's brightness is the 95th percentile of its **brightest channel**, linear, in the camera's
  picture (headless pieces join the nearest headed body; bodies with no edge between them are measured as one,
  so no one is lifted in parts), kept in the matte's third channel as `log2` (`matte::bright_code`), blended
  across people by the edge-aware distance (`BRIGHT_BLEND`) and carried round them (`BRIGHT_AROUND`, over the
  ellipses' inside, so a tamed subject isn't darker than the lifted room beside her).
- `Mask::darkening` = the falloff (`ev × ease × weight`, `weight = e·(1 − P)`) + `(1 − weight)` × `tame`, where
  `tame = clamp(log2(p95) + exposure − log2(knee), 0, ev)`: what of a person's 95th percentile is past the
  roll-off's knee is taken back, at most the whole falloff. A dark subject keeps the whole lift; a flash-lit
  one is brought to the knee, evenly over their body (one number per body, independent of the eased falloff
  round them). Pop and Sheen act inside `1 − weight`, as before.

### Mirrored, versioned, checked

- `gldevelop.ts` samples the matte as RGB (person, surroundings' darkness, brightness) and computes
  `maskW`, `tame` and `darkening` as Rust does; the UI test's matte has a bright third, so the GPU/Rust parity
  covers the new term. `RENDER_VERSION` 5; matte cache v4 (keeps the camera's picture beside it as the guide),
  people cache v2 (limbs).
- `examples/liftscan.rs` renders each pick with its edit in `people` mode and with the mask's EV at ~0 (Pop,
  Sheen, Mist, Halation, roll-off and Blacks off in both), and flags hard lift edges across one surface of the
  photo, holes and split skin (docs/research/matteedge.md). On the owner's 69 picks: 11 flagged before, 0
  after.

## Consequences

- No saved edit keeps its old render: a `people` mask's renders change (Publish's replace keys off
  `RENDER_VERSION`). An edit with no roles is now processed the same way with everyone lifted.
- The edit's matte costs a few edge-aware distance passes at 512 px per photo and set of roles (cached in
  memory, as before).
- DSC01033's motion-blurred arm is not lifted: Vision finds neither segmentation nor a pose for it, and it lies
  over the bright light behind her, where growing by the photo alone would lift the light too. An agent can
  still cover it with a subject ellipse; a pose on the edit's render or depth is the next step.
