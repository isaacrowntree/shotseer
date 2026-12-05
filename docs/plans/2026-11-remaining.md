# Plan: what's left after the UI-fix waves (2026-11-29)

Picks up where [2026-11-ui-fixes.md](2026-11-ui-fixes.md) stops. Every stream in that plan's progress table is
merged into main. main passes `cargo xtask check` and `cargo xtask e2e --linux`, with the Mac and Windows UI test
routes not run. That table's rows hold the detail of what each stream built and its own "Left:" notes; this file
gathers them into one queue.

Sections:
1. Your decisions: they unblock several items below.
2. Things only you can do: hardware, other machines, pushes and deploys.
3. Streams ready to run: each can be handed to an agent as written.
4. How to run a stream.

## 1. Decisions waiting on you

| # | Decision | Options (recommended first) | Unblocks |
|---|---|---|---|
| D1 | **J3-06 "not a reject"**: a shot the cull suggests rejecting but you want kept | **A + B**: drop shots with stars or labels from Suggested rejects (no new state), plus a local "not a reject" per-photo store. B needs a D3 addendum in ui-decisions.md. Alternatives C and D are in the E2 report. | Stream CULL3 |
| D2 | **Delete/Backspace removes a hand-placed dust spot**, an exception to "never delete from a key" (ADR 0011, D4) | **Keep**: it removes an undoable edit, never a file. The alternative is a menu item only. | nothing (already merged; revert if you say no) |
| D3 | **Tether port bind retry** (`tether::bind` retries "address in use" for up to 1 s; the `stopping_frees_the_port` test re-listens through it) | **Keep**: it covers a rare macOS race where the kernel frees the port late. The alternative is to find what holds it. | nothing |
| D4 | **Drag-out default** | **Original files plus sidecars**, with Alt/⌥ for the edited 2560 px picture (as merged). The alternative is the edited picture by default, which is slow and capped at 20. | nothing |
| D5 | **Clip frames travel with sync** (about 140 KB per clip) | **Travel** (as merged). The alternative is to rebuild them on each machine, a one-line change in `photo_state::ClipFrames`. | nothing |
| D6 | **`shotseer index` indexes clips too** | **Always** (as merged). The alternative is a `--clips` flag. | nothing |
| D7 | **clean-backdrop v3.2.0** (branch `speed`) | Fast maths as default? Install size OK? Then push, merge and tag, and bump shotseer's pin (`src/tools/mod.rs`, rev `b00f956…`). | Stream TOOLS3 |
| D8 | **focalcut `shotseer-contract`** (`6e65078`) | Push. First scrub client and event names from the tree; whether to rewrite history is your call. Then bump the pin. | Stream TOOLS3 |
| D9 | **color-grade-ai**: its `generate_lut.rb` | **Port to Python**, or keep Ruby. Then push `shotseer-contract` (`37ccec0`). | Stream TOOLS3 |
| D10 | **Raise the Shutterdrop issues upstream** (stream SHUTTERDROP report) | Yes or no. `receiver.py`'s `_normalise_eol` corrupts nearly every JPEG and HEIC; the token travels in clear; one shared secret and no revoke; no socket timeout; a stale host after the address changes; no token on `/health`; a QR code needs app support. | Shutterdrop fixes, protocol v2 |
| D11 | **Live publish: frames still waiting when tethering stops** (not picked yet) | **Let go** (as merged): publish them later from the day with the Publish sheet. The alternative is to keep them queued, so a pick after the shoot still sends them live. | nothing |
| D12 | **Live publish extras** | **Later**: map a tether segment to a Nexxara collection, and a route to take a photo back off Nexxara. Both add to contract v1 and need Nexxara API work. | Stream LIVEPUB2 |

## 2. Things only you can do

**Hardware and other machines**
- **Real phone with Shutterdrop**, iOS and Android:
  - Bonjour discovery and pairing with the code on the tether bar;
  - uploads;
  - the outbox resending after a pause or refusal.
  - Plan: `docs/research/tethering.md` §4.
- **Mac UI test route** (`cargo xtask e2e`, Mac unlocked and left alone), and the Windows route on IsaacPC (WSL plus the Windows app). Never run for streams C2 onward.
- **On Windows:**
  - text in photos (Windows OCR), the share sheet and drag-out;
  - Credential Manager for the Publish token;
  - Open in Lightroom / LightCraft detection.
  - `app/src/share.rs`'s Windows lines are not compile-checked at all.
- **Accessibility by hand:**
  - VoiceOver and NVDA;
  - Windows contrast themes;
  - 200% text.
- **Drag-out on macOS by hand**: WebDriver can't drop onto Finder.
- **Clip search on real footage**: the AI's results are only tested with a colour stand-in so far.
- **Real cameras**: the eye/head sharpness threshold (0.35) was chosen on synthetic heads, so check it on real bursts.

**Pushes and deploys (each needs your yes)**
- **Nexxara production**:
  - `SUPABASE_JWT_SECRET` into Doppler (`nexxara`) and the Worker;
  - migration push;
  - deploy on a better network;
  - push main;
  - delete branch `shotseer-publish`;
  - smoke tests;
  - delete the `nexxara-env-backup` scratch copy.
  - Live publishing needed no Nexxara change, but it can't reach the real site until these steps are done.
- Tool repos: D7–D9 above.
- shotseer itself stays local (never pushed) unless you say otherwise.

## 3. Streams ready to run

At most two at a time. Suggested order: CORE first, because it touches the shared UI files the rest edit; then
RUSTQ2 alongside the smaller streams.

### CORE: UI-swappable core (plan: 2026-11-ui-fixes.md "UI-swappable core"; docs/research/egui-readiness-2026-11-28.md)
1. **Data tables in Rust, generated to TypeScript** by `cargo xtask gen` and diffed by `check`: keymap, filters, verdict reasons, labels, settings form. The same table drives the Mac and Windows menus (hand-typed today in `platform/macos.rs`; ADR 0011's `keymap.json` was never built) and the shortcuts page.
2. **An `app-core` crate:**
   - a context instead of about 25 globals in `app/src`;
   - one background-job type in place of 6 hand-written copies;
   - a per-file write queue and an event trait;
   - `app/src` becomes thin command wrappers.
3. **Domain logic moved from TypeScript to Rust:**
   - import totals and the "can't import" sentence;
   - the suggested-reject rule;
   - a day's shot list (filters, bursts, sections);
   - opened-path resolution, export folders and pick trimming.
4. **One shader source:** WGSL in the library, turned into GLSL by naga at gen time. The CPU renderer is kept for export, and `glparity` runs in `check`. This also unblocks the clean-backdrop live preview (below).
5. **Behaviour tests against `app-core`** (about half the UI steps). Per-keystroke logic is written in Rust first, with generated vectors checking the TypeScript copy.

### RUSTQ2: Rust quality, tranche 2 (tranche 1 merged in d4d2a29)
From the "Rust quality" table and maturity list in 2026-11-ui-fixes.md, minus what tranche 1 and CORE cover:
- **Settings:** declared in one place with serde and specta derives, and the form metadata comes from one table.
- **Shared code:**
  - a generic `JsonStore<T>` in place of each store's own `load_map`/`save_map`;
  - a check that every per-photo store is registered (`photo_state`), if one isn't already enforced.
- **Docs:** CLAUDE.md's module table and test-hook list generated from module docs and checked by `check`.
- **Types:** a `RelPath` newtype everywhere for library-relative paths; `thiserror` in the library and `anyhow` at the edges.
- **Tests:**
  - proptest round trips (edits ↔ XMP, relative paths);
  - `insta` snapshots for `--json` output;
  - more fuzz targets (EXIF, sync request bodies, the Shutterdrop receiver's HTTP parser).
- **Tooling:**
  - move to spake2 0.5 once it is released (it brings curve25519-dalek 5.1). Then remove the RUSTSEC-2026-0620 ignore in deny.toml. Check that pairing between two Shotseer versions still works, or say it doesn't.
  - `cargo audit` beside `cargo deny`;
  - the release profile (LTO, codegen-units, panic strategy) measured;
  - `divan` benches guarding the performance numbers;
  - splitting the `shotseer` crate along its module seams, for compile time.

### CULL3: culling extras (needs D1)
- J3-06 as decided.
- Hold Space for a temporary 100%, and Z centres on the main face (J3-13's extras).
- Zoom stays relative to the main face when frames shift.
- A CLI for the clip hand-off (`handoff::copy_to`), with a contract row.
- A real-burst ear-focus set for `faceeval` to measure the 0.35 threshold (needs your bursts; never your real media in tests).

### MIST: done (branch stream-MIST, 2026-11-30)
Mist, a Black Pro-Mist filter (process 4, ADR 0019 addendum "stream MIST"): CPU `develop::mist`, GPU in
`gldevelop.ts` (picture to a texture, seven grids, one filter pass), the Edit panel's Presence section,
`suggest-edit --params '{"mist":N}'`, the club style at Mist 40 with Pop 20. `cargo xtask check` and
`cargo xtask e2e --linux` pass (GPU vs Rust at Mist 60: 0.94 per channel with Mist against 2.47 without). Left:
- The owner's verdict on Mist 40 over a whole night (tuned on three frames: DSC01019, DSC01082, DSC01112).
- The macOS and Windows UI routes for the GPU parity step (Linux route run).
- Perhaps Mist through the subject mask (today the whole frame, as a real filter).

### PHONE: done (branch stream-PHONE, 2026-11-30)
The phone library (ADR 0024, docs/phone.md): a PWA served by the app over HTTPS on LAN addresses only, named
`<install-id>.shotseer.zackdesign.biz` through the DNS broker Worker (`services/dns-broker`), Let's Encrypt by DNS-01,
paired per phone with a QR code, read-only, sharing through `navigator.share` with files (2048 px default, full size,
watermarks on request). CLI `shotseer mobile status|on|off|pair|qr|revoke`. Left:
- **Owner, with a helper:** deploy the broker (its README: KV namespace, zone id, `CF_API_TOKEN` secret,
  `wrangler deploy`); then switch Phone on, pair the iPhone, Add to Home Screen, share to Instagram (Story, Post,
  Reel) and WhatsApp. Never tried on a real phone or against the real Let's Encrypt yet.
- Flags, stars and labels from the phone (`POST /api/mark`, `Scope::Write`, a tick when pairing).
- A Nexxara sign-in at broker registration (`proof`), for a released product (zone `nexxara.media`).
- Moving to a new computer keeps the install id but not the install key: a "move my phone name" path (export the
  key with the settings, or a broker re-bind signed by the old key).
- A Cloudflare Tunnel mode (`Reach::Tunnel`) for use away from home.

### CULLSLOW: slow shutter plus flash means the blur is intended (owner, 2026-11-30)
The first real night (Sony A7 V, 0.4 s, f/8, ISO 100, rear-curtain flash, light trails) showed the sharpness
check has no idea of intended motion blur: it reads only pixels, not shutter or flash, so a dance-floor night's best
frames land in Suggested rejects.
- **Read the style from EXIF.** Use exposure time, the flash fired, and the flash mode (rear curtain or slow sync where the maker notes say so). Per frame, and per burst or day when most frames share it.
- **When it's slow shutter with flash, judge only the flash-frozen subject.** Measure sharpness on the face or subject region (Vision faces, else the brightest skin-toned region the flash lit), never the whole frame. Trails and ghosting are not "soft".
- **Misfire becomes "flash didn't reach the subject".** Flag a frame only when the subject is dark or missing, and say so as its reason.
- **Proof:**
  - synthetic frames, a sharp face over smeared trails, kept;
  - the same frame without the frozen face, flagged with the right reason;
  - a `faceeval`-style set from the owner's night, judged by the owner, never committed (real media).
- **UI:** the day says once "Slow-shutter flash: judged on the flash-lit subject, not the trails", and a switch turns it off.

### AIEDIT2: the agent's editing, extras (stream AIEDIT shipped the CLI loop, apply in the library, subjects)
- `--auto` tuning on more real nights: a frame without faces takes its exposure from the median (DSC00941 got
  +2.5 EV where the approved grade used +1.1); `SUBJECT_TARGET` comes from four frames.
- A Lightroom radial gradient (`crs:CircularGradientBasedCorrections`) for the subject mask, mapped to uncropped
  coordinates; and Blacks/HSL read back from Lightroom's sidecars (both written, neither read).
- A stale suggestion's mask re-placed through the new geometry on request (today: refused, suggest again).
- A side-by-side before/after for the suggestion (today: Y toggles it over the photo) and a "Suggested edits"
  grid filter.
- Marking subjects from the plain loupe, not only in Edit.
- Suggestions over sync (they stay on the computer the agent ran on; applied edits travel).
- The macOS and Windows UI routes for the two new steps.

### C2-REST: tethering leftovers (stream C2's "Left")
- J7-02 network and firewall checklist.
- J7-03 Active-mode (PORT) detection, which needs a libunftp command hook.
- J7-12 End shoot plus a quit warning.
- J7-13 card import into tethered segments.
- J7-15 keep awake.
- J7-16 per-camera names.
- J7-17 Undo.
- J7-11 popover.
- Release USB when tether is off, and handle repeated open failures.
- J14-12 per-brand tether text.

### PLACES2: map extras (stream MAP's "Left")
- Countries as search places ("in Portugal"); streets and landmarks need more than GeoNames cities.
- Placing photos without GPS by dragging onto the map or from a GPX log.
- A tile UI test against a local tile server.
- Check a clip's `<clip>.xmp` place in Premiere and Bridge.
- Build `MapPoint`s lazily for very large libraries.

### FIND3: search leftovers (streams G and G2)
- J4-05 a filter bar on every grid.
- J4-04 offline tiles that open.
- J4-09 lenses from the Lightroom catalog.
- OCR on Linux: `ocrs` or Tesseract as a downloaded component, research notes in `src/ocr.rs`.
- A flat-file clip vector index once libraries reach thousands of clips.
- The rest of Wave 3's G list: breadcrumb, drop a folder, the tray case.
- J14-08 a Settings/Help pointer to the CLI.
- J14-13 counts in photos and clips, and "Sony card (S:)" in the import output.

### DEVELOP3: develop leftovers (streams D2, DUST2 and LC)
- Lightroom brush strokes (`Mask/Paint` Dabs) as chains of spots, once the token grammar is pinned down.
- Lightroom's per-spot opacity and feather.
- "Visualize spots" rings hand spots too.
- A live heal preview while dragging a source.
- Save frame through AVFoundation on macOS.
- TIFF and PNG exports, with a profile.
- Adobe RGB sources labelled correctly.
- The Tools panel's before image shows the edit.
- A warm-up of edited thumbnails for the whole library.
- Publish reports, rather than only logs, what a Lightroom edit couldn't carry.
- Lightroom titles from the catalog's XMP blob.

### TOOLS3: tools (needs D7–D9)
- Bump the clean-backdrop and focalcut pins.
- color-grade-ai's contract.
- Wrap `focalcut reel` (needs a song, a project folder and a CUDA GPU, so IsaacPC).
- SAM 3 subject clips end to end (gated weights).
- FCPXML for editors from Picked clips (the seam is in `share`).
- deflicker-runner as a tool (ADR 0021, later).
- clean-backdrop's live shader preview after CORE item 4 (deprioritised).

### LIVEPUB2: live publish extras (needs D12; LIVEPUB merged, picks only)
- Map a tether segment to a Nexxara collection.
- Unpublish a photo (an API route on Nexxara, on a local branch until you approve a push).
- Try it against the real Nexxara once production is deployed: a real camera or phone, picks during a shoot.

### FLAKE: one unexplained UI test failure
- Stream LIVEPUB saw one Linux UI run fail at the very first step: WebKit drew no frames at all, before any app code
  ran, and the rerun passed. It was put down to the container stalling but not proven. If it happens again, find the
  cause (Xvfb/WebKitGTK start-up and the software GL sink) rather than retrying.
- Stream MIST (2026-11-30) saw a second one: `find_a_clip_by_whats_in_it` timed out with the clip player's
  `currentTime` stuck at 0 (ALSA found no sound card just before); the next full run passed. Unproven, as above.

## 4. Running a stream

1. **Worktree:** `git worktree add -b stream-<NAME> ../shotseer-wt/<NAME> main`.
2. **Build env:** `CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 SHOTSEER_KEEP_BUILDS=1 CARGO_TARGET_DIR=$PWD/target`.
3. **Gate:** `cargo xtask check` and `cargo xtask e2e --linux`.
   - The UI test takes a lock, so only one runs at a time. Never stop OrbStack.
   - Repeat new UI steps with `SHOTSEER_E2E_REPEAT=step:n`.
4. **Rules:**
   - Fix flaky tests at the root, never by retrying or ignoring them.
   - No Local Network prompts and no leftover windows.
   - Use the latest crate versions, and degrade gracefully where an OS can't do something.
   - Every CLI command gets `--json` and a contract row.
5. **Merge:** `git merge --no-ff`, then `cargo xtask gen`, then check plus the Linux UI test on main.
6. **Clean up:** remove the worktree, the branch, and the Docker volume `shotseer-e2e-target-<FNV-1a of the worktree path>`.
7. **Record it:** add a row to the progress table in 2026-11-ui-fixes.md.
