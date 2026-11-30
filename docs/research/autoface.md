# Face keep-outs found and checked automatically (stream AUTOFACE, 2026-11-30)

Measured on the owner's 69 club picks (Sony ILCE-7M5, 2026-11-29/30), read only, with
`cargo run --release --example autofaceeval -- picks.txt out.tsv` (renders and caches only; edits changed in
memory). Ground truth: the 104 keep-outs the owner approved on those picks. Renders: `examples/matterenders.rs`.

## Detection: recall and false positives

A ground-truth keep-out is found when a detected one's centre lies inside it or its centre inside the detected one.

| | found | not in the owner's keep-outs |
|---|---|---|
| Before (the cull's faces, main subjects, camera picture, upright only) | 93 / 104 (89%) | 1 (DSC00960: fingertips against black) |
| After (`develop::autoface`) | 99 / 104 (95%) | 9 |

The frames the owner fixed by hand:

| Frame | Before | After |
|---|---|---|
| DSC00962 | 0 / 1 | 1 / 1 |
| DSC01024 | 0 / 2 | 1 / 2 (the face at (0.54, 0.33) still missed) |
| DSC01027 | 0 / 1 | 0 / 1 (a head turned away: an ear and hair) |
| DSC01033 | 0 / 1 | 1 / 1 |
| DSC01038 | 0 / 1 | 1 / 1 |
| DSC01088 | 0 / 2 | 2 / 2 |
| DSC01123 | 0 / 1 | 0 / 1 (a face in the shadow of a hat brim) |
| DSC00999 (man in a cap) | 1 / 2 | 2 / 2 |
| DSC01205 (kissing woman) | 1 / 2 | 1 / 2 (her profile still missed) |
| DSC00960 false positive | 1 | 0 (one detection only, 30% lit: dropped) |

Lost against before: DSC01090 (a face tilted back past 100°, found once by the cull at 0.62, lit: the same
profile as the back of a braided head on DSC01028, so dropped).

The 9 "not in the owner's keep-outs", looked at one by one: 8 are real faces the owner left to Pop: main subjects
on DSC00975 (the man in the cap, changed 5.2% before stream FILM), DSC01006 (the man), DSC01069 (the blonde
woman's profile), and background faces on DSC00995, DSC01154, DSC01168, DSC01205, DSC01214. One is doubtful
(DSC00972, a dark patch left of the woman).

## The check

Calibration (after merging stream FILM's dithered, crop-first renders, which lowered every measure): faces kept
out move 0–1.35%; threshold `CHANGED_MAX` = 1.5%.

- **The owner's edits**: 62 / 69 pass. The 7 that don't are 4 real faces and one head Pop changes that have no keep-out
  (DSC00975 2.1%, DSC00995 2.7%, DSC01006 2.2%, DSC01069 2.2%; DSC01140 2.5% on a head found by its pose, not
  looked at), DSC01054 (a person at (0.18, 0.42)
  with no face found: the back of a head) and DSC01205 (61% of a subject in the falloff).
- **Keep-outs removed** (in memory): 56 / 69 fail; DSC01082 (2.06%), DSC01033 (1.59%) and DSC01038 (2.87%) all fail.
  Those that still pass have skin-hued faces, which Pop and Sheen leave alone anyway, or (DSC01027, DSC01123)
  no head found at all.
- The margin is thin: DSC01033's stripped face is 1.59% against 1.35% for the most a kept-out face moved.
- "Outside the lift" (people mode's addition): share of the person pixels round each kept face, head down
  about four head heights, in the falloff. The owner's approved edits reach 45% (61% on DSC01205); DSC00975 is 20%
  with the owner's second ellipse and 35% without it, so the measure can't separate that miss: it fails only over
  50%. In people mode the lift follows the matte, so the miss doesn't happen.

## The person-outline lift

`examples/matterenders.rs` renders each frame with the mask as ellipses and as `people`, plus 100% crops:

- DSC00975 (its first ellipse only): her back, hair and hips lifted out of the falloff; the crowd behind is
  lifted too where Vision's segmentation includes it.
- DSC01159 (turned a quarter, straightened −25°): the matte lands on her through the geometry; the dark hair
  lifts to its tips (100% crop), with a soft glow over the black just past them (the generous growth).
- DSC01123, DSC01088: hair against the dark room lifted to the tips; on DSC01088 a faint glow above the braids.
- DSC01013 (red carpet, lit backdrop; surroundings' darkness 0.08): no aura, the falloff eased (the ceiling
  stays light); DSC01006 (mixed: dark left, lit bar right): generous on the left, tight on the right.
