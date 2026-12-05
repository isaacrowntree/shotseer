# 0024. Face keep-outs live in the upright photo, are found by the agent loop and checked automatically; the subject lift can follow the people

- Status: accepted (stream AUTOFACE, 2026-11-30; owner's direction: faces and skin stay exactly as shot)
- Date: 2026-11-30
- Amends: ADR 0019's addendum (stream AIEDIT: the subject mask, Pop, Sheen) and stream MIST

## Context

The club look (`suggest::club`) applies Pop, Sheen and Mist. Pop and Sheen leave faces alone inside
`Mask::faces`, ellipses round each face. On the owner's first real club night (Sony ILCE-7M5, 2026-11-29/30) the
agent had to fix these by hand on 69 picks:

1. **Missed faces.** The keep-outs came from the cull's faces: Apple Vision with landmarks, on the camera's dark
   picture, upright only. It missed faces blurred by a slow shutter, side-on, in purple light, small, or tilted
   30–90° (DSC00962, 01024, 01027, 01033, 01038, 01088, 01123, a man in a cap on 00999, a kissing woman on 01205),
   and put one on an empty wall (a hand's fingertips, DSC00960).
2. **Stale keep-outs.** `Mask::faces` was kept in the cropped output's coordinates, so any later turn or crop by the
   owner left them on empty background or shoulders (13 turned picks).
3. **Checking by eye**: every frame rendered with Pop/Sheen/Mist on and off, and a difference map read over faces.

Then the owner added: the lift (the mask's −2.3 EV falloff outside its ellipse) should follow the people's
outline (DSC00975: the woman's back, hair and hips ran into the falloff), generously where hair blends into a
dark room, tightly and with an eased falloff where the background is lit (no aura, no cut-out look).

## Decision

### Keep-outs in the upright photo (`develop::keepout`)

- `Mask::keepouts` holds the keep-outs in the **upright photo** (before the edit's quarter turns, straighten and
  crop): centre as fractions of its width and height, radii as shares of its long edge, and a new `angle` (degrees
  clockwise; `Ellipse::angle`, default 0, honoured by every ellipse on the CPU and the GPU).
- Every render maps them into its own output: `render_decoded` (`keepout::resolve`, so exports, thumbnails, Publish,
  `shotseer render` and the check all agree) and `gldevelop.ts` (`keepoutsInOutput`, the same maths). A quarter turn
  moves the centre and swaps the radii; straighten and crop go through `Geometry`, the radii scale by
  `k / share` (`Geometry::scale`) and the angle adds the straighten. Both maps are exact inverses (tested).
- `Mask::faces` stays, as keep-outs in the cropped output: edits made before this render exactly as they did. Reading
  an edit (`initial_edit`/`edit_for`, so the app, `look` and every render) moves them into `keepouts` through the
  edit's own geometry; saving moves them through the geometry they were placed in (the saved edit's when carried
  over, else the new one's). The owner's 69 picks therefore keep the same placement, pixel for pixel within one
  level (`a_migrated_keepout_lands_where_it_was`), and from then on follow turns and crops. `shotseer
  migrate-keepouts DAY|PHOTOS [--dry-run]` writes the move to `edits.json` on request (the owner runs it; ADR 0001's
  "no migrations" yields to "never discard library data": the old field is still read). No process bump: the render
  of an existing edit doesn't change.
- An agent may still send `mask.faces` in the cropped frame (convenient); `suggest` stores them as `keepouts`. The
  JSON of `look`, `suggest-edit` and `render` shows `keepouts` in the cropped frame too.

### Faces found for keep-outs (`faces::heads`, `develop::autoface`)

- Heads are looked for on the edit's **developed render** (exposure, white balance, mask and tone; not Pop, Sheen or
  Mist), lifted when still dark (98th percentile to 0.8, at most 8×), at 1536 px, upright **and turned 90°, 180°,
  270°**, every result mapped back.
- macOS: Apple Vision's face rectangles (latest revision), upper bodies, body poses (nose, eyes, ears, neck) and the
  person segmentation; the cull's faces join as more face rectangles. Elsewhere the face engine's detector on the
  four turns, plus the cull's faces.
- Fusion: proposals on one head group together; the face box wins, else the head a pose's face joints outline (a
  head seen from behind, ears and neck only, is hair, which Sheen is for), never the top of a body alone. A head is
  kept when it is inside a person (segmentation, ≥ 20% of its box) or, off a Mac, looks like skin or hair; is lit
  (≥ 10% of its inner ellipse above the room, so fingertips against black are out); and is a sure face (≥ 0.6) seen
  twice (another turn, the cull, or a pose), or once at ≥ 0.7 and well lit, or a less sure face backed by a pose,
  a body or the person mask, or a pose head with sure face joints inside a person.
- Cached per photo, file time and the edit as rendered in `<cache>/shotseer/heads`.

### The check (`autoface::check`; `suggest-edit`, `render --suggested`, `look --check`)

The frame at 1024 px with and without Pop and Sheen (Mist stays on in both: it is a whole-frame filter the owner
chose, no keep-out applies to it, so it can't reveal a missed face). It fails when:

- a **main face found** (kept out or not; at least 0.7 of the largest head's size: background faces the owner leaves
  to Pop are smaller) moved more than **1.5%** (mean |Δ luminance| / luminance over its lit, unsaturated pixels:
  not the black room, not dark hair, which Sheen is for);
- a **person** (Vision's segmentation, ≥ 8% of the frame) has neither a face found nor a keep-out (off a Mac: a
  skin-hued area in the upper frame);
- a **main subject is mostly outside the lift** (over half of the person pixels round a kept face, from the
  head down about four head heights, in the mask's falloff); informational at that level: the owner's approved
  frames put up to 45% of a subject there (DSC00975 with its hand fix 20%, without it 35%).

It says why with the place (`"a face changed 5.2% inside a person at (0.68, 0.25): a face may be missed"`), lists the
places measured and keep-outs with no head near them (stale, said, not failed). Calibration and results:
docs/research/autoface.md.

### The lift that follows the people (`develop::matte`, `Mask::subject`)

- `Mask::subject` = `ellipses` (default, as before) or `people`: the darkening weight is the least of the ellipses'
  and `1 − person`, `person` = smoothstep(0.3, 0.7) of a person matte.
- The matte is the upright photo's (survives turns and crops like the keep-outs): Vision's accurate person
  segmentation of the camera's picture (the same frame for thumbnails, the Edit view and exports), lifted, refined
  at 512 px: the **surroundings' darkness** `D` (the frame's mean luminance outside the outline within 4% of the long
  edge, 0.03 → 0.09 in the camera's picture ≈ 0.05 → 0.15 developed) blends a **generous** matte (grown 2.5% with a
  wide feather: hair blending into a dark room lifts to its tips; lifting near-black does next to nothing) and a
  **tight** one (0.3% softness, then a guided filter on the luminance so the edge follows outlines where there's
  contrast). `D` also **eases the falloff** to 25% of `Mask::ev` where lit (a lit backdrop isn't a vignette or a
  cut-out) and **holds Pop back** on the outline's band where lit (no halo along a bright boundary).
- Cached by content in `<cache>/shotseer/matte` (RGB PNG: red the matte, green `D`); the Edit view gets it as an RG8
  texture (`person_matte` command, `gldevelop.ts` `matteAt`, `easeAt`, `popHold`); `SHOTSEER_TEST_MATTE=<png>` gives
  every photo one in tests, and the UI test checks the GPU against Rust with it. Off a Mac there is no matte: a
  `people` mask lifts its ellipses, as before (renders on Windows/Linux of such an edit differ; said here).
- The club look uses `people` when a matte exists, else ellipses.

## Consequences

- Keep-outs can't go stale under geometry; old edits keep rendering identically until read and re-saved.
- Detecting costs about 1–2 s per frame on a Mac the first time (four turns × three Vision requests), cached after;
  the check renders the frame twice more at 1024 px.
- The matte adds one Vision request per photo whose mask is in `people` mode, cached; renders sample it per pixel.
- A `people` edit doesn't travel its matte over sync: the other computer makes its own (a Mac) or lifts ellipses.
