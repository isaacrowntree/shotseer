# Plan: fix everything from the UI review (2026-11-26)

> **Status: draft, under review.** A reviewed revision will replace this; see the handoff section at the end once it exists.

Source: [docs/research/ui-review-2026-11-26.md](../research/ui-review-2026-11-26.md) (sections 1–3; items below cite
its bug numbers as R#). Goal: every must-fix bug fixed and verified, every improvement and polish item done or
explicitly declined with a reason, without regressions.

## How the work is split

Many fixes touch the same files (DayView, Tile, Loupe, `state.svelte.ts`, App.svelte). Workstreams are therefore
cut by **file ownership**, run in **phases**; streams in the same phase must not edit the same files (anything
shared is listed and kept to a small, named hunk). Each stream works in its own git worktree from the current main,
and finishes with: `cargo xtask check` green, its tests added, the UI test (`cargo xtask e2e`) green, and a short
report. After each phase: merge into main, regenerate (`cargo xtask gen`, `cargo xtask shortcuts`), full check, UI
test, push. Nothing merges with a red check.

### Ground rules for every stream
- CLAUDE.md rules: generated bindings (tauri-specta: `#[specta::specta]` + `collect_commands!`, events in
  `app/src/events.rs`), shortcuts only in `lib/keys.ts`, develop maths in both `src/develop.rs` and `gldevelop.ts`,
  Windows and macOS equal, ADR 0001.
- Every bug fix gets a test that fails before it: Rust unit/integration tests where the logic is in Rust; UI test
  steps (`e2e/tests/ui.rs`) for interaction bugs. If a bug can't be tested automatically, say why and describe the
  manual check.
- No new dependencies without a line of justification in the report (virtualisation is hand-written, not a library,
  unless that proves unreasonable).
- Keep copy changes consistent with the vocabulary in Phase 0.

## Phase 0: shared decisions (me, before any stream starts)

Written into `docs/plans/ui-decisions.md` so all streams use the same answers:
1. **Selection model**: one selection per view held in state (`app.selection: { ids: Set<string>, anchor, focus }`),
   not DOM focus. Click selects (Ctrl/⌘-click toggles, Shift-click ranges), double-click/Enter opens the loupe,
   the grid is one tab stop (roving tabindex), selection ring distinct from pick ring and focus ring.
2. **Marks store**: flags, stars and labels live in `app.marks` keyed by file path, loaded with the day's shots
   (not with the analysis), shared by DayView, MonthView, SearchView, Loupe and undo. Cull results only carry
   verdicts (stack, blurry, misfire, eyes_closed, soft_face, suggested).
3. **Vocabulary**: photo / clip / shot (= a photo with its JPEG twin, or a clip); "pick", "reject", "unflagged";
   "suggested" (AI) is never called a pick; filters: All · Picks · Rejects · Unflagged · Rated · Suggested;
   "Show in File Explorer" (Windows) / "Show in Finder" (Mac); day name format "Sat 8 Nov 2026" / short "Sat 8".
4. **Colour roles**: amber = primary action, the user's Pick, selection and focus. Everything else neutral.
   Token list (`--accent-text`, `--faint` raised, `--control-border`, `--stage*`, `--step--2`, radii 3/6/10).
5. **Keys** (into `keys.ts` before streams start): Tab freed (panels → F7, as a non-Lightroom key; keep Lightroom's
   Shift+Tab out); Backspace no longer Back; Space = zoom in the loupe (Lightroom) and = new segment only in the
   grid while tethered; E = loupe, D = develop (no toggling); C = compare, N = survey; Home/End; Ctrl+Y / ⇧⌘Z redo;
   Esc leaves full screen; Mac menu accelerators generated from the table.

## Phase 1 (parallel)

### Stream A: selection, marks and keyboard foundation
Owns: `views/DayView.svelte`, `components/Tile.svelte`, `components/Grid.svelte`, `App.svelte` (key dispatch,
focus), `lib/keys.ts`, `lib/undo.ts`, new `lib/marks.svelte.ts` + `lib/selection.svelte.ts`, `views/MonthView.svelte`,
`views/SearchView.svelte`, `components/ShortcutsSheet.svelte`, `components/VideoPlayer.svelte` (keys only),
`app/src/cull.rs`, `app/src/library.rs` (marks in `library_day`), `src/cull.rs` (lock scope only).
Fixes: R9 (marks independent of analysis; measure outside the lock; cancel per day), R10 (focus into the viewer,
`inert` grid, Space = zoom), R11 (only text inputs block shortcuts; blur range on pointerup), R12 (Tab), R13 (click
selects; visible ring; macOS), R14 (selection by id survives filtering), R15 (`{#key}`/filter reset), R18 (marks in
loupe from month/search), R19 (video player keys), R20 (any mark overrides the automatic verdict), R21 + R7's
marks half (merge cull replies by sequence; never overwrite pending marks), the Picks/Rejects/Unflagged/Rated/
Suggested filters (R6), keyboard parity items (Backspace, overlay Esc, E/D, Z/D/R from grid, Home/End, redo, Esc
leaves full screen, filter keys), multi-select (Ctrl/⌘+A, Shift+arrows) so marks apply to a selection, per-mark
update cost (SvelteMap; `collapsed` as its own prop).
Tests: UI test steps for click-select then P on a tile, filtered flagging keeps a selection, Space/Enter in loupe,
slider then `\`, Tab leaves the grid, marks before analysis (slow-analysis test hook), marks from month view.

### Stream B: import you can trust
Owns: `views/ImportView.svelte`, `components/Inspector.svelte`, `components/StreamPreset.svelte`,
`components/ConfirmDialog.svelte`, the import section of `lib/state.svelte.ts` (`openImport`…`onImportDone`, marked
by comments), `app/src/import.rs`, `src/plan.rs`, `src/browse.rs` (card label, statuses), `app/src/tray.rs` (labels).
Fixes: R1–R4 (true "safe to format" verdict; failed-file list split card vs backup with save/copy; stop on a pulled
card or full disk with a plain message; done verdict), counts in photos and clips everywhere (button, confirm,
toast), "Sony card (S:)", space check from the ticked selection, cancel confirmation + "Stopping after this file…"
+ cancelled verdict, ETA and MB/s + stall warning, a reason chip on dimmed import tiles (passed to Tile via an
existing prop, no Tile edits), confirm sheet lists target day folders and blank video names, keep card A's result
when card B goes in, OS notification when an import finishes with the window hidden (tauri-plugin-notification),
"Show in library" as the primary done action (opens the imported day; month if several), backup-per-stream hint on
first run, no "Settings saved" toast at import start.
Tests: Rust tests in `tests/e2e.rs`/`src/plan.rs` for the verdicts, error grouping, stop-on-removed-source and
full-disk (fake writer), counts; UI test: done panel verdict and "Show in library".

### Stream H1: thumbnails and request ordering (backend + small guards)
Owns: `app/src/thumbs.rs`, `app/src/library.rs` `library_days` only if needed, `lib/state.svelte.ts` `refreshLibraries`
+ `loadDay`/`dayCache` (small named hunk), `views/SearchView.svelte` catch guard (coordinate: A owns SearchView, so
H1 sends A this one-line change instead).
Fixes: thumbnail queue newest-first with size priority, a cap and cancellation; skip prefetch on key repeat (hint to
A for the Loupe line); `libraryDays` keeps the last good list and shows "unreachable"; failed day loads not cached;
`dayCache` LRU; sequence checks for `libraryDays` and import preview loading (R16).
Tests: Rust unit tests for the queue ordering/cancel; UI test: unplugged library path shows "unreachable".

## Phase 2 (after Phase 1 merged)

### Stream C: tethering at a live event
Owns: `components/TetherBar.svelte`, `components/SegmentName.svelte`, the tether section of `SettingsSheet.svelte`,
the tether section of `lib/state.svelte.ts` (`onTetherBatch`, `refreshTether`…), `app/src/tether.rs`, `src/tether.rs`
(status only), `src/tether/usb.rs` (status only), `app/src/events.rs` (new tether events).
Fixes: R7 (batches never replace the view: append new shots into DayView through a small API Stream A exposes,
`dayView.addShots(paths)`, cull only those, no scroll unless at the bottom), R8, R17 (status: off / waiting / connected
(who) / last shot N s ago / login refused / locked / failed; never hide the bar while tethering is on; failure in red
with Open Settings), setup (every IPv4 with adapter name, last camera address marked; editable port and user; password
generated on tick with Copy and New; "waiting for login…" test line; per-brand FTP steps picker), "Show latest" toggle
(loupe follows new arrivals; F for a client view), toasts raised above the bar, pause control, shot count per segment,
segment start flash + "Segment 03 started", "No segments" → "Back to day folder", USB gaps from its report (camera
released when switched off; bar stays when FTP fails but USB works; repeated open failures reported).
Tests: tether integration tests for status events (login refused, connected); UI test with a test-only tether config:
FTP-upload a synthetic shot during the UI test, check the tile appears without the grid scrolling or losing a flag,
check segment naming survives a batch; screenshots of the tether bar and Settings for the final review.

### Stream D: develop and export
Owns: `components/DevelopPanel.svelte`, `components/CropOverlay.svelte`, `components/Zoom.svelte`, new
`components/ExportSheet.svelte`, the develop/export parts of `components/Loupe.svelte` (`flushSave`, `exportThis`,
crop/straighten handlers, before/after), `app/src/develop.rs`, `src/develop.rs` (export options; maths unchanged
unless sharpening is added to both implementations), `lib/undo.ts` (redo + drag grouping; coordinate with A, which
creates it: D adds after A merges).
Fixes: R5 (export awaits the saved edit; export added to the ordered writes), the export sheet (size presets,
quality, output sharpening if done in both maths paths or declined, destination, remember last; export picks /
selection with a progress bar), sliders (full-width layout, typed values, centre-zero track, Shift/Alt fine/coarse,
grey when zero), Auto straighten button, ±45° everywhere, crop X swap + 2:3 5:4 5:7 custom + arrow nudge,
undo one step per drag + redo, Reset with undo toast, side-by-side before/after (Y) if cheap else declined, note that
ARW edits use the embedded JPEG + show export pixel size, copy dialog with checkboxes and paste to selection.
Tests: Rust test that export uses the latest edit; UI test: drag a slider then Export immediately and compare pixels;
export sheet sizes.

## Phase 3 (after Phase 2 merged)

### Stream E: culling tools
Owns: `components/Loupe.svelte` (viewer parts: filmstrip, zoom, header), new `components/Compare.svelte`, the
suggestion logic in `src/cull.rs`, DayView toolbar counts (small hunk, A's code).
Fixes: suggestions only burst bests / top share with a distinct mark (hollow dot / "AI"), compare (C) and survey (N)
with synced zoom, burst frames in the loupe filmstrip + "reject the rest of this burst", zoom and position persist
across frames + prefetch at zoom, marks and reject dimming in the filmstrip, verdict chips and reasons in the loupe,
progress line ("412 left · 180 picks · 90 rejects"), visible auto-advance that stops at the end ("Day done"),
filmstrip windowing (±100).
Tests: Rust test for suggestion selection; UI test for compare and burst reject.

### Stream G: navigation, platform and copy
Owns: `components/Sidebar.svelte`, `components/DateTree.svelte`, `components/Titlebar.svelte`,
`views/LibraryView.svelte`, `views/SyncView.svelte`, `views/TidyView.svelte`, `app/src/platform/*.rs`,
`app/src/tray.rs` (after B), new `components/ContextMenu.svelte`, `lib/format.ts` (day name formatter).
Fixes: day number in the tree, breadcrumb Photos › Month › Day, month headings on the library home with a
keyboard-reachable month view, Devices shows the tethered camera, Windows menus at Mac parity (generated from
`keys.ts`), right-click menu on tiles (wired through a Tile prop A provides), drop a folder on the window, search box
opens Components when AI is missing, Sync label states, one "Tidy old imports (N)" item, folder names not paths in the
sidebar, Back/Forward include the loupe, all copy fixes (raw errors get a sentence and next step, undo toast wording,
Show in File Explorer/Finder, day-name format, tidy summary, "open Sync", first-run text, tray case per platform,
Updates & components naming).
Tests: UI test for breadcrumb and context menu; Rust test for menu accelerators coming from the table.

## Phase 4 (after Phase 3 merged)

### Stream F: visual system and accessibility
Owns: `styles/global.css`, `components/Toast.svelte`, visual CSS in every component (no logic changes), Tile markup
for accessibility (A's logic untouched), `components/KeyHints.svelte`.
Fixes: colour roles and tokens from Phase 0; light-theme contrast and `--faint`; `--control-border`; opaque focus;
the ★ mark styling agreed in E; tile overlay redesign (label as a bottom strip or border, format badges only when
not the day's usual kind, stars in their own place, `--step--2` minimum); tile accessibility (no nested interactive
controls: siblings; `aria-label` "DSC09811, 3 stars, Yellow label, Soft, burst of 5"; label not colour-only);
toasts always-present live region, `role=alert` for errors, pause on hover/focus, action toasts persist, F6 to focus;
import progressbar role + polite announcements; single-letter shortcuts can be switched to need a modifier
(Settings); 24px targets; loupe/develop stage tokens; day toolbar no wrapping; one scroller in sheets; radii and
surround greys.
Tests: an automated contrast check over the token pairs (small node script in `cargo xtask check`); UI test runs axe-core
on the main views if it can be loaded offline, else documented manual checks.

### Stream H2: scale
Owns: `components/Grid.svelte` (virtualised justified rows), DayView render loop (small hunk), arrow-key navigation
using cached row positions, `app/src/cull.rs` cache save only when changed.
Fixes: render only visible rows (+ overscan) on a 3,000-shot day; arrow keys without measuring every tile; cull cache
writes only on change and cached marks.
Tests: a synthetic 3,000-shot fixture (examples/fixture_card.rs) with a UI test that times opening the day and holding
Shift+P across 50 frames; targets: day interactive < 1 s, each mark < 16 ms frame.

## Phase 5: verification

1. Re-run the 10-lens review on the merged app, this time with fresh UI-test screenshots including the tether bar,
   segments, stars/labels, the export sheet, compare and the light theme; every original item checked off or listed
   as declined with the reason.
2. macOS: build and run the app on the Mac (`cargo xtask mac`), check ⌘ shortcuts, menus, click-to-select and the
   Finder wording.
3. Update CLAUDE.md, CHANGELOG, ROADMAP, the website shortcuts page; push.

## Risks

- **Merge conflicts in shared files**: mitigated by ownership and phases; the remaining shared hunks are named above.
- **Selection model change touches everything**: Stream A lands first, alone on those files, with UI tests.
- **Virtualisation breaks layout/keyboard**: last, behind the scale tests.
- **Scope creep**: anything not in the review stays out; new ideas go to ROADMAP.
- **Cost**: 9 streams; each stream is one agent; verification is one more round of 10 reviewers.
