# 0019. What Shotseer takes from LightCraft and Lightroom, and what it leaves to them

Date: 2026-11-28 · Status: accepted (owner's choices, 2026-11-28)

## Context

ArtCraft's LightCraft (`storytold/lightcraft`, MIT OR Apache-2.0, pure Rust) is a Lightroom-style editor. The study
(docs/research/artcraft-lightcraft-2026-11-28.md) found it ahead in RAW engine depth, Lightroom read-back, catalog
engineering and test gates, and behind Shotseer in Lightroom write-back, culling, tethering, sync and safe import.
The owner's direction: take as much from LightCraft as we can, in every area, except tools where Lightroom does it
better or that need hard colour science.

## Decision

**Build (taking LightCraft's approach and code where it leads):**
- **Develop basics, done well:** crop, straighten, rotate, basic tone and white balance, dust spots, lens correction;
  a develop process version so a retune never changes saved edits; GPU/CPU parity in `check`; sliders defined once in
  Rust. Lightroom's develop settings read back when Shotseer has no edit (basic tone, WB, crop).
- **Copy/paste and sync settings:** copy one photo's edits to a selection, choosing which tools.
- **History:** step back through a photo's edits (no named snapshots).
- **Stacks:** stack shots by hand, alongside automatic bursts.
- **Map / GPS:** photos on a map, place names from GPS (GeoNames as a downloaded component), place tagging.
- **Export extras:** presets for real jobs, watermark, output sharpening, size and metadata options.
- **Lightroom catalog import, CLI/agent driven:** `shotseer lightroom import <catalog>` (folders, collections, marks,
  keywords) with `--dry-run` and JSON output, not a UI flow.
- **A good CLI instead of an MCP server:** every action reachable from `shotseer`, with JSON output, so agents use it.
- **Engineering practice from LightCraft:** fuzzing and crash corpora for parsers, proptest for maths, durable writes,
  byte-range raw preview reads, benchmark history with a regression gate, tests that say why they skip.
- **Compare and Survey** with before/after for choosing within a burst (culling, not editing).

**Leave to Lightroom / LightCraft (the handoff keeps their work intact):**
- Colour science: HSL, colour grading, camera profiles and calibration, RGB channel curves.
- Tone curve (round-tripped untouched in sidecars).
- Local adjustments and masks, heal/clone beyond dust, sharpening/noise reduction as develop tools, virtual copies,
  named snapshots, presets for develop tools beyond the basics, print and book.
- In-process plugins and docking layouts: not now. (Out-of-process tools through a CLI contract: yes, ADR 0021.)

**Handoff, both directions:** Lightroom via `crs:`, `xmpDM:pick`, ratings, labels, keywords, IPTC (ADR 0005, J6-02);
LightCraft reads `crs:`, ratings, labels and keywords and keeps flags in `lc:flag`, so Shotseer also writes and reads
`lc:flag` (owned by namespace URI) and leaves `lc:settings` byte for byte. "Open in Lightroom / LightCraft" for the
selection when installed.

**Long-term companion:** the owner expects LightCraft to grow to match Lightroom and to use it alongside Shotseer
(Shotseer culls, imports, tethers and syncs; LightCraft develops). So the LightCraft handoff is first-class, not a
courtesy: a round-trip test reads and writes sidecars with LightCraft's own XMP code at a pinned revision, so a change
on either side that would lose the other's work fails `check`; Shotseer follows LightCraft's metadata fields as they
evolve; and "Open in LightCraft" ships alongside "Open in Lightroom".

## Consequences

- Plan items outside "Build" go to ROADMAP as "left to the editor", with this ADR as the reason.
- Borrowed LightCraft code is pinned by git revision and attributed in THIRD_PARTY_NOTICES by hand.

## Addendum (2026-11-28, stream E): how stacks work

- **One rule, three kinds** (`src/stacks.rs`): bursts and brackets from shot times alone (frames of one body ≤ 1 s
  apart; a bracket when the exposure compensation steps; bodies lined up by `timeline` share bursts), your own
  stacks, and a tool's outputs with the photo they were made from (`tools::outputs`, ADR 0021). Grouping by time alone
  means the grid is grouped at first paint and an analysis replying never regroups it (J3-01); the analysis only
  ranks inside the stacks it is given (`cull::analyse_groups`).
- **Your stacks win:** `stacks.tsv` (a registered per-photo store, ADR 0020: it follows renames, Tidy, moves in
  Finder/Explorer, sync and copies into another library) holds your stacks and the photos you took out of automatic
  ones (`-`). Unstacking a burst keeps it apart until you stack it again.
- **What a stack does:** a closed stack shows one tile (your pick in it, else the frame chosen when it was first
  shown, kept for the session; J3-02) with a summary ("×5 · 1 pick · 3 rejects"); the loupe steps through every frame
  (J3-03); brackets and tool stacks get no best frame and no "softer than the rest" (J3-04), and P/X on a closed
  bracket marks all its frames. Stacks are Shotseer's view: nothing about them is written to XMP (Lightroom's own
  stacks live in its catalog and aren't read or written).

## Addendum (2026-11-29, stream LC): the flag in two places, and the round trip

- **`lc:flag` beside `xmpDM:pick`, one mark.** Shotseer writes the flag to both (`pick`/`reject`/`none` in LightCraft's
  namespace `http://ns.lightcraft.app/lc/1.0/`, found by URI whatever prefix a sidecar binds it to; Shotseer owns only
  `lc:flag`, never `lc:settings` or `lc:location`). Each half has its own marker (`shotseer:Pick`, `shotseer:LcFlag`)
  holding what Shotseer last wrote, as for every mark.
- **Newest wins, as for every mark.** A half still holding what Shotseer wrote is older than one an editor changed since.
  Reading (`xmp::sidecar_flag`, used by `carried` and `lightroom_marks`): exactly one half changed by an editor → that
  half, a cleared flag included; both changed (or no marker at all) → their value if they agree, a flag over "no flag"
  (LightCraft writes `lc:flag="none"` on every save, which mustn't erase a Lightroom pick), and for a pick against a
  reject, where nothing tells which is newer, Lightroom's `xmpDM:pick`. Writing (`xmp::flag_pair`): ownership is
  decided for the pair; while either half is an editor's newer change, an unforced write leaves both halves and reports
  the editor's flag as kept (Shotseer never pushes an older flag into one half); a flag the user has just set in
  Shotseer (`Force::flag`) is newer still and goes to both.
- **The round trip is LightCraft's own code** (`tests/xmp_lightcraft.rs`): `craft-metadata` (its XMP reader, writer
  and merge) is a dev-dependency at the craft-libs revision LightCraft pins; the thin layer above it (its `OWNED` rules,
  the packet a save writes, how a read takes marks, the `crs:` basics) lives in LightCraft's editor crates, so it is
  copied into `tests/lightcraft/` with its revision, and attributed in THIRD_PARTY_NOTICES (tests only).
- **Lightroom's develop settings read back** (`xmp::lightroom_edit`, `develop::initial_edit`): with no Shotseer edit, the
  develop panel starts from Lightroom's basic tone, white balance (only when the raw's as-shot white is known:
  Shotseer's `shotseer:AsShot` note or `crs:AsShotTemperature`; else said as not carried) and crop. Nothing is saved
  until the user changes something; exports still use Shotseer's saved edit only (superseded by the stream D2
  addendum below: every render uses the effective edit).
- **Open in Lightroom Classic / LightCraft** (`editors`): found where their installers put them (macOS bundle paths, then
  Spotlight by bundle id `com.adobe.LightroomClassicCC7` / `ai.storyteller.lightcraft`; Windows App Paths, then the
  default install folders; Linux `lightcraft` on PATH), never searched for across the disk.

## Addendum (2026-11-29, stream D2): one effective edit, `xmp:Rating=-1`, what exports carry

- **One rule for every render.** The effective edit (`develop::effective_edit`) is Shotseer's saved edit, else
  Lightroom's develop settings read back from the sidecar, else none. Exports, Publish's rendered JPEGs, Copy
  picture, the grid's and filmstrip's tiles, the loupe and Paste (which pastes onto what the photo shows) all use
  it, so a Lightroom-only photo no longer exports unedited. The read-back is approximate: an export's result says
  "Lightroom's edit (approximate), not carried: …" for what couldn't be carried, as `shotseer edit` does, and the
  develop panel shows a "Lightroom edit (approximate)" badge whose tooltip lists it. Nothing is written until the
  user changes something.
- **`xmp:Rating="-1"` reads as a reject** (LightCraft, Bridge and Lightroom before 13.2 write it). It is a third
  half of the one flag, applying the newest-wins rule above: only an editor writes it, so it beats what Shotseer
  last wrote; an editor's stated pick in `xmpDM:pick`/`lc:flag` beats it (as Lightroom's pick wins a pick-against-
  reject tie), and a reject beats a stated "no flag" (a flag over "no flag"). Unforced, it holds the pair like an
  editor's change; when Shotseer writes the flag (the user just flagged, or Shotseer's own reject read from it),
  the reject lives in `xmpDM:pick`/`lc:flag` and the rating becomes `0` (then Shotseer's stars, if any).
- **Shotseer never writes `-1`.** The flag already goes to the two fields Lightroom Classic ≥ 13.2 and LightCraft
  read, and `xmp:Rating` holds the stars: one value can't be both "rejected" and "3 stars", so writing -1 would
  erase a rating, and editors that read `xmpDM:pick` would see the same reject twice.
- **Exports carry a colour profile, without colour science.** No conversion happens: the profile names the
  space the pixels already are in, sRGB (RAW previews, ordinary JPEGs, HEIC via ImageIO, which converts) or
  Display P3 (a JPEG with a P3 profile, passed through). Profiles: Compact ICC Profiles v2 micro, CC0.
- **Text watermarks** use the bundled Inter SemiBold (OFL 1.1) through `ab_glyph` (Apache-2.0, pure Rust,
  maintained, small: glyph outlines and coverage only). `fontdue` (similar, its own layout) and `cosmic-text`
  (full shaping and font fallback, many more crates) were the alternatives; a watermark is one short line, so
  shaping isn't worth its weight. A character the font lacks is refused by name, never drawn as a box.

## Addendum (2026-11-30, stream AIEDIT): Shotseer is the editor an AI agent drives

**Decision (owner, 2026-11-30).** The workflow is: (1) the owner culls and does all geometry in Shotseer's UI
(crop, rotate, straighten, resize); (2) an agent, through the CLI, does colour and subjects on the picks, inside the
owner's crop: exposure for the people, white balance and tint, purple/magenta tamed, skin right, highlight roll-off
for light trails, and a subject-centred vignette; the agent looks at each frame and chooses its parameters; (3) the
library shows the agent's suggested edits and the owner applies them or not, per photo or a whole day.

**This supersedes "colour science left to Lightroom" for these tools only.** Process 2 adds Blacks, Highlight
roll-off, purple/magenta saturation and luminance, skin luminance and a subject mask (ellipses in the cropped
output, darkening outside them in EV). Camera profiles and calibration, tone and RGB curves, full HSL and
colour-grading panels, and general local adjustments stay with Lightroom/LightCraft as above.

- **The maths is the prototype the owner approved** on four real frames (docs/research/aiedit/prototype-grade.py,
  prototype-params.json), in `develop::grade` and `gldevelop.ts`; `grade::tests::grading_matches_the_prototype`
  holds the two together on synthetic frames, the UI test the GPU to the Rust renderer. Process 1 is unchanged;
  process 2 renders process 1's tools identically, so an old edit taking up a grading tool moves to process 2
  without changing what it showed.
- **The agent's half never touches geometry.** A suggestion is a `Look` (every develop value but crop, straighten,
  spots and lens; unknown fields refused). It records the geometry it was made for: a crop or straighten changed
  since makes it stale, said in the UI and CLI, and it is never applied (its mask would be misplaced).
- **Suggestions are proposals, not edits.** `suggestions.json` is a registered per-photo store (ADR 0020) that
  follows moves but doesn't travel; applying merges the look into the effective edit as one saved change (one undo
  step, "Suggested edit applied (DSC01049)"), after which it is the edit and travels as edits do.
- **Subjects can be marked by hand** (Edit › Subjects, O) when the subject isn't obvious: `subjects.json`, a
  registered store that travels (the owner's work), in the cropped output's coordinates with the geometry they were
  marked under, read back through today's geometry so they survive crop changes. They win over detected faces for
  `look` and `suggest-edit --auto`.
- **The CLI is the agent's interface** (CLAUDE.md "Editing as an agent"): `look` → `suggest-edit` → `render
  --suggested` → check → the owner applies (or `apply-suggestion`). `suggest-edit --auto` is the non-agent default
  computed from faces (or marked subjects) and frame stats; an agent refines it.
- **Lightroom sees what it has fields for:** `Blacks2012`, HSL `SaturationAdjustmentPurple/Magenta`,
  `LuminanceAdjustmentPurple/Magenta`, `LuminanceAdjustmentOrange` (skin). Highlight roll-off and the subject mask
  have no clean equivalent (a Lightroom radial gradient is in uncropped coordinates with its own falloff): they
  travel in `shotseer:Edit` only, and the sidecar write says so.

## Addendum (2026-11-30, stream MIST): Mist, a Black Pro-Mist filter (process 4)

**Why.** The owner's club frames (dark rooms, +1 EV lifts, a −65 floor) looked "too sharp, too digital"; they asked
for "a bit of a Tiffen Black Mist vibe on the subjects" and approved a numpy prototype. A Black Pro-Mist scatters a
fixed share of the light, so a source glows in proportion to its brightness (halation), the highlights roll in more
softly, and fine texture softens, while the blacks stay deep (a *white* Pro-Mist lifts them).

**Decision.** One slider, Mist (0…100, Presence section), process 4 (`develop::mist`, mirrored in `gldevelop.ts`):
process 4 renders every earlier tool exactly as process 3, so an edit taking Mist up moves to 4 without changing
what it showed. It acts on the whole developed picture (8-bit, after every other tool, in linear light), not
through the subject mask: a filter on the lens has no mask, and the faces want the softening.

- **Micro-diffusion**: luminance pulled toward its blur (σ 0.0018 × long edge) by up to 0.75 × a mid-tone weight;
  every channel scaled by one factor, so skin keeps its hue.
- **Halation**: a pixel blooms by how far its brightest channel is above 0.5 linear (^1.5), all three channels, so
  the glow keeps the source's colour (the prototype's per-channel knee at 0.35 turned a magenta light's glow red
  and made flash-lit skin glow); blurred at 0.012 and 0.035 × long edge (60 : 40), less a 0.002 veil (a big bright
  area doesn't grey the room), added × 1.1.
- **Highlight compression**: `v / (1 + 0.25 k v)`.
- Every blur is a grid sized as a share of the long edge (as Pop's), so previews and exports match.
- Measured on three of the owner's frames at Mist 40 over their saved edits with Pop 20: the darkest 5% unchanged
  (0.73, 0.16, 1.00 of 255 before and after), face fine-texture s.d. down 14–30%, face brightness within 1%.
- Lightroom has no equivalent: Mist travels in `shotseer:Edit` only, and the sidecar write says so.
- The club style (`suggest::club`) adds Mist 40 and lowers Pop from 35 to 20.
