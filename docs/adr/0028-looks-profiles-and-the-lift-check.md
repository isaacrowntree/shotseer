# 0028. Looks and profiles in Edit, applied directly; the lift check in every people suggestion

- Status: accepted (stream UICLUB, 2026-12-01; owner's request: do in the app what an agent did from the
  CLI on the night's picks, the club look, its checks and publishing to a gallery bracket; then "rework the
  Club look button into a Looks system", on the model of Lightroom's presets and profiles in Shotseer's own
  words)
- Date: 2026-12-01
- Amends: ADR 0019 addendum (suggested edits), ADR 0026 (the check), ADR 0027 (the lift), ADR 0023 (raw develop)

## Context

The club look existed only as `shotseer suggest-edit --auto --style club`: faces from the cull, the look from
the frame's stats, who the people lift follows (`people::roles_for`), keep-outs found, checked and fixed
(`autoface`), stored as a suggestion the owner shows with Y and applies with Shift+Y. An agent ran it photo by
photo. `examples/liftscan.rs` found what a `people` lift draws that the photo doesn't have (hard edges across
one surface, holes, split skin), but only by hand, and on 2026-12-01 it called orange laser lines and the dark
above a head "split skin". Publishing from the app had neither brackets nor `--replace`.

## Decision

### One path for the whole suggestion (`suggest::finish`, `suggest::faces_of`)

What `suggest-edit` did after choosing a look moved into the library: keep-outs moved into the upright photo,
who the lift follows (as sent, else decided), the keep-out check and its fix, and the lift check. The CLI and
the app's looks call it; nothing is done twice. `Style::ClubSoft` (`--style club-soft`) is the club look held
back (Pop 12, Sheen 30, Mist 25, Halation 30, the falloff 1.4 EV).

### The lift check (`develop::liftcheck`, `autoface::Check::lift`)

The scan is the library's and runs whenever a check runs on an edit with a `people` lift; a flag makes the
check not ok with its reason ("skin is half lifted, half in the falloff at (x, y)…"). Split skin needs skin:
hue 0–45°, saturation 0.15–0.75, lit (display luminance ≥ 0.18) and inside a person (Vision's matte). The
render is sized on the crop, at 768 px: at 512 a small hole on the old lift was lost, at 1024 it costs half as
much again. Measured (docs/research/matteedge.md): 0 of the 69 club picks and 0 of the night's 11 on today's
lift; on 05ba64e's lift every one of the 11 photos the old scan flagged is still flagged; ~0.22 s a photo.

### Looks (`develop::looks`, Edit's Looks panel, `shotseer looks`)

- **Built-in**: Club, Club soft, Natural. Each is *adaptive*: made per photo when applied (exposure from the
  faces, who is lifted, faces kept out and fixed, both checks), never just sliders.
- **Yours**: an edit saved with the tools chosen from the copy dialog's groups (profile, light with Presence,
  colour, lens, subject mask; never crop, straighten or spots), kept in `looks.json` beside the settings with a
  version (another version reads as none, ADR 0001), renamed, deleted (Undo restores), favoured (listed
  first). One carrying a subject mask that follows the people is adaptive too: its people and keep-outs are
  found again on each photo; any other just sets its sliders.
- **Recommended**: left out. The culling profile (`taste.json`) learns which photos are kept, not how they are
  edited; nothing records which look a photo was given and kept, so there's nothing cheap to rank looks by.
- The panel shows each look as a thumbnail rendered on the open photo (made quickly: no roles, fix or checks;
  cached per photo, edit and look); hovering or focusing one draws it in the loupe through the GPU path. A
  click makes it in full and applies it. **Amount** (0–200%) scales the change from the edit it was applied to:
  each slider moved that share of the way (held in its range), the lift's EV likewise; live, one undo step per
  drag. The same maths serve `shotseer looks apply --amount`.

**A look applies directly, with Undo; suggestions stay for agents.** The owner picks a look in the panel or
for a selection because they want it now; a suggestion is a proposal from someone else, which is why it waits
behind Y. Applying directly keeps the owner's crop and angle, is one undo step (one for a whole selection), and
writes Edit's history. The check isn't lost: a photo whose check isn't ok is named with its reason, in the
panel after applying and in the Looks sheet's list for a selection.

A selection (the grid's menu, the day's "Look…" button, Ctrl/⌘+Shift+Y) goes through the Looks sheet: choose
the look and Amount; the app applies it in the background, one photo at a time (the stores and caches are
written per photo: suggestions lost writes when run in parallel), with progress and Stop; the photos to look
at are listed and open in the loupe.

### Profiles (`Edit::profile`)

The base rendering before the tools, a strip above the looks: **Camera matched** (the default: a raw developed
from its sensor data, the camera's colour and tone fitted per photo, ADR 0023) and **Camera JPEG** (the
camera's own picture: its JPEG twin, else the one inside the RAW). Every render honours it (`Profile::base`):
exports, publishing, the Edit preview, the GPU source (`&d=1` or the plain picture) and its lens correction.
It goes with Copy/Paste and saved looks (`Tool::Profile`). Not built: an Amount for a profile (the two are
fitted to look alike; blending them has no meaning) and a neutral profile (the raw path always goes through
the camera fit; an unfitted scene-referred rendering would need its own tone curve and cache).

### Publishing a bracket, replacing what changed

The Publish sheet has a Bracket field (the brackets sent to that gallery before offered, the last one filled
in, remembered per gallery in Settings; the device API doesn't list a gallery's brackets), a "Replace photos
already in the gallery that changed" switch (on when the gallery has photos from Shotseer) and the plan's
counts before sending. Planning is the library's (`replace::plan_against`), shared with the CLI.

## Consequences

- `suggest-edit`'s JSON `check` gains `lift` (`ok`, `why`, `flags` with place, size, steepness); `look --check`
  and `render --suggested` report it too.
- `Edit` gains `profile` (omitted when matched): sidecars and edits carry it; renders key on it via the stamp.
- The Edit panel is longer; Looks can be collapsed (remembered).
