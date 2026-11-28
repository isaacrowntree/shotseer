# 0019. What Siftshot takes from LightCraft and Lightroom, and what it leaves to them

Date: 2026-11-28 · Status: accepted (owner's choices, 2026-11-28)

## Context

ArtCraft's LightCraft (`storytold/lightcraft`, MIT OR Apache-2.0, pure Rust) is a Lightroom-style editor. The study
(docs/research/artcraft-lightcraft-2026-11-28.md) found it ahead in RAW engine depth, Lightroom read-back, catalog
engineering and test gates, and behind Siftshot in Lightroom write-back, culling, tethering, sync and safe import.
The owner's direction: take as much from LightCraft as we can, in every area, except tools where Lightroom does it
better or that need hard colour science.

## Decision

**Build (taking LightCraft's approach and code where it leads):**
- **Develop basics, done well:** crop, straighten, rotate, basic tone and white balance, dust spots, lens correction;
  a develop process version so a retune never changes saved edits; GPU/CPU parity in `check`; sliders defined once in
  Rust. Lightroom's develop settings read back when Siftshot has no edit (basic tone, WB, crop).
- **Copy/paste and sync settings:** copy one photo's edits to a selection, choosing which tools.
- **History:** step back through a photo's edits (no named snapshots).
- **Stacks:** stack shots by hand, alongside automatic bursts.
- **Map / GPS:** photos on a map, place names from GPS (GeoNames as a downloaded component), place tagging.
- **Export extras:** presets for real jobs, watermark, output sharpening, size and metadata options.
- **Lightroom catalog import, CLI/agent driven:** `siftshot lightroom import <catalog>` (folders, collections, marks,
  keywords) with `--dry-run` and JSON output, not a UI flow.
- **A good CLI instead of an MCP server:** every action reachable from `siftshot`, with JSON output, so agents use it.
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
LightCraft reads `crs:`, ratings, labels and keywords and keeps flags in `lc:flag`, so Siftshot also writes and reads
`lc:flag` (owned by namespace URI) and leaves `lc:settings` byte for byte. "Open in Lightroom / LightCraft" for the
selection when installed.

**Long-term companion:** the owner expects LightCraft to grow to match Lightroom and to use it alongside Siftshot
(Siftshot culls, imports, tethers and syncs; LightCraft develops). So the LightCraft handoff is first-class, not a
courtesy: a round-trip test reads and writes sidecars with LightCraft's own XMP code at a pinned revision, so a change
on either side that would lose the other's work fails `check`; Siftshot follows LightCraft's metadata fields as they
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
  bracket marks all its frames. Stacks are Siftshot's view: nothing about them is written to XMP (Lightroom's own
  stacks live in its catalog and aren't read or written).

## Addendum (2026-11-29, stream LC): the flag in two places, and the round trip

- **`lc:flag` beside `xmpDM:pick`, one mark.** Siftshot writes the flag to both (`pick`/`reject`/`none` in LightCraft's
  namespace `http://ns.lightcraft.app/lc/1.0/`, found by URI whatever prefix a sidecar binds it to; Siftshot owns only
  `lc:flag`, never `lc:settings` or `lc:location`). Each half has its own marker (`siftshot:Pick`, `siftshot:LcFlag`)
  holding what Siftshot last wrote, as for every mark.
- **Newest wins, as for every mark.** A half still holding what Siftshot wrote is older than one an editor changed since.
  Reading (`xmp::sidecar_flag`, used by `carried` and `lightroom_marks`): exactly one half changed by an editor → that
  half, a cleared flag included; both changed (or no marker at all) → their value if they agree, a flag over "no flag"
  (LightCraft writes `lc:flag="none"` on every save, which mustn't erase a Lightroom pick), and for a pick against a
  reject, where nothing tells which is newer, Lightroom's `xmpDM:pick`. Writing (`xmp::flag_pair`): ownership is
  decided for the pair; while either half is an editor's newer change, an unforced write leaves both halves and reports
  the editor's flag as kept (Siftshot never pushes an older flag into one half); a flag the user has just set in
  Siftshot (`Force::flag`) is newer still and goes to both.
- **The round trip is LightCraft's own code** (`tests/xmp_lightcraft.rs`): `craft-metadata` (its XMP reader, writer
  and merge) is a dev-dependency at the craft-libs revision LightCraft pins; the thin layer above it (its `OWNED` rules,
  the packet a save writes, how a read takes marks, the `crs:` basics) lives in LightCraft's editor crates, so it is
  copied into `tests/lightcraft/` with its revision, and attributed in THIRD_PARTY_NOTICES (tests only).
- **Lightroom's develop settings read back** (`xmp::lightroom_edit`, `develop::initial_edit`): with no Siftshot edit, the
  develop panel starts from Lightroom's basic tone, white balance (only when the raw's as-shot white is known:
  Siftshot's `siftshot:AsShot` note or `crs:AsShotTemperature`; else said as not carried) and crop. Nothing is saved
  until the user changes something; exports still use Siftshot's saved edit only.
- **Open in Lightroom Classic / LightCraft** (`editors`): found where their installers put them (macOS bundle paths, then
  Spotlight by bundle id `com.adobe.LightroomClassicCC7` / `ai.storyteller.lightcraft`; Windows App Paths, then the
  default install folders; Linux `lightcraft` on PATH), never searched for across the disk.
