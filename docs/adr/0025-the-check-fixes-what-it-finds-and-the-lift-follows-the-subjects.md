# 0025. The keep-out check fixes what it finds; the people lift follows the subjects, not the crowd

- Status: accepted (stream AUTOFIX, 2026-11-30; owner's request: "try to reduce this need for manual intervention", then "lift the main subjects and their dance partners", "the man on the left is not good", "that background is no longer dark")
- Date: 2026-11-30
- Amends: ADR 0024

## Context

Applying the club look to the owner's 69 picks, the check (ADR 0024) flagged 11 frames. An agent fixed them
by hand: 7 real faces got keep-outs, 3 were false flags (the back of a head twice, a person cut off by the
frame's top edge), and on two frames growing the hand keep-out "changed nothing". Then the owner saw the
`people` lift raise the crowd behind the dancers (DSC00962), a man beside the woman the frame is about
(DSC01001), and a lit room that had been dark (DSC01151).

The "changed nothing" had two causes: the growth never reached the saved edit (one keep-out save in the
history, radius unchanged), and the check measured with Mist on, which spreads Pop's change to the hair round
a kept-out face into the face (DSC01140: 1.77% with its keep-out; Pop and Sheen alone 0.00%). Growing it in
code lowers either measure (1.77 → 1.17 → 0.21%).

## Decision

### The check measures what keep-outs govern

`autoface::check` renders with and without Pop and Sheen, **Mist and Halation off in both**: they are optical
filters over the whole frame, which the owner approved everywhere and no keep-out applies to. Re-calibrated on
the 69 picks: a face wholly inside its keep-out moves at most 0.18%, heads a keep-out partly covers 0.69–1.63%,
and with every keep-out taken away the worst face moves over 0.5% on 65 of 69: `CHANGED_MAX` = 0.5%.

Said, not failed (`Region::ignored`): the **back of a head** (a head found by its pose alone, eyes under 0.42,
no skin: DSC01129; a person with no face found whose head shows no skin and no face points: DSC01123), a
person **cut off by the frame's top edge** (DSC01138), and anyone **in the falloff** (crowd, not lifted).

### The check fixes what it finds

`suggest-edit` (and `--auto`) runs `autoface::fix` unless `--no-fix`: a head the check names that changed
with no keep-out gets one round its box (`keepout::around`, stored in the upright photo); one with a keep-out
that still changed gets it grown ×1.3 up to 2.2× its first size; then the check again, at most five rounds.
Never a keep-out where the check names no head. Reported as `fixed: [{at, size, why}]` and in the words.

### Keep-outs and people from the CLI

`--params` takes `keepouts` (the whole list, in the cropped frame, as the JSON's `keepouts` shows them) and
`people` (`[{at, role}]`, in the cropped frame), both moved into the upright photo once. `mask.keepouts`
stays the stored, upright form; the old `mask.faces` still works and is moved once. Agents use `keepouts`.

### The people lift follows the subjects (`develop::people`, `Mask::people`)

After focalcut's subject rule (salient, near, large; partners at a lower bar): the segmentation is split by
the bodies Vision finds (poses claim the segmentation round their skeleton, heads the shoulders under them;
Vision's person instances gave one blob over club frames), scored in the edit's frame by (0.25 + saliency) ×
(head size / the largest)² × √(area / the largest) with Vision's attention saliency in place of BiRefNet and
head size in place of depth; a subject at 0.45 of the best or mostly inside the edit's subject ellipse; a
partner at 0.2 whose outline runs along a subject's for 1.5 head sizes at a similar scale (0.55); the rest
crowd. The edit stores the roles as points in the upright photo (`Mask::people`); `matte::for_edit` lifts only
the subjects and partners and eases the falloff only round them. An edit with no roles lifts everyone as
before, so no saved edit changes; `suggest-edit` fills the roles for a `people` mask (JSON `people`, with why).
The Edit view gets the same matte (`person_matte(path, people)`), so the GPU's maths is unchanged.

Depth Anything V2 (focalcut's nearness) was not added as a component: head size, the subject ellipse and the
crop decided the owner's acceptance frames (docs/research/autofix.md). It is the next step if they don't.

## Consequences

- On the 69 picks, read only, with the hand keep-outs taken away: the agent loop places 6 of the 7 by itself
  (the seventh is a background face the roles leave in the falloff, where Pop doesn't reach), 0 frames need a
  human look (11 before).
- A `people` edit's render now depends on the roles it carries; an agent can override them.
- Detecting people costs four Vision passes and a saliency request per photo the first time, cached.
