# Plan: fix everything from the UI review (2026-11-26)

> **Status: reviewed and revised (v2).** v1 was reviewed against the code by an independent agent; its 12
> problems are resolved below (ownership of Loupe and `state.svelte.ts`, R7 moved, all bugs first, R5's fix corrected,
> R20's data decision, real WebDriver input, serial UI tests, ADRs). **Start with [Handoff](#handoff) at the end.**

Sources: [UI review](../research/ui-review-2026-11-26.md) (bugs R1–R21, "Big UX improvements", "Polish") and the
shared answers in [ui-decisions.md](ui-decisions.md) (read it before writing any code; it settles the data model,
selection, keys and vocabulary). Line numbers in the review are stale: find the code again.

Goal: all 21 bugs fixed and proven by tests, every improvement and polish item done or explicitly deferred
(listed at the end with reasons), no regressions.

## Rules for every stream

- CLAUDE.md applies (generated bindings via tauri-specta, shortcuts only in `lib/keys.ts`, develop maths in both
  `src/develop.rs` and `gldevelop.ts`, Windows and macOS equal, ADR 0001).
- **File ownership**: a stream edits only the files listed for it. "Named hunk" = one small, described change in a
  file another stream owns; keep it tiny and say so in the report.
- **Every bug fix has a test that fails before the fix.** Rust tests for logic in Rust; UI test steps for
  interaction bugs, using real WebDriver input (see Wave 0). If something can't be automated (e.g. macOS clicks),
  write the manual check into the report and Wave 5's list.
- **UI tests run one at a time** (`cargo xtask e2e` takes a lock; Wave 0): on the owner's Mac (`cargo xtask e2e`,
  macOS route; leave the Mac unlocked and alone), in OrbStack (`cargo xtask e2e --linux`) or on the Windows PC (WSL +
  Windows app). Mark any route you couldn't run "not run".
- Copy: each stream applies the vocabulary in ui-decisions.md to the text in its own files; Stream G sweeps the rest.
- Each stream: its own git worktree from current main → `cargo xtask check` green → its tests green → short report.
  After each wave: merge into main in the stated order, `cargo xtask gen`, `cargo xtask shortcuts`, full check, UI test.

## Wave 0: prerequisites (one stream, T)

Owns: `e2e/tests/ui.rs`, `xtask/src/main.rs` (e2e lock only), `src/cull.rs` + `app/src/cull.rs` (test hook only),
`app/frontend/package.json` (axe-core devDependency), `docs/adr/0010-*`, `docs/adr/0011-*`, ADR index.

1. **Split `ui.rs`** into named step functions (first run, import, library, day, loupe, develop, video, tidy, …)
   sharing one session, so later streams add steps without editing the same lines.
2. **Real input helpers** using WebDriver actions (fantoccini key/pointer actions, element `send_keys`): `press(key)`,
   `press_on(selector, key)`, `click(selector)`, `double_click`, `drag(slider)`. Today's keys are synthetic
   `document.dispatchEvent` events: untrusted, targeted at `document`, so they can't reproduce R10/R11/R12.
3. **One UI test at a time**: a lock file in xtask around e2e (fixed `%TEMP%\siftshot-e2e`, port 4444 and the
   substituted card drive can't be shared).
4. **Test hooks**: `SIFTSHOT_TEST_CULL_DELAY_MS` (slows analysis so R9 is reproducible), and a test-only tether config
   (FTP on a fixed port with a known password) for Wave 1's tether steps.
5. **axe-core** as a frontend devDependency, injected from `node_modules` by the UI test (works offline).
6. **ADRs**: 0010 marks and selection model, 0011 keyboard map and where it departs from Lightroom (both drafted in
   this commit; T finalises them if the code disagrees).

Done when: the existing UI test passes on the new helpers, and a deliberately broken R11 (slider focus) is caught by a
real-input step.

## Wave 1: all 21 bugs

### 1a (parallel)

**Stream A1: marks, cull and the day view's data** (R5, R6, R7 front end, R9, R15, R16, R18, R19, R20, R21)
Owns: `views/DayView.svelte`, `views/MonthView.svelte`, `views/SearchView.svelte`, `components/Loupe.svelte`
(marks display + `flushSave`/`exportThis` only), `lib/state.svelte.ts` sections `view`/`navigate`/`loadDay`/
`dayCache`/`refreshLibraries`/`onTetherBatch`, new `lib/marks.svelte.ts`, `App.svelte` (the scroll-to-top effect only),
`src/browse.rs` (`shots_in` marks), `app/src/library.rs`, `app/src/cull.rs`, `src/cull.rs` (lookup/measure split).
- Marks on `Shot` from `shots_in` (decision D2); pending-overlay store; cull replies carry verdicts only, so reply
  merging is just a stale-day guard (R21). Month/search loupe can mark (R18). Clips can be rated (R19: marks no longer
  need a cull entry; video player keys handled in A2).
- R9: `cull::Cache` lookup of cached signals, measure misses **outside** the lock, store after; cancellation token
  per day checked inside the rayon loop; marks never wait on analysis.
- R7 (front end): `onTetherBatch` keeps `app.view`; DayView effect depends on a derived `day.path`; on a batch,
  reload `libraryDay`, merge shots by id, re-run `cull_day` (cheap on cached signals) and merge verdicts; scroll only
  if the user was at the bottom (keep them there). App.svelte's scroll effect keys on the path, not the object.
- R6/R20 (decision D3): Picks/Rejects/Unflagged/Rated filters use user marks only; automatic verdicts are chips plus
  a "Suggested rejects" filter, never dim or count as Rejects. "Skip" disappears.
- R15: `{#key day.path}` for DayView (resets filter, bursts, selection). R16: last good library list kept with an
  "unreachable" state; failed day loads never cached; sequence guards on `libraryDays`/`loadDay`.
- R5: `flushSave()` returns its promise; `exportThis` (key and button) commits the crop and awaits it. Do **not**
  put export on the ordered writer.
- Per-mark cost: no `cull = {...cull}` copies; `collapsed` passed as its own prop (precondition for scale work).
Tests: Rust (lookup/measure split, cancellation, marks in `shots_in`); UI (real input): mark during slow analysis
(R9), rate a clip (R19), mark from month view (R18), Picks filter count = P flags (R6), "Soft" frame not dimmed and U
works (R20), Export right after a slider drag exports the change (R5, pixel check), next day opens with filters reset
(R15), tether batch keeps scroll and marks (R7, via the test tether config).

**Stream B1: import you can trust** (R1–R4)
Owns: `views/ImportView.svelte`, `components/Inspector.svelte`, `components/StreamPreset.svelte`,
`components/ConfirmDialog.svelte`, `lib/state.svelte.ts` import section (`openImport`…`onImportDone`),
`app/src/import.rs`, `src/plan.rs`, `src/browse.rs` (import statuses only; A1 owns `shots_in`).
- R1 "safe to format" only when every shot is imported/duplicate and backups are clean; R4 a done verdict line;
  R2 failed files listed, grouped "Not copied" / "Copied, backup failed", with reasons, Copy list and Save log;
  R3 stop after repeated errors of one cause and say what happened ("The card was removed after 412 of 2,000…",
  "The photos drive is full").
Tests: Rust: error classifier by `io::ErrorKind`; removing the source folder mid-`execute` stops cleanly with the
right counts; verdict computation for stream-off/companion/unticked/backup-failed cases. UI: done verdict text.

**Stream C1: tether bar truth** (R8, R17)
Owns: `components/TetherBar.svelte`, `components/SegmentName.svelte`, `App.svelte` (the tether bar mount condition
only), `app/src/tether.rs`, `src/tether.rs` + `src/tether/usb.rs` (status reporting only), `app/src/events.rs`
(new tether events).
- R8: SegmentName doesn't reset while a field is focused or dirty; keyed on `segment.number`.
- R17 (decision D6): status `Off / Waiting for camera / Connected (address or USB model) / Last shot N s ago /
  Login refused / Locked / Failed: reason`, from a libunftp `PresenceListener` + failed-login detection + USB status;
  the bar shows whenever tethering is switched on, red with "Open Settings" on failure; `Batch` gains the received
  paths and a per-segment count.
Tests: tether integration tests for refused/locked/connected events; UI: segment name survives a batch; bar shows
"Waiting for camera" and then "Connected".
- **Done on main (d73b1a7), found on the Mac:** Host Name never a VPN/tunnel (`tether::local_ips` lists every
  address with its adapter name: C2's address list should use it); silent uploads fail after 30 s (`STALL`);
  siftshot binds the port itself (`tether::bind`/`serve_bound`, errors with the OS's reason); the lockout is
  `Auth::check` (siftshot's own, so C1's "Login refused / Locked" status can read it directly).

### 1b (after 1a merged)

**Stream A2: selection, focus and keys** (R10–R14, plus key decisions D4/D5)
Owns: `components/Tile.svelte`, `components/Grid.svelte`, `App.svelte` (key dispatch, focus), `lib/keys.ts`,
`lib/undo.ts`, new `lib/selection.svelte.ts`, `components/Loupe.svelte` (focus/keys), `components/ShortcutsSheet.svelte`,
`components/VideoPlayer.svelte` (keys), `views/ImportView.svelte` (its Tile call and X key: named hunk),
`components/SettingsSheet.svelte` (the "shortcuts need a modifier" switch: named hunk), `src/config.rs` + `app/src/settings.rs` (that setting).
- Selection model (D1): click selects (Ctrl/⌘-click, Shift-click), double-click/Enter opens, roving tabindex, the
  loupe's photo = selection focus; marks apply to the selection; selection survives filtering (R14); macOS works
  without DOM focus (R13).
- R10: opening the loupe moves focus into it and makes `#main` `inert`; Space = zoom in the loupe when not tethered.
- R11: only text inputs block shortcuts; a focused slider keeps arrows/Home/End/PageUp/PageDown, everything else
  dispatches; blur on pointerup.
- R12: Tab is never a shortcut (panels move to F7/F8, D4).
- Keys (D4/D5): Backspace no longer Back; E = loupe, D = develop; Esc priority; the overlay doesn't steal Esc from
  dialogs; video player uses Shift+digits; Home/End; Ctrl/⌘+A; WCAG 2.1.4 switch.
- Tile gains `reason` (for B2) and `oncontextmenu` (for G) props.
Tests (real input): click a tile then P (R13), filtered flagging keeps a selection (R14), Space/Enter in the loupe
(R10), drag a slider then `\` and Esc (R11), Tab leaves the grid (R12), Shift-click range + P.

## Wave 2: improvements (parallel)

**Stream B2: import improvements** (owns B1's files + `app/src/tray.rs` labels)
Photos/clips counts everywhere; "Sony card (S:)" (`browse.rs` `card_info`); space check from the ticked selection;
cancel confirmation, "Stopping after this file…", cancelled verdict; MB/s, time left, stall warning; reason chip on
dimmed tiles (Tile's `reason` prop); confirm sheet lists target day folders and blank video names; card A's result
kept when card B goes in; "Show in library" as the primary done action; `request_user_attention` (taskbar flash /
Dock bounce) when an import ends unfocused (D8); backup-per-stream hint on first run; no "Settings saved" toast at
import start; import preview sequence guard.

**Stream C2: tethering setup and live feedback** (owns C1's files + the tether section of `SettingsSheet.svelte`,
`components/Toast.svelte` position only)
Every IPv4 address with adapter names (last camera address marked); editable port and user; password generated on
tick with Copy/New; "waiting for login…" test line; per-brand FTP steps (Sony, Nikon, Canon, Fujifilm: short static
text, D9); toasts above the bar; pause control; count per segment; segment start flash + "Segment 03 started";
"No segments" → "Back to day folder"; USB: release cameras when switched off, keep the bar when FTP fails but USB
works, report repeated open failures.

**Stream D: develop and export** (owns `components/DevelopPanel.svelte`, `components/CropOverlay.svelte`,
`components/Zoom.svelte`, new `components/ExportSheet.svelte`, `components/Loupe.svelte` develop/crop/export parts,
`lib/undo.ts` (after A2), `app/src/develop.rs`, `src/develop.rs` export options)
Export sheet (size presets incl. long-edge 2048/full, quality, destination, remember last; export picks or the
selection, with `ExportProgressEvent`); sliders: full-width layout, typed values, centre-zero tracks, Shift fine /
Alt coarse, grey at zero, one undo step per drag, redo (Ctrl+Y / ⇧⌘Z); Auto straighten button (command exists);
±45° everywhere; crop X swap, 2:3 5:4 5:7 + custom, arrow nudge; Reset with an undo toast; note that ARW edits use
the camera's embedded JPEG and show the export pixel size; copy dialog with checkboxes, paste to the selection.
Tests: UI: export sheet sizes produce the right pixel dimensions; drag = one undo step; redo.

**Stream H: thumbnails and search ordering** (owns `app/src/thumbs.rs`, `views/SearchView.svelte` catch guard)
Newest-first queue with large sizes prioritised, a cap and cancellation; skip loupe prefetch on key repeat (hint for
E); search error guarded by query. Tests: Rust queue ordering/cancel.

Merge order: B2, C2, H, then D.

## Wave 3 (parallel)

**Stream E: culling tools** (owns `components/Loupe.svelte` viewer parts, new `components/Compare.svelte`, Tile's
suggestion mark markup, `app/src/cull.rs` taste/suggestion logic, `src/cull.rs` suggestion rule, DayView toolbar
(named hunk))
Suggestions only for burst bests / the top share, shown as a hollow dot "Suggested" (not ★); compare view (C) for the
selection or a burst, synced zoom; burst frames in the loupe filmstrip and "reject the rest of this burst"; zoom and
position persist across frames with prefetch; marks and reject dimming in the filmstrip; verdict chips and reasons in
the loupe; progress line "412 left · 180 picks · 90 rejects"; visible auto-advance that stops at the end ("Day
done"); filmstrip windowed to ±100 frames; "Show latest" (the loupe follows new tethered arrivals; with F = a client
view).
Tests: Rust suggestion rule; UI: compare, burst reject, Show latest.

**Stream G: navigation, platform and copy** (owns `components/Sidebar.svelte`, `components/DateTree.svelte`,
`components/Titlebar.svelte`, `views/LibraryView.svelte`, `views/SyncView.svelte`, `views/TidyView.svelte`,
`app/src/platform/*.rs`, `app/src/tray.rs`, new `components/ContextMenu.svelte`, `lib/format.ts`, `lib/state.svelte.ts`
history section, context-menu wiring in DayView/MonthView/SearchView (named hunks))
Day number in the tree; breadcrumb Photos › Month › Day; month headings on the library home and a keyboard-reachable
month view; tethered camera under Devices; menus generated from the shortcut table on both platforms (D5: `cargo xtask
shortcuts` also emits `app/src/keymap.json` that `macos.rs` and `Titlebar.svelte` read) with Windows at Mac parity
(Ctrl+O, Edit ▸ Undo, Exit, Go menu); right-click menu on tiles; drop a folder on the window; search box opens
Components when AI is missing; Sync label states; one "Tidy old imports (N)" item; folder names not paths in the
sidebar; Back/Forward include the loupe; copy sweep (raw errors get a sentence and a next step; undo toast wording;
Show in File Explorer / Finder; one day-name format; tidy summary; "open Sync"; first-run text; tray case per
platform; one name for Updates & components).
Tests: UI breadcrumb and context menu; a Rust/xtask test that menu accelerators match the table.

## Wave 4 (parallel)

**Stream F: visual system and accessibility** (owns `styles/global.css`, `components/Toast.svelte`,
`components/KeyHints.svelte`, CSS in all components, Tile markup for accessibility)
Colour roles and tokens (D7); light-theme contrast, `--faint`, `--control-border`, opaque focus; tile overlay redesign
(label as a bottom strip, format badges only when not the day's usual kind, stars apart, `--step--2` minimum, distinct
selection/pick/focus rings); tile accessibility (no nested interactive controls: siblings; `aria-label` "DSC09811,
3 stars, Yellow label, Soft, burst of 5"); toasts: always-present live region, `role=alert` for errors, pause on
hover/focus, action toasts persist, F6 focuses; import progressbar role + polite announcements; 24px targets; stage
tokens for loupe/develop; day toolbar doesn't wrap; one scroller in sheets; radii 3/6/10; surround greys; the kbd chip
on the amber button.
Tests: contrast check over token pairs (node script in `cargo xtask check`); axe-core on the main views in the UI test.

**Stream H2: scale** (owns `components/Grid.svelte`, the DayView render loop (named hunk), the 3,000-shot fixture)
Measure first: 3,000-shot synthetic day (`examples/fixture_card.rs`), time "day interactive" and a held Shift+P
across 50 frames with `performance.now()` in the page. Then `content-visibility: auto` per section. Only if the
targets (< 1 s to interactive, < 16 ms per mark) still fail, write an ADR and virtualise the justified grid (keeping
arrow keys, roving tabindex and the UI test's tile lookups working).

## Wave 5: verification

1. UI test green with every bug step; each R1–R21 ticked with the test that proves it.
2. Four focused re-reviews (keyboard/focus, tethering, import, visual/a11y) on fresh screenshots that include the
   tether bar, segments, stars/labels, the export sheet, compare and the light theme.
3. macOS: build and run on the Mac (owner's machine; see CLAUDE.local.md there): ⌘ shortcuts, menus, click-to-select,
   Finder wording, ⌘Z reaching the app; plus the Mac review's list: ⌘Q mid-import, Edit ▸ Undo by mouse, no in-window
   menus, `&` in menu labels, card label, the first Removable Volumes prompt, `./build-mac.sh` on a second Mac (prompts kept across a rebuild).
4. CLAUDE.md, CHANGELOG, ROADMAP, `site/shortcuts.html` updated.

## Mac review additions (2026-11-27)

Source: [Mac review](../research/mac-review-2026-11-27.md) (M1–M32). The owner wants the Mac at full parity with
Windows in everything, and better where Apple Silicon allows; UI tests run on the Mac too (Wave 0's macOS route).
Each item joins the stream that owns its files:

- **B1**: M3 (⌘Q / logout mid-import finishes the file: handle `ExitRequested`), M5 (failed eject: "Eject it in
  Finder", name the process holding it). **B2**: M10 (card label "Sony card (Untitled)" not a mount path), M15
  (Photos / Image Capture auto-open tip).
- **C2**: M17 (USB tethering asks before opening cameras; skip iPhones/iPads).
- **A2**: M8 keys (⌘Z/⇧⌘Z reach the app's undo), M23 (on the Mac "mod" = ⌘ only; Ctrl-click = context menu, so
  D1's toggle is ⌘-click on the Mac), M24 (Lightroom Mac keys ⌘S, ⌘R, ⌘D, ⇧⌘R; ADR 0011 records the ⌘[ ⌘] choice).
- **G**: M2 (no in-window menu bar on the Mac), M4 (`&` in menu labels), M8 menu (Edit ▸ Undo/Redo call the app),
  M9 (Photo, View, Go menus from the key table), M11 (Mac words: menu bar, Show in Finder), M21 (Help menu),
  M22 (HIG menu details), M25 (Open With ▸ / Edit in), M30 (window state), M31 (context menus; no WebKit default
  menu in release builds).
- **F**: M12 (sidebar vibrancy or remove the setting), M32 (system font on the Mac).

**Stream MAC: Mac parity and Apple Silicon** (Wave 2, parallel; owns `app/src/platform/macos.rs` non-menu parts,
`app/Info.plist`, `app/tauri.macos.conf.json`, the macOS branch of `xtask package`, new `src/apple/` bindings,
`src/media.rs`/`src/preview.rs` HEIF route (named hunks), `src/components.rs` macOS branches)
M1/M27 signing pipeline (notarised later; until then users build their own with `./build-mac.sh`) (hardened runtime, entitlements, notarise + staple in `xtask
package` when the identity exists; "Apple silicon, macOS 14+" on the DMG and site), M16 privacy strings and
denial detection, M13/M19 SMAppService login item and an uninstall story, M14 accessory policy while hidden,
M18 Time Machine exclusion for components and caches, M6 HEIF through ImageIO (and a fix on Windows: WIC or
degrade with a clear message), M20 Finder Quick Action / Service "Open in Siftshot", M29 Dock menu, M28 a separate
Settings window (if time). Apple Silicon (each behind a measurement in docs/research and an ADR when it replaces
a route): native 4:2:2 HEVC playback in WKWebView, VideoToolbox clip thumbnails, MLX tuning. Faces are Stream V.

**Stream V: vision, culling, best shot** (started alongside Wave 0; owns `src/faces/*`, `src/ml/taste.rs`,
`src/picks.rs`, the face entries of `src/components.rs`, `docs/research/faces.md` and `taste/`)
Apple Vision face engine (M7) compared against the ONNX models, Vision aesthetics / feature print as best-shot
signals, looking down vs blinking, taste retraining and a learned pick share, an evaluation harness on public
datasets (Photo Triage, closed-eyes) now and the owner's shoots later. UI needs go to E/A1 as notes.

## Best-in-class additions (2026-11-27)

Source: [best-in-class study](../research/best-in-class-2026-11-27.md) (24 gaps, 22 measurable targets). Targets live in
`docs/research/perf/budgets.toml` once PERF lands; every speed/memory change reports a PERF before/after.

- **Stream PERF** (now, alongside Wave 0): `examples/{perfcard,ingest,cullbench,searchbench}.rs`, `app/src/perf.rs`,
  `lib/perf.ts`, `docs/research/perf/`, `cargo xtask perf [--check]` (named hunk in xtask), marks per view (named hunks).
- **Stream PIPE** (Wave 3, after H and B2): streamed card scan, fixed thumbnail sizes + embedded JPEG straight to the
  loupe, content-keyed LRU disk cache + in-memory image cache, analysis during import, cull cache in SQLite, decoder
  comparison, hardware video frames on Windows.
- **Stream LIB** (Wave 4, after G and A1): free-text search (SigLIP 2 text encoder) and find similar, smart
  collections, keywords/IPTC to XMP, library-wide near-duplicates, offline-drive browsing, people (after V).
- Added to existing streams: **B2** true re-read verification + parallel dual-destination copy; **E** face close-ups
  and culling on the card; **V** DirectML faces on Windows, per-face data for E; **MAC** DiskArbitration card
  watcher; **H** thumbnail cache size cap if PIPE slips.
- Other parallel streams started 2026-11-27: **DUST** (dust removal, efficient), **EVAL** (dust evaluation on real
  photos + auto-horizon review), **LENS** (lens detection and profiles), **OSS** (project conventions; no code of
  conduct by the owner's choice). Policy on every OS: prefer latest, degrade gracefully (ADR 0001/0003).

## Jobs review additions (2026-11-27)

Source: [user jobs review](../research/jobs/README.md): 14 jobs, 243 findings (J1-01…J14-13). The owner's bar: the UI
stands on its own and satisfies every job. **Data-safety findings come before any polish.** New streams, started now:

- **SAFE-CARD** (B2 folded in; owns B1/B2's files + `src/card.rs` scan): J2-01…J2-19, J11-10: card identity by volume
  id (not mount path), removal and reinsertion handled, the verdict covers every file on the card (unknown types,
  proxies, LRF listed) and is graded by copies and verification, shown before and after; drive checks before
  importing (unplugged library, per-disk space); Import returns after a done import; Eject in the window; import
  progress in the sidebar; Last import; then B2's list.
  Done on stream-SAFECARD: J2-01…J2-10, J2-12…J2-16, J2-18, J2-19, J11-10 (listed in the verdict); B2's counts,
  label, ticked-selection space check, cancel confirmation, speed/time left/stall, reason chips, confirm sheet days,
  Show in library, D8 attention, backup hint, M15 tip. Left: a real "Last import" view across days (J2-11 has
  per-day links and the sidebar row; needs LIB collections), new-count pills on every card row (J2-07), reasons
  linking to filters (J2-05), proxies as an import option (J11-10), segments at import / renaming ADR (J2-17 has
  the hint), G7 true re-read verification, G8 parallel backup.
- **SAFE-DATA** (owns `src/sync.rs`, `app/src/sync.rs`, `src/tidy*`/`app/src/tidy.rs`, `src/xmp`, `src/lightroom.rs`,
  `src/segments.rs` rename, `app/src/library.rs` rename command; UI as named hunks in SyncView/TidyView, which G owns
  later): J8, J9, J10-01…03, J6, J5-02.
- **ONBOARD** (owns the first-run mode of `SettingsSheet.svelte`, `ComponentsSheet.svelte`, `src/components.rs`
  download robustness, `app/src/update*.rs`, logging/crash handling, the default paths): J1, J12, J11-04.
- **CLI** (after SAFE-DATA): J14.
- Existing streams take the rest (see the jobs README's mapping): A2 (told: J3-05, J3-08, J11-03, J13 grid/keys),
  H (told: J4-03), C2 (J7, live-applied credentials first), D (J5, the export crop size bug first), E (J3, J11 handoff),
  F (J13, empty states), G (J4, J10 entry points, J12 naming/Help), LIB UI and PEOPLE (J4, J10).

## Rust quality: codegen, macros and maturity (2026-11-28, stream RUSTQ; next free slot)

Every merge today conflicted in the same hand-kept lists. Order of preference (what experienced Rust
projects do): functions → generics/traits → derives from well-known crates → our own `macro_rules!` for
real repetition → own proc macros only as a last resort (compile time, IDE and debugging cost). No
link-time registration (`inventory`/`linkme`): fragile and not portable. Generated, checked files only
where another language needs the output.

| Item | Today | Change |
|---|---|---|
| App commands | one long `collect_commands!` list in `app/src/main.rs` every stream edits | per-module `macro_rules!` command lists joined in one line; a test that every `#[tauri::command]` is registered |
| UI test steps | `step!`/`xfail!` lines appended at one spot in `e2e/tests/ui.rs` | per-area step lists in separate files, joined explicitly in order |
| Settings | field + default + form + bindings type in four places | serde `#[serde(default)]` + `specta::Type` derives; form metadata from one table |
| Per-photo stores | listed by hand in each mover | a `PhotoStore` trait every store implements (stream MOVE), test that none is unregistered |
| Hooks, JSON maps | repeated `OnceLock` hook/setter pairs (`xmp::on_failed`, `on_held`…), per-store `load_map`/`save_map` | generic `Hook<F>` and `JsonStore<T>`; then remove the globals in favour of a passed context |
| Generated files | `bindings.ts`, completions, notices conflict on every merge | `.gitattributes` merge driver + `cargo xtask gen` after merge, verified by `check` |
| CLAUDE.md tables | module table and test hooks by hand | generated from module docs / a hooks list, checked by `check` |

Maturity items (audit, then fix the highest-value ones):
1. **Types hold the rules**: `RelPath` newtype for library-relative paths (MOVE starts it); enums/option
   structs instead of `bool` parameters (`xmp::write_through(photo, force, ai_tags, people)`); parse, don't validate.
2. **Errors**: `thiserror` types in the library, `anyhow` + context at the app/CLI edge; clippy `unwrap_used`/`expect_used` outside tests.
3. **No hidden global state**: statics with mutable state replaced by a context passed in (testability).
4. **`unsafe`**: every block with `// SAFETY:`; `unsafe_op_in_unsafe_fn`; Miri where it can run.
5. **Tests beyond examples**: proptest round trips (edits ↔ XMP, rel paths); `cargo-fuzz` targets for XMP, the ONNX protobuf reader, EXIF and sync request bodies (untrusted bytes); `insta` snapshots for structured output.
6. **`tracing`** instead of `eprintln!` logs: spans and levels, feeding the Windows log and Report a Problem (ONBOARD).
7. **`[workspace.lints]`**: one lint policy (selected pedantic, `missing_docs` on public items).
8. **Compile time**: `cargo build --timings`; split the `siftshot` crate along its module seams (media/ml/xmp/sync/people…), heavy deps behind features. Target dirs reached 15–40 GB per worktree.
9. **Supply chain**: `cargo audit` beside `cargo deny`.
10. **Release profile and benches**: LTO/codegen-units/panic strategy measured; `divan` or `criterion` benches guarding the perf numbers.

**UI-swappable core (from docs/research/egui-readiness-2026-11-28.md; Rust is the single source of truth, TypeScript is
generated).** Not switching to egui now; these five moves keep it cheap later and pay off in the Tauri app today. They
run as stream CORE after the open UI waves merge (they touch `keys.ts`, `state.svelte.ts`, `DayView.svelte`):
1. Data tables in Rust (keymap, filters, verdict reasons, labels, settings form) → TS constants by `cargo xtask gen`,
   diffed by `check`; the same table drives Mac/Windows menus (today hand-typed in `platform/macos.rs`, ADR 0011's
   `keymap.json` was never built) and the shortcuts page.
2. `app-core` crate: a context instead of ~25 globals in `app/src`, one background-job type (6 hand-written copies), a
   per-file write queue, an event trait; `app/src` becomes thin command wrappers. Same work as items 3 and 8 above.
3. Domain logic out of TS and Tauri glue into Rust commands: import totals and "can't import" sentence, suggested-reject
   rule, a day's shot list (filters, bursts, sections), opened-path resolution, export folders, pick trimming.
4. One shader source: WGSL in the library → GLSL by naga at gen time; CPU renderer kept for export; `glparity` in `check`.
5. Behaviour tests against `app-core` (about half the UI steps); per-keystroke logic (selection, undo, mark rules, key
   matching) written in Rust first with generated vectors checking the TS copy in `check`; WASM only when an egui shell starts.

## LightCraft study additions (2026-11-28; docs/research/artcraft-lightcraft-2026-11-28.md)

ArtCraft's LightCraft/PhotoCraft/craft-libs are MIT OR Apache-2.0 like siftshot (three crates Apache-2.0 only): code
can be reused with attribution added to THIRD_PARTY_NOTICES by hand (git dependencies don't appear in `notices`
automatically if vendored). Decision: **no fork** (alpha ~62%, 390k lines, egui, no tether/sync/culling, no Lightroom
write-back); borrow crates pinned by git revision where they lead, and adopt their practices.
- **Now (MOVE):** every per-photo store write goes through `records::write_atomic` (edits.json, PER_PHOTO maps and
  hashes.tsv rename without fsync today: a power cut or pulled drive can empty them).
- **Develop process version** in `Edit`; the maths frozen per version in `develop.rs` and `gldevelop.ts`, so a retune
  never silently changes saved edits/exports (ADR 0001). Stream D or CORE.
- **Read Lightroom develop settings back** (basic tone, WB, crop) when siftshot has no edit; spec from `craft-crs` and
  their `docs/xmp-interop.md`. SAFE-DATA follow-up.
- **Sliders defined once in Rust** (id, range, default) → TS by `gen`; parity test with a pixel tolerance. CORE item 1.
- **UI:** Compare and Survey with before/after for choosing in a burst (E); slider behaviour (wheel inert until focused,
  double-click resets), histogram, one shared progress list for long jobs, typed errors the UI can branch on (F/G).
- **Hardening:** cargo-fuzz targets + crash corpus for sidecars, TIFF/ARW/DNG, MP4 and sync bodies; a lint forbidding
  `unwrap`/`panic`/`unsafe` outside allowed places; proptest for crop/WB/merge maths; tests that state why they skip;
  pinned-checksum sample raws. RUSTQ.
- **Large libraries:** read only a raw's preview byte ranges (their figure: 5.9 MB vs 59 MB over a share); in-memory
  indexes rebuilt at load; a bench history failing on a 20% regression. PERF.
- **Scope (ADR 0019, owner's choices):** build copy/paste + sync settings, step-back history (no named snapshots),
  manual stacks, map/GPS (GeoNames component), export extras, `siftshot lightroom import` (CLI/agent driven, JSON,
  dry-run), a complete JSON CLI instead of an MCP server, `lc:flag` handoff + "Open in Lightroom/LightCraft". Leave to
  the editor: HSL, colour grading, profiles, curves, masks, heal/clone beyond dust, NR/sharpen tools, virtual copies,
  snapshots, print/book, plugins, docking. Later: true raw develop via `craft-raw` once its camera colour is measured.

## Competitor additions: Aftershoot and Excire (2026-11-28)

Checked against their current releases (Aftershoot changelog to v2.25.0, Oct 2026, and its July 2026 roadmap;
Excire Search 2026 and Excire Foto 2027). Aftershoot is now a $45/month all-in-one: culling with cull to target,
per-person coverage and on-device face recognition, RAW editing, retouching and object removal, client delivery,
tethering in beta, and a free Lightroom alternative ("Photon") announced. Excire Search 2026 (Lightroom plug-in) has
prompt search including video, duplicates and near-duplicates including bursts, AI culling and focus checks; Excire
Foto 2027 adds search for text in images but publishes no changelog and may be slowing. Siftshot's edge: works before
the catalog (card, tether, folder), local with no account or subscription, explains every call, hands off as standard
XMP to Lightroom or LightCraft (ADR 0019), CLI for agents. Where a competitor already ships a feature, Siftshot's
version must beat it on that edge, not just match it.

**Stream E (culling), added:**
- **E-A1 Cull while shooting:** tethered frames are scored as they arrive; blinks, missed focus and closed eyes show
  in the tether bar while a reshoot is still possible. (Aftershoot's tethering is beta and doesn't cull live.)
- **E-A2 Coverage list:** name the people who must appear (from People, or a list pasted/typed per shoot); show who
  has no sharp, eyes-open keeper yet, live during tethering and after import, and from the CLI
  (`siftshot coverage --json`). Aftershoot shows per-person coverage after the cull; ours works during the shoot,
  from a list you set up beforehand, offline.
- **E-A3 Best face per person in group shots:** rank group frames by everyone sharp with eyes open, and for each person
  show the frame with their best face, so the editor knows where to swap from.
- **E-A4 Reasons for every call:** "eyes closed (2 of 5 faces)", "focus on the ear, not the eye"; with keep-about-N,
  list the close calls the cut-off dropped.
- **E-A5 Local culling profile:** learns from your picks, including picks read back from Lightroom; a file you can see,
  reset, move to another machine or share with a second shooter. No account.
- **E-A6 Match exposure and white balance across a set** (within the ADR 0019 basics; style stays with the editor).
- **E-A7 Multi-camera timeline:** line up bodies or a second shooter whose clocks disagree, from the same moment seen
  in both, so bursts and culling work across cameras.

**Stream G (search), added on top of LIB's backend (phrase search, similar, near-duplicates, keywords):**
- **G-X1 Text plus real filters in one query:** "sharp picks of Anna at the beach, 85mm, 2025" combining phrase search
  with person, mark, rating, lens, date, place and sharpness. Neither Excire nor Lightroom does this in one query.
- **G-X2 Fewer, better keywords:** suggested, accepted in bulk, mapped into the Lightroom keyword hierarchy, switchable
  per library; never hundreds of generic tags.
- **G-X3 Duplicates across drives, cards and libraries** (exact by BLAKE3, near by vectors); "show me" and "keep the
  best" only, never automatic deletion.
- **G-X4 Text in images:** OCR so race bibs, signs and name cards are searchable (event and sports work).
- **G-X5 Search clips** by phrase, from sampled frames.
- **G-X6 Aesthetic score as a separate hint** with a reason, never mixed with technical quality.

**People, added:** **P-X1** write face regions as MWG regions in the sidecar so Lightroom, LightCraft and digiKam
read the names; read them back. No age or gender filters.

**CLI, added:** `siftshot stats --json` (lenses, focal lengths, cameras, keep rate); `similar`, `coverage` and
`cull --json` documented as the agent route.

## Tools and publishing (2026-11-28, ADR 0021)

**Stream TOOLS:** the `describe --json` / `run --json` contract (spec in docs/, with a conformance test any tool can
run); tools as components; tool panel generated from the parameter schema; before/after in the loupe; run over a
selection with progress and cancel; outputs stacked with their original and the tool + parameters recorded;
`siftshot tools list|describe|run --json`. First tool: **clean-backdrop** (the owner's flagship: better than
anything on the market). In its own repo: add the contract, an Apple-silicon route (Core ML / MPS segmentation),
packaging that the components system can install; it stays usable standalone (CLI, web UI, skill). Then
**focalcut** (per-subject clips from event video, timelines of picked clips for Premiere/Resolve/FCP/Avid, recap
reels from picks) and **color-grade-ai** (match one clip to another or fix a clip as a .cube for the editor; view
LUT for log clips; no photo grading). deflicker-runner when finished.

**clean-backdrop speed (TOOLS follow-on, 2026-11-28; no Rust rewrite for now):**
1. **Measure first:** where the ~10 s per photo on the Mac goes (segmentation vs the maths vs decode/encode), at
   24 MP and 61 MP, cold and with the mask cached. Write it up in clean-backdrop's docs.
2. **Segmentation on the Apple GPU** if it dominates: birefnet-portrait through MLX (Python bindings, inside the tool,
   so the standalone CLI and web UI gain too), picked automatically on Apple silicon, CPU kept as fallback. Gate:
   masks within a stated tolerance of the CPU's, and the regression suite's outputs within that tolerance (the CPU
   route stays bit-identical to the reference).
3. **Live slider preview in Siftshot:** with the mask cached, shadow lift + frequency separation + blend as a shader in
   the develop renderer (WGSL, one source per the CORE plan), so dragging a slider updates instantly; the tool still
   does the full-resolution save. Parity test: shader preview vs the tool's `--preview` output within a stated
   tolerance on the regression images. The tool declares this in `describe` (a `live_preview` hint naming the shader
   recipe), so the contract stays the boundary.
A full Rust port is reconsidered only if clean-backdrop should ship built in with no install, Windows without NVIDIA
needs it fast (DirectML), or Python packaging causes support trouble; the regression images and settings are its test.

**Stream PUBLISH:** Publish to Nexxara: sign-in with a device token (keychain), choose company/event/edition, upload
picks or a selection through the presigned-URL and confirm endpoints with resume and per-file results, send capture
time, keywords, chosen people names, quality and faces so Nexxara skips re-analysis; `siftshot publish nexxara
--json`. Follow-on: live publish while tethering. Needs a small Nexxara API addition for the metadata.

**Tether source:** shutterdrop's receiver protocol (Bonjour `_shutterdrop._tcp`, `/health`, `/pair`, upload) inside
Siftshot next to FTP and USB, after C2. Tests use the existing no-Local-Network-prompt rules.

## Deferred (with reasons; added to ROADMAP)

- **Survey view (N)**: compare covers choosing within a burst; survey is a second layout to maintain.
- **Side-by-side before/after (Y)**: `\` covers the check; a split view needs a second render path.
- **Output sharpening on export**: would need the same filter in both develop implementations; quality first.
- **Filter keys** (Lightroom's Ctrl/⌘+L style): the filters are one click; revisit with real use.
- **OS notification plugin**: `request_user_attention` now; the plugin needs an AppUserModelID on Windows and a
  stable macOS signature (ADR if wanted).

## Handoff

For the agent executing this plan without the original conversation:

1. Read `CLAUDE.md`, this plan, [ui-decisions.md](ui-decisions.md), [the review](../research/ui-review-2026-11-26.md),
   ADRs 0010 and 0011, then the files your stream owns.
2. Work wave by wave; within a wave run the listed streams in parallel worktrees (`git worktree add`), each with this
   plan section as its brief. Merge in the stated order; resolve conflicts in named hunks; `cargo xtask gen` and
   `cargo xtask shortcuts` after merging; full `cargo xtask check`; then the UI test.
3. Environment: the UI test needs the owner's Windows PC (WSL2 + Windows app, see CLAUDE.md "Build and test"). On any
   other machine, run everything except `cargo xtask e2e`, and list the UI steps as not run. The Mac checks need the
   owner's Mac.
4. Never touch real media (CLAUDE.md). Test libraries go in a scratch folder via `SIFTSHOT_CONFIG`.
5. Commit each wave to main with a clear message. **Ask the owner before pushing** unless they have told you to push.
6. Keep a progress log at the bottom of this file (wave, stream, status, test that proves each R#).

## Progress log

| Wave | Stream | Status | Notes |
|---|---|---|---|
| 0 | T | done (branch wave0-T) | UI test split into named steps on one session, real input; routes: Windows (compiles, not run here), macOS (test bridge + CGEvent keys, passes), Linux in OrbStack (passes). R11 and R13 run as expected failures (`xfail!`) on macOS and Linux; with R11 fixed locally the step passes. Hooks `SIFTSHOT_TEST_CULL_DELAY_MS`, `SIFTSHOT_TEST_TETHER`, `SIFTSHOT_TEST_NETWORK`. ADR 0012. |
| 1a | B1 | done (branch wave1-B1) | R1/R4 `browse::verdict` (preview + done; tests `browse::verdict_tests::*`, UI `import_run` checks "Not safe to format: 1 photo not ticked."); R2 failures grouped Not copied / Copied, backup failed with reasons, Copy list, Save log (`save_import_log`); R3 `plan::cause_of` by `io::ErrorKind` + stop rule (`plan::stop_tests::causes_by_error_kind`, `stops_after_repeated_errors_of_one_cause`, `card_removed_mid_import_stops_cleanly_with_the_right_counts`, `backup_drive_unplugged_stops_and_is_never_recreated`); M3 `ExitRequested` + `RunEvent::Exit` → `Progress::stop_for_exit` (`quitting_mid_import_finishes_the_current_file_and_leaves_no_part_file`, `quitting_abandons_a_long_file_cleanly`; manual ⌘Q/logout check stays in Wave 5); M5 DiskArbitration eject naming the holder (`apple::tests::eject_names_the_app_holding_the_card_then_ejects`, `import::tests::*`). macOS UI route not run (coordinator). |
| 1a | A1 | done (branch wave1-A1) | Marks on `Shot` (`browse::shots_in`, `fill_marks`; search too), `lib/marks.svelte.ts`, cull replies verdicts only (`suggested`), `cull::measure_day` (lookup and store under the lock, measure outside it, per-day cancel: `cull_cancel`), filters from your marks only, DayView keyed per day, unreachable library/day errors. Proved (Rust): `measure_day_measures_outside_the_cache_lock`, `measure_day_stops_when_cancelled_and_keeps_what_it_measured`, `shots_in_carries_marks`, `unreachable_libraries_and_days_are_errors`. Proved (UI, Linux route; each fails on c207d89): R5 `export_right_after_a_drag` (pixel check), R6 `picks_filter_counts_flags_only`, R7/R21 `tether_batch_keeps_scroll_and_marks`, R9 `mark_during_slow_analysis` (`SIFTSHOT_TEST_CULL_DELAY_MS=2500`), R15 `next_day_resets_filter`, R16 `unreadable_day_is_not_cached`, R18 `mark_from_month_view`, R19 `rate_a_clip` (grid; the player's digits are A2), R20 `automatic_verdict_is_not_a_reject`. macOS and Windows routes not run. |
| 1b | A2 | done (branch wave1-A2) | Selection as state (`lib/selection.svelte.ts`, keyed by `Shot.thumb`), grid = listbox of options with roving tabindex, marks on the whole selection as one undo step (toast + Undo), redo, P/X set (U clears; repeat ignored), video keys in the table (digits rate clips; no digit seeking), single-key switch (WCAG 2.1.4), key matching per layout (`scripts/keys-test.mjs` in `check`). Proved (UI, Linux route; each fails on 6065635 or, for J3-08, on the pre-fix frontend): R10 `loupe_space_and_enter`, R11 `slider_focus_keeps_shortcuts` (+Esc; mark removed), R12 `tab_leaves_the_grid`, R13 `click_selects_then_p` (mark removed), R14 `filtered_flagging_keeps_selection`, D1 `shift_click_range_then_p` (Mod-click, one undo, redo M8), `select_all_and_none` (M24 Mod+D), D4 `lightroom_view_keys` (Home/End, Backspace, E/D/G, F7), `esc_order_and_single_key_switch`, R19 player `video_digits_rate_the_clip`, J3-05/J3-08 `pick_sets_never_toggles`; Rust `config::tests::single_key_shortcuts_default_on_and_round_trip`. macOS and Windows routes not run (Mac locked): ⌘-click toggle, Control-click = context menu, ⌘Z/⇧⌘Z reaching the page before the menu, ⌥P with single keys off, click without DOM focus (R13 by design) need the macOS route. A held key (auto-repeat) can't be produced by WebDriver: manual check. |
| 4 | LIB | backend done (branch stream-LIB); UI wiring left to G/A1 | Phrase search: SigLIP 2 text encoder on MLX and ONNX + own Gemma BPE tokenizer, cosine vs PyTorch 0.999998 (MLX) / 0.999999 (ONNX), MLX↔ONNX image 0.999999 (`tests/text_parity.rs`, needs models). T14: streamed `vectors.f16` + top-k heap, 50k tag search p95 6.4 s → 28 ms, +170 MB → +2 MB (`searchbench`, both routes). Find similar, near-duplicates (`ml::dupes`), catalog + offline browsing (`catalog`), smart collections (`collections`, `People` hook for PEOPLE), keywords/IPTC to XMP (`xmp::tests` against the Lightroom fixture). CLI: search, similar [--duplicates], collections, catalog [--offline], keywords, components --only. `CollectionsView.svelte` (not yet reachable: Sidebar/state hunks for G/A1). Linux UI: all pass but R11/R13 xfails. |
| 1a | C1 | done (branch wave1-C1) | R8: UI step `tether_bar` (name typed in the bar survives a batch; failed before the fix with the field wiped). R17/D6: `tether::status::Tracker` (unit tests), FTP events `logins_and_logouts_are_reported_with_the_camera_address`, `refused_logins_and_lockouts_are_reported`, `a_stalled_upload_is_reported`, `a_port_in_use_is_reported_with_the_os_reason` (src/tether/tests.rs), USB `usb_status_drives_the_tether_bar` (fake camera), Batch paths + count in `segments_split_a_tethered_day`; UI step: Waiting (with address) → Login refused (red, Open Settings) → Connected → Last shot (1 in this segment) → Waiting → off. `SIFTSHOT_TEST_TETHER` now applies while the Settings switch is on (port 0 = OS's pick). Linux route passes; macOS and Windows not run. |
| jobs | SAFE-DATA | data-loss findings done (branch stream-SAFEDATA); UI polish of the named hunks left to G | J8-01/J10-03 `every_photo_record_travels_and_freeing_never_drops_unconfirmed_metadata`, J8-02/J8-06 `a_stopped_send_reports_honestly_and_the_rest_follows`, J8-07 `newest_change_wins_and_removals_travel`, J8-13/J8-08 `received_shots_reach_the_backup_and_an_unplugged_main_drive_is_named`, J8-14 `segments_match_by_number`, J8-15 `an_edited_sidecar_follows_its_photo` (tests/sync.rs). J9-01/J9-02 `merges_dumps_relinks_lightroom_and_undoes` (Past tidy-ups from the logs; Undo relinks, Lightroom's later work kept), J9-03/J9-04 `originals_on_another_drive_go_only_with_a_verified_backup`, J9-12 `a_stopped_tidy_up_says_so_and_undo_has_its_record` (tests/merge.rs); UI `tidy_up` (plan wording, Past tidy-ups, Undo confirm). J9-05 `trash::tests::*` (+ `--ignored` real-Trash round trip), UI `rejects_to_trash_and_back`. J9-13 `storage::tests::counts_by_kind_and_clears_only_caches`. J10-01 `segments::tests::rename_day_keeps_the_date_and_carries_records`, UI `rename_day`. J10-02/J6-07 Settings › Lightroom Classic (`config::lightroom_catalog`, Tidy saves its choice). J6-02/J6-03/J6-04/J6-01 `tests/xmp_catalog.rs`. J5-02 `write_through_and_the_cli_refresh` (tests/xmp.rs). |
| jobs | ONBOARD | done (branch stream-ONBOARD, main merged at 0f13e2b); Windows and macOS UI routes not run | J1-01 default library `Pictures\Siftshot` on every OS (`the_default_library_is_its_own_folder`). J1-02/J1-03/J1-05/J1-08/J1-11/J1-14 guided first run Welcome → Library (new folder with free space, a folder you already have scanned by `adopt::scan` with its layout kept, Lightroom's top folder) → Backup → Stay ready → Optional downloads per row with sizes and "Without it" (UI `first_run`, shots 01a–01d after the sheet's animation; `adopt::tests`). J1-04/J12-01 background installs, stall timeout, Cancel from the sidebar (UI `components_health`; `components::tests` stall/cancel on `testkit::downloads`). J1-06/J12-07 Later remembered (`later_is_remembered`). J1-07 first close explains and asks Hide/Quit, File › Quit (`the_first_close_is_explained_once`). J1-09 empty-library copy + Open a folder / Tidy. J1-10 macOS card reading waits for setup. J12-02 persisted pending updates, sidebar row, tray dot (`update::tests`). J12-03/J12-11 D10 problems, offline banner, Try again, free-space check (UI `components_health` stalled/offline; `components::tests`). J12-04/J12-05 logs on every OS, crash reports, Report a Problem (prefilled, opened in the browser), couldn't-start screen (UI `cant_start_screen`; `logging::tests`). J12-06/J12-09/J12-10 unreachable library: Try again, Choose the folder…, privacy wording + Open Privacy Settings, volume roots, auto-refresh (UI `library_comes_back`; `unreachable_libraries_and_days_are_errors`). J12-08 search box never disabled (offers the AI), clip without ffmpeg offers it. J12-12/J12-13 check-failed status, Restart now. J12-14 Reinstall/Remove/Show in folder (UI `components_health`). J12-15 settings export/import without sync identity (`onboard_tests`). J12-17 one name. J12-18 Show data folder, README Windows removal. J12-19 recover_all over ALL. J12-20 parallel checks. J12-21 People rows on the same contract. J11-04 unprobed clips play natively. Left: J12-16 (SAFE-DATA's sync checklist already names Local Network; no Open Privacy Settings button), J1-12 (H/LIB), J1-13 (G). |
| 2 | C2 | done in part (branch stream-C2); macOS and Windows UI routes not run | J7-01 live login and port: `tether::Control` (login read at every login, `set_login` forgets lockouts, `stop` frees the port; the app restarts only the FTP part on a new port) — `login_changes_apply_to_the_running_receiver`, `stopping_frees_the_port` (src/tether/tests.rs), UI `tether_live_login` (port and password typed in Settings work on Save without a restart, old port let go, old password refused). J7-08 which half is wrong + unlock: `Refusal::{WrongPassword, UnknownUser}`, "Let the camera try again" — `refusals_say_which_part_and_can_be_cleared`, `unlock_lets_a_locked_camera_try_again`, events in `logins_and_logouts_are_reported_with_the_camera_address`, UI `tether_live_login` (Wrong password, Locked, unlock). J7-03 connections before login: `FtpEvent::Opened`/`Closed { tried }` → "logging in…" / "gave up before logging in: turn Secure Protocol off" — `connections_before_login_are_reported`, AUTH TLS case in `logins_and_logouts_are_reported_with_the_camera_address`, UI (AUTH TLS then hang up). J7-10 stall = "Camera out of reach?" (amber) — `a_stalled_shot_is_out_of_reach_until_the_next_one`. J7-09 filing on the bar (`Batch.waiting`, `TetherStatus.filing`, `left_out`) — `filing_problems_and_left_out_files_are_reported`, `shots_that_cannot_be_filed_are_counted_as_waiting`. J7-04 USB "take a test shot" until one arrives — `usb_cameras_count_as_connected_once_a_shot_arrived`, `usb_status_drives_the_tether_bar`. FTP fails, USB works: bar stays on USB with an FTP note, importer/USB no longer wait for the FTP bind — `usb_keeps_the_bar_when_ftp_fails`. J7-07 Internet Sharing bridges and link-local (direct cable) addresses listed last, Windows hotspot kept; every address with its adapter in Settings, the camera's last marked — `camera_address_offers_internet_sharing_and_direct_cable_last`, `camera_address_skips_vpns_and_virtual_adapters`, UI (address list). J7-06 editable password, New gives "kmrt-vbza" style, Copy — `new_passwords_are_easy_to_type_on_a_camera`. J7-05/J7-11 (part) Settings › TetherSetup: brand steps (Sony, Nikon, Canon, Fujifilm, other; network join first), values, live connection-test line; Open Settings lands on the password — UI `tether_live_login`. Pause/Resume from the bar — `states_in_order_of_what_matters`, UI. J7-17 (part) "Segment 01 started" toast + flash, "Back to day folder" — UI `tether_bar`. J7-18 Lightroom Synchronize Folder line. Toasts above the bar. M17 (part) USB opt-in (default off, says it holds cameras) and iPhones/iPads never opened — `phones_and_tablets_are_never_opened` (contents authorization and releasing cameras when switched off need a real body). Left: J7-02 network/firewall checklist, J7-03 Active-mode (PORT) detection (needs a libunftp command hook), J7-12 End shoot + quit warning, J7-13 card import into tethered segments, J7-15 keep awake, J7-16 per-camera names, J7-17 Undo, J7-11 popover, USB release when off and repeated open failures. Linux UI route passes (one run hit an unrelated intermittent failure in `second_card_same_slot`, passed on rerun). |
| tools | TOOLS | done in part (branch stream-TOOLS; clean-backdrop branch tool-contract, not pushed); macOS and Windows UI routes not run | Contract v1 both sides. Siftshot: `src/tools` (contract types and the panel's controls from the params schema, runner with JSON lines, cancel by SIGTERM/Ctrl-Break then kill after a grace, idle timeout, exit codes; conformance `siftshot tools check` against `docs/tools/describe.schema.json`; `uv` component (astral-sh/uv static build, PATH uv when there's no own copy) and tools installed with it from a pinned git rev, one folder per revision switched by `component.json`; `tool-outputs.tsv` registered per-photo store, both ends follow moves), CLI `siftshot tools list\|describe\|install\|run\|check --json`, app Tools panel in the loupe (slider/switch/choice/text, presets, before/after with `\`, run over the selection with progress and Cancel, outputs right after their originals with a tool chip, hardware note). Proved: `tests/tools.rs` against the hidden fake tool (`describe_is_parsed_into_controls_and_valid`, `run_streams_events_and_writes_new_files`, `bad_params_and_no_hardware_have_their_exit_codes`, `cancel_stops_it_and_nothing_partial_is_left`, `a_silent_tool_times_out_and_is_stopped`, `outputs_are_recorded_against_their_originals_and_follow_moves`, `the_fake_tool_conforms_and_broken_ones_are_caught`), `tools::schema` and `tools::jpeg` unit tests; UI area `tools` (`tools_panel_from_schema`, `tool_preview_before_after`, `tool_run_cancel`, `tool_output_next_to_original`, `tool_cant_run_here`), Linux route passes. Real clean-backdrop installed through `siftshot tools install --from <checkout>` into a scratch components folder and `siftshot tools check clean-backdrop` conforms (`clean_backdrop_conforms`, ignored: needs the 973 MB model). Left: true stacks (outputs sit adjacent until ADR 0019 stacks), Windows Ctrl-Break and CUDA untested here, focalcut / color-grade-ai. |
| tools | PUBLISH | done (branch stream-PUBLISH; Nexxara branch siftshot-publish, local only, not pushed or deployed); macOS and Windows UI routes not run | `src/publish`: `Publisher` trait (Nexxara first), device-code sign-in with the token in the OS keychain (`keyring`; no keychain → a 0600 file, said in the sheet), galleries the user may upload to, resumable `Job`s (`publish-jobs/` beside the settings), the original / a RAW's JPEG twin / a JPEG rendered with its edit (full, web 2560 px) in a temp folder, metadata only as ticked (wall-clock capture time + EXIF offset, keyword leaves, IPTC title/caption, People's names off by default, face boxes, Vision aesthetics as quality), idempotency key `blake3:`, retries with backoff, cancel mid-file, 401/403/413 end a job; never writes the library. CLI `siftshot publish nexxara signin\|signout\|status\|destinations\|upload\|jobs --json`. App: Publish… in a day's toolbar → Publish sheet (sign in, company › event › gallery, picks or selection, send as, what's shared, progress, Cancel, per-photo results, Resume, Open in Nexxara). API both sides build to: docs/publish/nexxara.md. Proved: `tests/publish.rs` against the in-process fake (`sign_in_by_device_code_keeps_the_token_and_lists_only_galleries_the_user_may_upload_to`, `a_refused_or_cancelled_sign_in_keeps_nothing`, `upload_sends_each_photo_once_with_the_metadata_the_user_allowed_and_changes_no_local_file`, `unticked_metadata_stays_home`, `people_names_go_only_when_shared_and_faces_come_with_their_boxes`, `sending_again_adds_nothing_twice`, `an_upload_cut_off_midway_resumes_without_duplicates`, `cancel_stops_mid_upload_and_the_rest_resumes_later`, `busy_answers_are_retried_and_errors_that_end_a_job_say_why`, `a_web_size_render_goes_in_place_of_the_original_and_leaves_no_temporary_file`; 5 repeated runs green), unit tests in `publish::{tests,secrets,gather}`; UI area `publish` (`publish_sign_in`, `publish_galleries_and_choices`, `publish_cancel_then_resume`, `publish_again_adds_nothing`), Linux route passes. End to end against the local Supabase stack + Nexxara dev server (`scripts/dev-local.sh`): CLI sign-in approved by a local user, destinations, 3 photos uploaded with capture instants and keywords stored, a second run all "already there", another company's gallery refused (403), the token refused outside the upload routes, revoke → signed out. Left: production steps (Nexxara migration push, `SUPABASE_JWT_SECRET` worker secret, deploy) for the owner; live publish while tethering (follow-on); Windows Credential Manager and Linux Secret Service untested here. |
| 2 | D | done in part (branch stream-D); macOS and Windows UI routes not run | One render path for exports and Publish (`develop::render_sized` → `develop::export`). J5-01 sizes act on the cropped output, never the source: Rust `develop::export::tests::sizes_scale_the_cropped_and_straightened_output` (7°, 60% crop of 4000×3000: Sharing 2048×1536; scaling before the crop gave 1229×922), `develop::tests::render_sized_scales_after_the_crop`; UI `export_sheet_sizes` (every preset on the square, −3° edit: file pixels and the sheet's size line). Export sheet (J5-03/04/05/06/07/08/17): this photo / picks / selection, presets from Rust (`EXPORT_PRESETS`: Sharing 2048 q80, Instagram fits 1080×1350, Web 2560, Full q92, Print q95), size and quality by hand, sharpening for screens, names (original, suffix, name + number), clash (keep both, replace, skip), metadata (camera, caption/creator/copyright, keywords as EXIF + XMP, place; never GPS), picture watermark, destination (exports by year/day or a chosen folder), per-photo results (a failure doesn't stop the rest), Cancel, a result that stays with Show in folder / Copy path, choices remembered; Export… in the day toolbar, the loupe bar and the Edit panel: `names_and_clashes`, `metadata_as_chosen`, `watermark_sits_in_its_corner`, UI `develop_export`, R5 `export_right_after_a_drag` through the sheet. Develop process version (`Edit.process`, `PROCESSES` mirrored by gldevelop.ts): `saved_edits_render_the_same_after_a_retune_bump` (frozen v1 samples; a table with a retuned v2 leaves v1 edits alone; old edits.json load as v1). Sliders defined once (`SLIDERS` → bindings.ts constants; sanitize uses them; ±45°): `sliders_drive_the_ranges`. One undo step per drag, redo: UI `drag_is_one_undo_step` (a drag that pauses 600 ms between moves; before, every 400 ms pause was its own step). Panel: full-width sliders, typed values, centre-zero tracks, grey at zero, Shift fine / Alt coarse arrows, Before button (J5-14), lens status line (J5-13), Auto straighten button, crop ratios 1:1 5:4 7:5 3:2 16:9 (turned for portrait) + custom, X swaps, arrows nudge, Esc cancels and Enter keeps (J5-12): UI `crop_esc_cancels_enter_keeps`; Reset keeps dust spots and the lens choice, with Undo (J5-16); undo labels name the shot and the change ("Exposure +0.70 EV (DSC09812)", J5-15); Remove dust without WebGL (J5-19). Copy/paste by tool to the selection (J5-10, `COPY_TOOLS`): `history::tests::paste_takes_only_the_chosen_tools`, UI `paste_to_selection`. History (step back, no snapshots; `edit-history.json`, a registered store): `history_records_steps_and_follows_moves`, `describes_changes_in_words`. Edited filter and badge (J5-09 data; `Shot.edited`): `browse::tests::shots_in_carries_marks`. Not done: edit-aware thumbnails (PIPE), text watermarks (no font renderer; picture watermarks only), ICC profile in exports, share sheet / drag-out (G), "Save frame" for clips (J5-18), manual dust spots (J5-11, DUST), Settings › Library exports folder field (the sheet's Choose… is per export). Also fixed a check flake met on the way: the people lock (flock) is copied into a process another thread starts until it execs, so `index_a_library_then_switch_models` could be refused as "another siftshot"; fixed on main instead by releasing file locks explicitly when their holder drops (`util::FileLock`, a9bd24c; `util::tests::a_file_lock_is_released_while_a_copy_of_it_is_open`), for the people, index and component locks; D's 2 s wait was dropped in the merge. `cargo xtask check` green; `cargo xtask e2e --linux` green. |
| jobs | G | done in part (branch stream-G); macOS and Windows UI routes not run | **J4 + LIB UI.** One search box (`find::parse` → `collections::Query`, `collections::evaluate` with bands): J4-01 day/segment names, file names, keywords, captions, places and text in photos, no AI (`words_are_found_in_names_keywords_captions_places_and_text_in_the_picture`); J4-02/J4-15 never disabled, offers the AI when the words could also be "what's in it"; G-X1/J4-12 people (by name), flags, ★, `red label`, focal length, camera, years/months/"last year", sharp (the cull's own day verdict) in one query with chips (`one_query_reads_real_filters_and_leaves_the_words`, `stars_labels_months_and_relative_dates`, `names_of_people_and_cameras_win_over_words`, `sharp_asks_the_cull`, `focal_length_from_the_photo_else_the_lens_name`); J4-06 strong matches apart from "might match" (`strong_count`, `what_you_wrote_comes_first_then_what_it_looks_like_split_at_the_drop`); J4-07 results grouped by day with the day as a link, loupe "Show its day"; J4-10 partial-index line; J4-11 Ctrl/⌘+F (keys.ts `find`, Mac Edit ▸ Find…) shows a hidden sidebar; J4-16 Unknown lens (`unknown_lens_matches_photos_without_one`); Save as smart collection. Find similar (tile menu, loupe; `SimilarView`). Collections reachable (sidebar, Mac Go ▸ Collections), J4-08 marks shown/changed there, J4-17/J10-18 delete with Undo, J10-20/J4-04 offline libraries listed under Library with every day (not 60). UI area `find`: `find_by_day_name`, `find_reads_filters`, `save_search_as_collection`. **J10 entry points:** photo context menu (M31; Open, Show in its day, Find similar, Keywords…, Copy picture, Copy path(s), Share… (Mac), Export (n)…, Show in Finder/File Explorer; DayView/MonthView/Search/Collections/Similar/Duplicates; no WebKit menu outside fields): `tile_menu`; keyword sheet (J10-15, Ctrl/⌘+K, menu) with counts, Lightroom `>` paths, autocomplete from the library: `keywords_are_searchable`. **Share/copy (J5-03):** Ctrl/⌘+C and Copy picture put the edited photo (crop, light, 2560 px, `share::picture`, `the_copied_picture_is_the_edited_photo_not_the_file`) on the clipboard through the web Clipboard API: `copy_the_picture`; Share… on macOS via `NSSharingServicePicker` (compiles; not run here). **Sync/Tidy polish:** "open Sync" wording, failed sends show the first reason with Try again and Copy list (J8-16/J8-17); Tidy header says what happened, Show in library, Copy list of what stayed, "Move N photos" (J9-08/J9-10/J9-15; asserted in `tidy_up`). J1-13 Sync subtitle before it's set up. **G-X3** `duplicates::exact` across library, other plugged-in libraries and the cards in (BLAKE3 after size; `exact_copies_across_places_keep_the_librarys_and_never_touch_a_file`), look-alikes with Keep the best (pick + rejects, undoable, nothing deleted), `DuplicatesView`, `siftshot duplicates [--near] --json`: `duplicates_across_card_and_library`. **G-X2** keyword suggestions from the AI's tags mapped to `Group|tag`, ≥ 30% of the photos, ≤ 6, Add all, switch per library (`few_suggestions_mapped_into_the_hierarchy_and_never_what_all_have`). **P-X1** named faces as MWG regions while names are shared; another app's regions never replaced; read back to name unnamed persons on People indexing (`xmp::regions::tests`). **CLI** `siftshot stats --json` (`counts_photos_not_files_and_keep_rates_from_flags`), `search --json`, `duplicates --json`. **G-X4** text in photos: Apple Vision `VNRecognizeTextRequest`, a registered per-photo store (`text-in-photos.json`, ADR 0020), read in the background indexer, searched as words (`text_is_read_once_kept_and_follows_its_photo`; `vision_reads_a_bib_number` reads a synthetic seven-segment "4721" with the real Vision on this Mac); no reader off macOS yet (degrades). **G-X6** aesthetic hint in the loupe, apart from the verdicts (`the_aesthetic_hint_stands_apart_and_says_why`). Named hunks in others' files: Loupe.svelte (footer: Show its day, Find similar, reveal label, aesthetic hint), DayView/MonthView (tile `oncontextmenu`), App.svelte (views, ContextMenu, copy/contextmenu handlers, find/keywords keys), state.svelte.ts (view kinds, findSimilar/showCollections/showDayOf/focusSearch, sidebar), keys.ts (`find`, `keywords`, `copy-image`), ai.rs (OCR in the indexer), faces/vision.rs (`text_lines`), people/mod.rs (names from regions), xmp/mod.rs (`regions` call, `Want.faces`, mwg-rs prefix), data.rs (`tidy_up` assertions), e2e lib/webdriver (`context_click`). Left: G-X5 clip search (needs a clip index: sampled frames embedded per clip, a new store, `ml::index` for videos), Windows Share (DataTransferManager: can't be compiled or run here), drag-out (needs a drag crate, no network for new crates), a filter bar on every grid (J4-05), year view (J4-13), offline tiles that open (J4-04 rest), lenses from the catalog (J4-09), OCR off macOS, menus generated from the key table (CORE item 1), the rest of the Wave 3 G list (breadcrumb, drop a folder, tray case). |
| 3 + competitors | E | done in part (branch stream-E): `cargo xtask check` and `cargo xtask e2e --linux` pass (73 steps); macOS and Windows UI routes not run | **Stacks (ADR 0019 addendum):** `src/stacks.rs` groups bursts and brackets from shot times alone (≤ 1 s per body, EV steps = bracket), your stacks/unstacks (`stacks.tsv`, registered `photo_state::Stacks`, carried by renames, reattach, copies: `photo_state::tests` extended) and a tool's outputs with their original (TOOLS' "true stacks"); `browse::shots_in` sends each shot's `StackRef` in display order; CLI `siftshot stack\|unstack`. Tests: `stacks::tests::{bursts_come_from_shot_times_alone, a_bracket_steps_the_exposure, your_stacks_and_unstacks_win_over_automatic_ones, a_tools_output_is_stacked_with_its_original}`, `tests/cull.rs`. **J3 High:** J3-01 the grid is grouped at first paint and the analysis ranks inside the day's own stacks (`cull::analyse_groups`, `cullday::verdicts`; `cullday::tests::the_analysis_uses_the_days_own_stacks`, UI `cull_stacks_from_the_first_paint`: 4 tiles while "Analysing…" and after); J3-02 your pick stands for its burst, the representative is kept for the session, badge "×4 · 1 pick" (UI `cull_pick_stands_for_its_burst`); J3-03 the loupe steps through every frame, "Burst: frame 2 of 4", filmstrip brackets stacks, ends stop instead of wrapping (UI `cull_loupe_steps_through_a_burst`); J3-04 brackets: no best frame, no "softer than the rest", X on a closed bracket marks all frames (`cull::tests::a_bracket_gets_no_best_frame_and_no_soft_verdicts`, UI `cull_bracket_marks_all_frames`); J3-05 "Reject these N…" in Suggested rejects, one undo step (UI `cull_reject_suggested_in_one_step`). Also J3-07 all verdicts with reasons in tile/loupe/compare, kept muted after flagging; J3-09 S = the focused stack, Shift+S all; J3-11 "N left · picks · rejects" (clickable) and J3-15 Day done with the Lightroom note (UI `cull_progress_and_day_done`); J3-14/LightCraft **Compare (C) and Survey (N)** (`components/Compare.svelte`: Select vs Candidate with one zoom/scroll, ← → candidate, ↑ make Select, `\` before/after flip, Shift+P keeps only the candidate as one undo step, Survey with Delete to leave out; UI `cull_compare_keep_only`, `cull_survey_and_flip`); J3-21 suggestions are a hollow dot (grid, filmstrip, compare). **E-A4** reasons with numbers for every call ("soft: 20% as sharp as the sharpest frame of its burst", "eyes closed (2 of 3 faces)", "focus missed the face: …", "best of 3 in its burst: eyes open (1 of the other 2 frames blink), the sharpest face"), keep-about-N lists its close calls (`cull::tests::every_call_says_why`, `cullday::tests::keep_about_n_lists_the_close_calls_it_dropped`). **E-A3** each person's best face in a group burst and frames ranked by how many look good, People names where known (`cull::tests::each_persons_best_face_in_a_group_burst`; shown in Compare with boxes). **E-A2** coverage list per day (`coverage.json`, registered `CoverageLists`, follows day renames), People's named faces + the cull's eyes/focus + picks → covered / not picked / no good frame / not seen / unknown; Coverage popover re-checked after each analysis (so after each tethered batch); `siftshot coverage DAY --json` (`coverage::tests::*`, `tests/cull.rs`, UI `cull_coverage_list`). **E-A1** tethered frames scored on arrival (`cull_live`, `cullday::live`; `cullday::tests::a_soft_frame_from_the_camera_is_called_on_arrival`; UI `tether_calls_a_soft_frame`: real FTP upload, "E2E00101 looks good" then "E2E00102 soft"). **E-A5** culling profile = `taste.json`: reset (learns only from flags set since), save/use from a file, learning on/off, in Settings and `siftshot profile` (`ml::profile::tests::*`, UI `cull_profile_in_settings`). **E-A6** match exposure/WB to the focused photo through the develop model's own `render`/`tone` (no constants copied; develop code untouched, note for D: `matchset` calls `develop::render`, `tone`, `edit_for`, `save_edit` and keeps working as long as those stay) (`matchset::tests::a_darker_warmer_frame_is_brought_to_the_reference`, UI `cull_match_exposure`). **E-A7** `timeline`: a second body lined up from one moment both saw (`clocks.json`, body = make+model+serial), day lists in one timeline, lined-up bodies share bursts; `siftshot clocks match\|reset` (`timeline::tests::a_second_body_is_lined_up_from_one_moment_and_the_day_interleaves`); no UI yet beyond the command. **J11-01** clips get `<clip>.xmp` sidecars, part of the clip's shot (`xmp::tests::sidecar_names_follow_lightroom`, `browse::tests::shots_in_carries_marks`). The marks area's tether-batch step now gives its added shots later times (a same-time copy is a burst with its original). Left: J3-06 "not a reject" (needs a D3 addendum), J3-10 visible auto-advance toggle, J3-12 analysis progress event, J3-13 drag-to-pan / zoom kept across frames, "Show latest", filmstrip windowing, eye-region sharpness ("focus on the ear, not the eye" needs a new face measure + cache bump), an E-A7 UI (pick the two frames in Compare), J11-02 picked-clips hand-off. |
| 4 + jobs | F | done in part (branch stream-F); `cargo xtask check` and `cargo xtask e2e --linux` pass (92 steps; `cull_stack_by_hand` needed the Tile `mousedown` fix also on branch fix-e-g-steps, and `save_search_as_collection` failed once intermittently, as on main: that branch is chasing it); macOS and Windows UI routes, VoiceOver, Narrator/NVDA and forced colours not run | **Tokens (D7, D11):** one table, `app/frontend/scripts/tokens.mjs`, writes the token block of `global.css` (light written once instead of twice) and checks 100 colour pairs against WCAG 2.2 AA in both themes in `check` (main's tokens: 28 pairs fail, e.g. light `--faint` on `--well` 2.79, light amber text 2.05, `--control-border` 1.2–1.6, light `--focus` 1.8–2.2); opaque `--focus`, `--control-border` on every control, `--accent-text`, `--warn`, stage tokens (inside `.on-stage` the chrome's tokens are the stage's: loupe, Edit, Compare readable in the light theme), `--scrim`, `--step--2` minimum, radii 3/6/10, surround greys 0.20/0.235, the kbd chip on the amber button. **Static check** `scripts/a11y-check.mjs` in `check` (main: 152 problems): px text, sizes under `--step--2`, raw radii, focus styles that only remove the outline (J13-17: search box, shoot name), raw amber, `svelte-ignore a11y_*` without a reason. **axe-core** (WCAG 2.2 A/AA incl. 24 px targets) over import, library, day, loupe, Edit, Settings and the shortcuts sheet in both themes: UI area `a11y`, step `axe_main_views` (first run found: a link nested in the date tree's summary, 19 px links, amber text at 1.8:1 in light, the faded Tools toggle at 4.46:1 on the stage, the ruler key at 2.1:1, the shortcuts list unreachable by keyboard, video tiles whose visible text wasn't in their name). **J13-02/J13-11** `lib/announce.ts`: always-present polite + assertive regions; marks ("Pick", "3 stars"), loupe steps ("DSC09814, 4 of 17, …"), page changes, import progress (every 15 s) and the card's verdict (assertive when not safe), export progress/result, analysis done, every toast (errors assertive) — `marks_and_steps_are_announced`. **J13-10/J3-07** a tile's name carries name, clip, position, import tick or reason, flag, stars, label, verdicts, suggested, stack, edited/exported (drawn overlay hidden from AT; no control nested in a tile) — `tile_names_carry_every_state`. **Toasts (J13-06, J5-04, J12-02):** an action whose toast goes has a key shown on its button and said (Undo = Ctrl/⌘+Z; "Import it" = new table key `import` Ctrl/⌘+Shift+I), keyless action toasts stay until used/dismissed (× button), toasts wait while the pointer moves on them or focus is in them, errors have a mark and a wider border, F6 stays the filmstrip — `toasts_wait_and_name_their_key`. **J13-09** day and import hint bars pinned to the bottom of the pane (`scroll-padding-bottom` so focus is never under them), import hint bar, F1 and ? open the shortcuts, the shortcuts sheet takes focus and gives it back — `shortcuts_sheet_takes_and_returns_focus`. **J13-04** Settings › Text size 100–200% (`Settings.text_scale`, `config::tests::text_scale_defaults_to_100_and_round_trips`), panels in rem (capped by the window), the import's sticky day heads under a measured toolbar, sheets scroll in their body only — `text_size_200`. **J13-03** `forced-colors` (outlines/borders for pressed segments, switches, current items, progress, tile selection/pick/focus, label strip kept) and `prefers-contrast: more`; `prefers-reduced-transparency`; reduced motion also stops smooth scrolling. **J13-14** filmstrip hidden from AT (the step is announced). **J13-16** player controls never fade with focus inside, visible player focus. **J5-13** the pressed segment is raised with an edge, never faded. **Tile overlay:** stars bottom-left apart, the colour label a strip along the bottom edge, format badges only when not the view's usual kind, distinct rings kept. **Empty states:** one action each (Similar, Duplicates, Import, Search, Collections). **DateTree:** "Whole month" button (keyboard) instead of a link inside the summary. **M12** the macOS sidebar window effect removed (it did nothing; vibrancy needs `macOSPrivateApi`). **M32** Mac and Linux system font stacks. Left: day toolbar still wraps (reflow at 200% needs it), Photo Mechanic key preset (J13-13, A2/ADR), APG menubar for the Windows title bar (J13-07, G), crop by keyboard announcing values (J13-15, D), slider `aria-valuetext` (D), J2-15 Verify/Eject chips (B2), AI indexing progress isn't announced (background, would be noise). |
| jobs | CLI | done in part (branch stream-CLI): `cargo xtask check` and `cargo xtask e2e --linux` pass; the Windows PATH/packaging change isn't compiled for Windows here (no Windows target on this Mac; its logic is the tested `platform::path_with_cli` and `WIN_PACK`); macOS and Windows UI routes not run | **Contract** (`src/cli/out.rs`, docs/cli/json.md + json-schema.json generated from `src/cli/contract.rs`): `--json` on every command (added by `command()` to each leaf, one flag), `{"schema": 1, "command"}` objects or JSON lines; errors as `{"schema": 1, "error": {code, message, hint, exit}}` on stderr with stable codes; exit 0 done, 1 failed (partly), 2 usage, 3 can't run here, 4 refused, 130 cancelled (the tool contract's numbers); prompts only on a terminal and on stderr (`out::confirm`: no terminal → exit 4 unless `--yes`); progress redrawn only on a terminal (stderr); `--dry-run` on every writing command or a stated reason; the exit and error tables in `--help` come from the same enums. `cli_docs_json` fails on a command without a JSON shape, without `--dry-run` while writing, or missing from the docs. **J14-01** the Windows CLI is `bin\siftshot.exe` and only `bin` goes on PATH (the app folder comes off): xtask `the_windows_cli_has_its_own_folder_and_name`, app `platform::tests::only_the_cli_folder_goes_on_path_and_the_app_folder_comes_off`; site, README, CLAUDE.md say `siftshot`. **J14-02** `unattended_first_import_without_a_library_says_so_and_changes_nothing`; **J14-03** `--photos/--videos` per run, `--save` to keep: `photos_given_on_the_command_line_are_not_saved_unless_asked`; **J14-04** `a_confirmation_without_a_terminal_refuses_and_a_dry_run_is_the_whole_plan`, `a_failed_sidecar_is_exit_1`, `usage_errors_exit_2` (bare `siftshot` = help, `--then` a value enum); sync push with failures exits 1. **J14-05** JSON everywhere (`picks --json` is stdout, `--out FILE` the file). **J14-06** `cull --json` says `suggested` and lists your marks; `siftshot mark` sets flags/stars/labels: `cull_json_says_suggested_and_carries_your_marks`, `marks_can_be_set_from_a_script`. **J14-07** dry runs for keywords, segment rename, collections add/remove, sync role, people setup/name/merge/forget, picks, dust `--remove` (asks, `--yes`): `dry_runs_change_nothing_and_unknown_people_are_refused`. **J14-08** `siftshot completions <shell>`. **J14-09** help on every argument, `--limit` for counts, value enums (flag, label, role, then, on/off, yes/no, send). **J14-10** `--person` resolves through People or is `not_found`. **J14-11** no `\r` without a terminal (asserted in the J14-03 test). **J14-12** `config` hides passwords/keys, `tether` shows the FTP password only on a terminal or with `--show-password`, never in JSON: `secrets_are_never_printed`. **ADR 0019 Lightroom import:** `siftshot lightroom import <lrcat> [--into] [--dry-run] [--yes] [--json]` (`lightroom::import`): catalog opened read-only + immutable, or a private copy while Lightroom has it open (lock/journal/WAL); photos found under the library or by their folders (a catalog from another drive or computer); flags, stars, labels, keywords with hierarchy, captions, copyright, city/state/country/location/creator through `records::Records::merge` timed by `touchTime` (Siftshot's newer change kept and reported; Lightroom never clears a mark; keywords added); static collections (with their sets) as hand-picked collections (`Query.list` + `collection-photos.json`, a registered per-photo store `collections::ListStore`); smart collections, Quick Collection and virtual copies left out and said; nothing moved or copied. Proved: `tests/lightroom_import.rs` against a catalog built from the schema (`a_catalog_from_another_computer_comes_in_and_siftshots_newer_marks_stay`, `an_open_catalog_is_read_from_a_copy_and_never_touched`, `a_missing_or_foreign_file_is_an_error`), `collections::tests::hand_picked_lists_match_their_photos_and_follow_moves`. Left: J14-08 Settings/Help pointer to the CLI (frontend, G/MAC), J14-12 per-brand tether text (C2), J14-13 counts in photos and clips and "Sony card (S:)" in import output (B2's `shots_in_words`/`card_info`), Lightroom titles (in the catalog's XMP blob, not read), the catalog schema's colour labels/touch time/IPTC tables unconfirmed against a current Lightroom catalog (reads degrade with a note), `coverage` (stream E) gets its contract entry when merged (`cli_docs_json` will ask). |
| LightCraft study | LC | done (branch stream-LC); `cargo xtask check` passes; `cargo xtask e2e --linux` passes (95 steps) with main merged in for the test only (on the branch alone `cull_stack_by_hand` fails: the Ctrl-click-after-menu bug main fixed in 8aa4188); macOS and Windows UI routes not run | **Round trip through LightCraft's own code, gated in `check`** (`tests/xmp_lightcraft.rs`): `craft-metadata` (LightCraft's XMP reader/writer/merge) is a dev-dependency at the craft-libs rev LightCraft 4d83814 pins (deny.toml `allow-git`); the layer above it (`OWNED` rules, the packet a save writes, how a read takes marks, the `crs:` basics) lives in LightCraft's editor crates, so it's copied into `tests/lightcraft/` with its rev, attributed in THIRD_PARTY_NOTICES (tests only). Tests: `a_siftshot_sidecar_reads_correctly_in_lightcraft` (flag, stars, label, keywords, IPTC, crs basics), `a_lightcraft_sidecar_keeps_lightcrafts_work_when_siftshot_changes_a_mark` (`lc:settings` byte for byte, every other LightCraft/Lightroom property kept, and LightCraft's next save keeps Siftshot's), `lc_is_found_by_namespace_uri_not_prefix`, `lc_flag_and_pick_newest_wins`, `the_cli_reads_lightroom_back_and_opens_photos_in_lightcraft`, `the_pinned_revision_is_written_down`. **`lc:flag`** written and read with `xmpDM:pick` as one mark, newest wins (ADR 0019 addendum; `xmp::flag_pair`, `xmp::sidecar_flag`; `xmp::tests::a_flag_changes_only_the_flag_and_its_bookkeeping` updated). **Lightroom develop read-back** (`xmp::lightroom_edit`, `develop::initial_edit`, app `get_edit`): basic tone, WB (when the as-shot white is known) and crop as the panel's starting point, nothing saved until the user edits — `xmp::tests::lightroom_develop_settings_read_back_as_the_edit_siftshot_wrote` (all 8 orientations, angle + crop + WB), `lightroom_read_back_says_what_it_cant_carry`, `the_develop_panel_starts_from_lightroom_and_writes_nothing`. **Open in Lightroom Classic / LightCraft** (`src/editors.rs`, menu `open-in-*` in the photo menu, commands `installed_editors`/`open_in_editor`; there was no "Open in Lightroom" before, so both are new): stable paths and bundle ids (`ai.storyteller.lightcraft`, `com.adobe.LightroomClassicCC7`), App Paths on Windows; hook `SIFTSHOT_TEST_EDITORS`; `editors::tests::*`. CLI: `siftshot edit PHOTO… --json`, `siftshot editors --json`, `siftshot open-in lightroom\|lightcraft FILE… --json`. Left: exports still use only Siftshot's saved edit (a Lightroom-only photo exports unedited: changing that is stream D's call); no "Lightroom edit (approximate)" badge in the panel (UI, F/D); LightCraft takes files only as launch arguments, so on macOS a LightCraft already running comes forward without them (it declares no document types; upstream); Windows Open-in detection not run on Windows; `xmp:Rating=-1` (LightCraft's/old Lightroom reject) still not read as a reject. |
| scope (ADR 0019) | MAP | done (branch stream-MAP); `cargo xtask check` and `cargo xtask e2e --linux` pass (96 steps); macOS and Windows UI routes not run | **Where places came from before:** only IPTC City/State/Country/Location typed by the user (keyword sheet, `siftshot keywords --city`) or carried in from a Lightroom sidecar (`xmp::carried`); nothing read GPS, and export never writes it (D, unchanged). **GPS read** (`places::gps_of`): the sidecar's `exif:GPSLatitude/Longitude` (Lightroom's Map) wins, then the EXIF GPS block of RAW/JPEG/HEIF (`media::Meta::gps`), Sony XML `ExifGPS`, MP4 `©xyz` / QuickTime ISO 6709; 0,0 is no fix; kept in the catalog (`Record::gps`, VERSION 3, re-read when the file or its sidecar changes): `exif_gps_is_read_from_raws_and_jpegs`, `a_lightroom_location_in_the_sidecar_wins_over_the_cameras`, `xmp_coordinates_in_both_forms`, `clips_say_where_in_sony_xml_or_iso_6709`. **Place names offline:** component `place-names` = GeoNames cities1000 + admin1 + countryInfo (CC BY 4.0, 11 MB, size-checked: GeoNames publishes no checksum), built at install into `places.idx` (one-degree grid, 5.9 MB, 172 135 places; real install checked into a scratch folder: Bondi 0.2 km, Baixa/Lisbon, Shibuya, 65 ms per CLI lookup), downloads deleted, `ATTRIBUTION.txt`; `locate` names the town plus its part (GeoNames PPLX) as Sublocation: `the_nearest_place_comes_with_its_state_and_country`, `far_from_any_place_is_no_place_and_the_dateline_is_crossed`, `places_are_found_by_name_without_accents_biggest_first`, `the_index_round_trips_and_a_damaged_file_is_refused_not_a_panic`, `the_component_is_built_from_the_downloads_and_keeps_only_the_index`, `components::install_tests::place_names_install_as_an_index_with_the_attribution_and_nothing_else` (through the local test site; a captive-portal page is refused). Tests use `testkit::geonames()`, never the download. **Tagging** (`places::tag_many`): IPTC Sublocation/City/State/Country + new Country Code (`Iptc4xmpCore:CountryCode`) into `iptc.json` (already registered, ADR 0020) and the sidecar; never over a place set by the user, Lightroom/another app's sidecar or a JPEG's own XMP; nothing named beyond 30 km: `tagging_names_the_place_and_never_replaces_one`, `a_place_goes_into_lightrooms_fields_with_the_country_code`. **Map view** (sidebar Map; `MapView.svelte`, no new dependency): SVG Web Mercator, pan/wheel/buttons, clusters as named buttons; a cluster selects its photos in the grid (second click zooms in), a selected photo or the loupe's rings its cluster; Tag places on the selection. OpenStreetMap tiles **on by default (owner's choice)** via `tile://` → `places::tiles` (honest User-Agent, on-screen tiles only, 2 at a time, cache with a 7-day floor + ETag revalidation, stale when offline, attribution always shown, Settings › Map tiles to turn off, loopback only under SIFTSHOT_TEST_INSTANCE); bundled Natural Earth outline underneath and offline: `tiles_are_cached_kept_a_week_revalidated_and_served_stale_offline`, `the_user_agent_names_the_app_and_nothing_personal`, `a_real_server_is_asked_with_the_user_agent_and_its_cache_headers_are_read`. **Search:** "in Lisbon" / "near Sydney" / "around São Paulo" → `Query.near` (GPS distance, or the IPTC place someone wrote): `in_and_near_a_place_by_name`, `near_a_place_by_gps_or_by_the_place_someone_wrote`. **CLI:** `siftshot places status|lookup|find|list|tag [--dry-run] [--json]`. UI area `map` (fixture card: 3 photos with GPS on Bondi, 2 in Lisbon): `map_shows_where_photos_were_taken` (axe in both themes), `map_cluster_selects_in_the_grid`, `map_tags_places_and_keeps_them` (and the CLI's dry run writes nothing). ADR 0022. Also: `socket2` moved to [dependencies] (tether.rs uses it outside tests; the app didn't build on main), `Iptc.country_code`, e2e `click` scrolls an element inside a scrolling panel into view before falling back to pointer actions (the longer sidebar put Tidy up below its fold: `tidy_up` failed once with ElementNotInteractable). Left: countries as search places ("in Portugal" stays words matching IPTC Country), streets/landmarks (GeoNames cities only), placing photos without GPS by dragging or from a GPX log, a tile e2e against a local tile server (the cache is unit-tested; tiles are off in test instances), tagging a clip writes its place into `<clip>.xmp`, not yet checked in Premiere or Bridge; very large libraries build `MapPoint`s for every GPS shot at once (fine to tens of thousands). |
| 3 | D2 | done (branch stream-D2); `cargo xtask check` passes (cargo deny included); `cargo xtask e2e --linux` passes (all steps, the two new ones included); macOS and Windows UI routes not run | **Stream D's leftovers and LC's handoff gaps.** **Edit-aware thumbnails (PIPE):** grid tiles, the filmstrip and the loupe show the effective edit (crop, straighten, rotate, tone, WB, dust, lens) through `develop::render_sized` (the single CPU render path the CORE plan keeps for exports); `Shot.edit_stamp` (`develop::effective_stamp`: the edit with its process version, or Lightroom's sidecar text) is the URL's `e=` and the cache key (`thumbs::Thumbs::get_edited`: content + rung + stamp, so a move keeps it, ADR 0020, and a changed edit is a new entry aging out of the LRU; it lives in the user cache, not `.siftshot`, so it is not per-photo state); a fourth queue lane `edit` after every plain tile, the camera's picture painted first and the edited one swapped in once loaded; every save on any route (panel, undo, paste, Remove dust, match) sends `edit-saved` (`develop::on_saved`) so tiles redraw; the develop view's WebGL source and 100% zoom stay the file's own pixels. Tests: `thumbs::tests::edited_thumbnails_show_the_edit_and_follow_it`, `edited_tiles_come_after_the_plain_ones`; UI `edited_thumbnail_in_the_grid` (the square, straightened crop's tile is square and `&e=`, its original 3:2, an unedited tile as shot). **One effective edit** (`develop::effective_edit`: Siftshot's edit, else Lightroom's read-back) for exports, Publish, Copy picture, thumbnails, Paste and the export plan; an export's result says "Lightroom's edit (approximate), not carried: …" (`ExportResult.note`, the sheet lists them): `develop::tests::lightroom_read_back_is_the_edit_every_render_uses`. **"Lightroom edit (approximate)" badge** in the develop panel (`edit_origin`, tooltip lists what wasn't carried). **Text watermarks** (`develop::export::watermark`): `ab_glyph` 0.2.32 (Apache-2.0; with `owned_ttf_parser`, `ab_glyph_rasterizer` Apache-2.0, `ttf-parser` MIT/Apache) over the bundled Inter 4.1 SemiBold (OFL 1.1, `assets/fonts`, licence text in the notices via `xtask/src/oss.rs` `BUNDLED_TEXTS`); position, size as a share of the width, opacity and a shadow, the same options now offered for pictures; a character the font lacks is refused by name: `text_watermark_sits_in_its_corner_at_its_size`, UI `text_watermark_in_its_corner` (every changed pixel of the exported file in the bottom-right corner). **ICC profile in exports** (`develop::export::icc`): sRGB, or Display P3 for a JPEG that came in P3 (read from its colorants), Compact ICC Profiles v2 micro (CC0, `assets/icc`), no colour conversion: `exports_embed_their_colour_profile`. **`xmp:Rating=-1` reads as a reject** (third half of the flag under the ADR 0019 newest-wins rule; Siftshot never writes -1, and moves a -1 reject into the flag when it writes one; ADR 0019 D2 addendum): `xmp::tests::rating_minus_one_reads_as_a_reject`. `cargo deny` passes. Left: TIFF and PNG exports (exports are JPEG only, so only JPEG embeds a profile); Adobe RGB sources (a RAW preview or JPEG in Adobe RGB is labelled sRGB, as before); Compare (stream E's file) and the Tools panel's before image still show the plain picture; a warm-up of edited thumbnails for the whole library (plain ones are warmed; edited ones render when first shown); Publish logs, rather than reports, what a Lightroom edit couldn't carry; share sheet / drag-out (G), "Save frame" (J5-18), manual dust spots (J5-11), the Settings exports-folder field. |
| tools | TOOLS2 | done in part (branch stream-TOOLS2; focalcut and color-grade-ai branches siftshot-contract, local only, not pushed); macOS and Windows UI routes not run | **focalcut** (commit 6e65078 on its branch `siftshot-contract`): contract v1 (`focalcut describe\|run\|prepare --json`, `focalcut/contract.py`): `make: timeline` (GPU-free: the clips, whole, as one FCP7 XML / FCPXML / AAF / EDL / OTIO timeline) and `make: clips` (per-subject clips through SAM 3; exit 3 without the `sam` extra or SAM 3 access); `tests/test_contract.py` (23 tests, synthetic clips, `FOCALCUT_TEST_SEGMENTS` for SAM 3), CI on uv (GPU-free job + full job with the reel extra on CPU torch). Installed by Siftshot through uv from the checkout into a scratch components folder; `siftshot tools check focalcut` conforms (`focalcut_conforms`, ignored: needs the install). **color-grade-ai** stopped at the contract: its colour maths is Ruby (`generate_lut.rb`, "the single source of truth"; the Python solver shells out to `ruby bake_lut.rb`), which uv can't install; options for the owner in the report. OSS work only there (CONTRIBUTING, SECURITY, Python suites under uv + pytest). **Contract v1, additive:** `result.inputs` (one output from several inputs: covers each), `result.outputs` (several files from one input), `result.kind` (when a parameter changes the output's kind); docs/tools/contract.md §2/§5. **Siftshot:** `Event::made`/`Report::made`/`covered`; conformance check makes a sample clip with ffmpeg for clip tools and counts coverage through `inputs`; runs put Siftshot's ffmpeg first on the tool's PATH; `tool-outputs.tsv` records outputs that aren't photos against every original (other originals in a 7th column, followed through moves; `outputs::made_from`); `KNOWN` gains focalcut (pinned to the unpushed commit, `kinds`); Tools panel on clips too (tools filtered by input kind, Selection / Picks scope, "Run on 2 picked clips", files made listed with Show in folder, "Made from this"); `tool_made_from` command. Fake tool `timeline`/`split` clip modes. Proved: `tests/tools.rs` `a_timeline_is_one_result_for_every_clip_and_recorded_against_them_all`, `several_clips_from_one_are_listed_on_its_result_and_each_recorded`, `clip_tools_conform_and_a_broken_one_is_caught` (3 repeated runs green); UI step `tool_timeline_of_picked_clips`. Left: color-grade-ai contract (owner's call on Ruby), focalcut recap reels (`focalcut reel` needs a song, a project folder and a CUDA GPU: not wrapped yet), SAM 3 subject clips end to end (gated weights), pins to bump after pushing both repos. |
| 3 + competitors | E2 | done (branch stream-E2); `cargo xtask check` passes; `cargo xtask e2e --linux` passes (all steps, the seven new ones included); macOS and Windows UI routes not run | **Stream E's leftovers.** **Eye-region sharpness (E-A4, "focus on the ear, not the eye"):** `faces::regions` measures, from the eye points both engines give, the Laplacian energy of a box half the eye distance wide around each eye (the sharper eye counts) against the sharpest box of that size on the head (the face box widened by half for the ears), at the face-sharpness scale; kept on each face as `Face::eye_sharpness`/`head_sharpness` (engine rules `f4`, cache `cull-v5.json`, so old results are measured again); the cull calls a face whose eyes are under 35% of its head's sharpest part (`Options::eyes_vs_head`) "focus on the ear, not the eye: the eyes are 20% as sharp as the sharpest part of the head" (a soft face; it also loses ground in its burst), shown as its own chip "Focus missed the eyes": `faces::tests::focus_on_the_ear_not_the_eye_is_measured` (a synthetic head: a sharp ear beside soft eyes, then sharp eyes), `cull::tests::focus_on_the_ear_not_the_eye_is_called_with_its_numbers`. **E-A7 UI:** Compare's "Same moment" lines the Candidate's camera clock up with the Select's (`clocks_match`), the day reorders and bursts form across cameras, one undo step (`clocks_restore`, `timeline::restore`; `LinedUp.before_ms`): `timeline::tests::a_second_body_is_lined_up_from_one_moment_and_the_day_interleaves` (extended), UI `cull_same_moment_lines_up_two_cameras`. **J3-10** a visible Auto-advance toggle in the day toolbar and the loupe bar (`components/CullToggles.svelte`, remembered; Caps Lock still does the same): UI `cull_auto_advance_toggle`. **J3-12** the `cull-progress` event (day, stage, done, of; at most every 150 ms) from `cull::measure_day` and the background face pass: "Analysing: checking focus 3 of 9" → "Checking faces 4 of 9" → "Hints ready", and Suggested rejects says "(faces still being checked)" meanwhile: `cull::tests::measure_day_measures_outside_the_cache_lock` (progress asserted), UI `cull_stacks_from_the_first_paint`. **J3-13** drag pans the zoomed loupe and Compare with pointer events (mouse and pen; touch scrolls natively): the primary pointer, captured on the press, while its main button is down; a press that doesn't move still zooms, and the one click after a pan that moved is swallowed (a flag, cleared by that click or the next press; no timers) (`lib/cull.svelte.ts` `pannable`; the loupe's picture is no longer natively draggable, which took the pointer away in WebKitGTK), and stepping within a burst while zoomed keeps 100% at the same point: UI `cull_drag_pans_and_zoom_stays_in_a_burst`. **Show latest** while tethering (loupe bar): each batch puts the loupe on the newest frame; without it the loupe's list still takes the new frames: UI `cull_show_latest_while_tethering`. **Filmstrip windowing**: the loupe draws at most ~250 frames around the current one, moving in steps of 50 (`lib/filmstrip.ts`, `scripts/cull-test.mjs` in `check`). **J11-02** "Picked clips…" on a Videos day (a row of its own at the end of the toolbar: a popover from a button the toolbar had wrapped to its left edge hung under the sidebar): copy the picked clips with their `.xmp` sidecars and Sony's XML to a folder (`.part`, flush, size check, never overwriting another file; `handoff::copy_to`), or show them selected in Finder / Explorer (`reveal_items_in_dir`): `handoff::tests::picked_clips_go_with_their_sidecars_and_nothing_is_overwritten`, UI `cull_picked_clips_for_the_editor`. **Compare shows the effective edit** (stream D2's `&e=` stamp, the camera's picture until the edited one has loaded; strip thumbnails too): UI `cull_compare_shows_the_edit`. Left: J3-06 "not a reject" (owner decision, options in the E2 report: drop shots with stars/labels from the list without new state, and/or a local "not a reject" per-photo store under a D3 addendum); hold Space for a temporary 100% and Z centring on the main face (J3-13's extras); zoom kept relative to the main face when frames shift; native drag-out of clips and FCPXML (J11-02's later parts, coordinate with focalcut); a CLI for the clip hand-off; the eye/head threshold (0.35) is chosen on synthetic heads, not yet measured on real bursts (`faceeval` has no ear-focus set). |
