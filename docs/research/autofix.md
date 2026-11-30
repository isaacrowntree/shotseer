# The keep-out check fixes what it finds; the lift follows the subjects (stream AUTOFIX, 2026-11-30)

Measured on the owner's 69 club picks (Sony ILCE-7M5, 2026-11-29/30), read only: edits changed in memory, caches
only. `cargo run --release --example autofixeval -- picks.txt hand.tsv` (the check and its fix),
`cargo run --release --example peopleroles -- <out> <photos>` (who is lifted, renders side by side). ADR 0026.

## Why growing a keep-out "changed nothing" (DSC01140, DSC01168)

- The growth never reached the edit: the edit history has one "Face keep-outs" save on each, at 1796023297,
  DSC01140's hand keep-out still `rx` 0.05 (the same as placed).
- The check measured with Mist on: DSC01140 changed 1.77% with its keep-out, 0.00% with Pop and Sheen alone (Mist
  diffuses Pop's change to the hair round the face into it). Growing the keep-out in code lowers it either way:
  1.77 → 1.17 (×1.3) → 0.21 (×1.69) → 0.01% (×2.2). DSC01168's head (a cull face) moved 1.63% with Pop and Sheen
  alone: one ×1.3 growth by the fix brings it under 0.5%.

## Calibration (Pop and Sheen alone, Mist and Halation off)

| | changed |
|---|---|
| faces wholly inside a keep-out (saved edits) | 0.00–0.18% |
| heads a keep-out only partly covers (DSC00948, 00959, 00975, 01115, 01163, 01168, 01186) | 0.69–1.63% |
| the worst face with every keep-out taken away | over 0.5% on 65 of 69 (the rest 0.00–0.34%: skin-hued faces Pop barely moves, or no head found) |

`CHANGED_MAX` = 0.5%. With every keep-out taken away the check fails 62 of 69 (the old one, Mist on, at 1.5%: 56).

## The three false flags

| Frame | Before | Now |
|---|---|---|
| DSC01123 (0.47, 0.35) | a person with no face found | said: the back of a head (no skin, no face points) |
| DSC01129 (0.44, 0.20) | a head changed 3.1% | said: the back of a head (a pose with eyes at 0.39; real faces found by pose alone: 0.46–0.85) |
| DSC01138 (0.78, 0.05) | a person with no face found | said: cut off by the frame's top edge |

## The agent loop on the 69

The owner's saved edits with my 7 hand keep-outs taken away, the people's roles filled, then `autoface::fix`:

- 8 keep-outs added (plus 4 grown); 6 of the 7 hand ones placed within a face radius: DSC00975 (0.68, 0.25),
  DSC01006 (0.78, 0.43), DSC01054 (0.24, 0.51), DSC01069 (0.45, 0.35), DSC01140 (0.59, 0.35), DSC01205 (0.45, 0.26).
  Not placed: DSC01168 (0.62, 0.31), a background face the roles leave in the falloff (no Pop reaches it); with
  the lift as saved (no roles, `AF_NO_ROLES=1`) the fix grows it and the frame passes.
- Also kept out: DSC00948 (0.85, 0.82), DSC00959 (0.70, 0.28), DSC01115 (0.38, 0.43), faces Pop changed 0.7–1.3%;
  grown: DSC01163, DSC01186 (twice each).
- **Frames that need a human look: 0** (11 before).

## Who the lift follows (`develop::people`)

Scores as a share of the best in each frame (the edit's own crop; roles as decided):

| Frame | Lifted | Left in the falloff |
|---|---|---|
| DSC01001 | the woman (1.00) | the far-left man (0.00, no body found: one piece with her in the segmentation, his own now), the man at right (0.38, 0.28: not joined to her, 6% of the long edge) |
| DSC00962 | the man (1.00) and the woman (0.19, 84% inside the ellipse), her arms (inside the ellipse) | the crowd at the right edge (0.00) |
| DSC00975 | the man in the cap (1.00), the woman (0.36, partner: their outlines together over 18% of the long edge, scale 0.58) | the woman behind at right (0.16, 0.08), the room above (0.00) |
| DSC01015 | three women (1.00; 0.35 and 0.30, inside the ellipse) | none |
| DSC01019 | the couple (1.00, and 0.00 but 87% inside the ellipse) | none |
| DSC01159 | her (1.00), her partner (0.73), two pieces inside the ellipse | none |
| DSC01151 | the two dancers (1.00, 0.69) | the figure behind (no body found) |

The falloff (outside the ellipses) mean luminance, ellipses only → everyone lifted → roles: DSC01001 0.040 → 0.125
→ 0.042; DSC00962 0.027 → 0.071 → 0.052; DSC00975 0.022 → 0.094 → 0.082 (her back and hair, the point of the
people lift); DSC01151 0.0071 → 0.0142 → 0.0089 (the room dark again: the falloff eases only round the lifted
people). DSC01015 and DSC01019 stay brighter than the ellipses alone: their subjects fill most of the falloff.

Vision's person instance masks (`VNGeneratePersonInstanceMaskRequest`) were tried first: on these frames they gave
one instance over nearly the whole picture (DSC01001, DSC01159) or labels spilling over the background, so the
split comes from the bodies Vision finds instead. Depth Anything V2 Small (focalcut's nearness) wasn't needed for
the acceptance frames; head size stands in for it.
