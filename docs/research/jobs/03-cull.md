# Job 03: Cull a shoot fast

Reviewer: job lens "cull a day of 1,000–3,000 shots to a set of picks", first-time user, no docs.
Evidence: code at `shotseer-wt/REVIEW` (main 92063b1), screenshots `shots-1fbd264` (Linux UI test; `shots-92063b1` had
not appeared when this was written). Read-only; nothing was run. Known items are cited by id (R#, G#, M#, D#) and
in-flight work by stream (A2, E, F, H, H2, PIPE, V, D, G); these are not repeated as new unless the planned design falls
short for this job.

## 1. The job as the user expects it

Expectations are set by Lightroom Classic (LrC, incl. Assisted Culling), Photo Mechanic (PM), Aftershoot, Narrative
Select and FilterPixel (sources: `docs/research/best-in-class-2026-11-27.md` [7b][9][12][14][15][16][17b]).

1. **Open the day** and start at once. The grid is usable in about a second; hints fill in later, without moving
   things under the cursor. A visible line says how far the analysis has got.
2. **See the structure**: bursts/brackets grouped (Narrative Scenes, Aftershoot duplicate groups), each with its
   suggested best frame, plus how many groups and frames there are.
3. **Pick a pace**: grid for a fast first pass, or loupe for one photo at a time. Auto-advance on (LrC Caps Lock, Photo
   ▸ Auto Advance; Capture One "Select next"), visibly.
4. **Mark**: P / X / U, 0–5, 6–9. One key, one result, every time (P sets a pick in LrC; `` ` `` toggles).
5. **Work through bursts**: step through every frame of a burst, compare two or more side by side (LrC C/N, Aftershoot
   Survey), keep one, then "reject the rest" (Aftershoot/Narrative).
6. **Check focus/eyes**: zoom to 100% where you click, pan by dragging, zoom stays put as you step (LrC, PM); face/eye
   close-ups (Narrative Close-ups, LrC 15.4 Faces panel, Capture One 16.9).
7. **Use the hints without trusting them**: Soft / Misfire / Eyes closed with a reason ("a warning, not a verdict",
   Narrative [16]); review all suggested rejects in one place, reject them in bulk or overrule them.
8. **Know progress**: "412 left · 180 picks · 90 rejects", always on screen.
9. **Undo** any mistake, including a bulk one, in one step, and see what was undone.
10. **Finish**: a clear "done" state, the picks shown, and certainty that Lightroom will see them (or Export picks).

## 2. Walkthrough (what happens today, main 92063b1)

**Open the day.** `DayView.svelte` loads shots (`app.loadDay`) and starts `cullDay` in parallel. While it runs, the
toolbar shows only "Analysing…" (no count, no ETA; screenshot `12-mark-while-analysing.png`, tiles still grey). Until
the reply arrives, `cull` is empty, so **no burst is collapsed: every frame of the day is in the grid**. When the
reply lands, `unfiltered` (lines 109–116) drops every non-best burst frame at once: the grid reflows, the scroll
position moves, and a focused non-best tile is unmounted. Then faces run (`measure_faces_later`, `cull-faces` event →
`analyse()` again), the ranking changes (`src/cull.rs` `rank`: eyes, face sharpness, face quality) and **the frame
that stands for a burst can switch** a second time. The "Suggested rejects N" button appears only once the count is
non-zero, so the filter bar also changes width late.

**See the structure.** The toolbar reads "15 photos · N bursts · 0 picks · 0 rejects". A collapsed burst is a single
tile with a small "×5" badge top-left (`Tile.svelte` 56–58; `tabindex=-1`, mouse only). S expands **every** burst in the
day (`keys.ts` `bursts`, `DayView` 169). Brackets are a separate `StackKind::Bracket` in `src/cull.rs`, but the DTO
(`app/src/cull.rs` `CullDto`) has no kind, so they collapse and read as bursts. The UI test's fixture card has no
bursts (screenshot `06-day.png`: 15 tiles, no ×N badge, all 15 carry the amber ★), so none of this has ever
been on a screenshot.

**Pace and marks.** In the grid, click opens the loupe (R13, A2). Keys act on the DOM-focused tile (`targetIn`).
P/X **toggle** (`markKeys` `flag()`: P on a pick clears it), and `e.repeat` isn't ignored, so a held P flickers
pick/unpick. Auto-advance exists two ways: Shift+P/X/U/digits, and Caps Lock (`advance()` reads
`getModifierState("CapsLock")`); neither is visible anywhere except the Ctrl+/ sheet. The grid's hint bar (`KeyHints`,
`DayView` 228) is placed after the last tile, so on a 3,000-shot day it is thousands of rows down. In the loupe, the
hint bar shows zoom · P pick · 0–5 · 6–9 · shortcuts (`Loupe.svelte` 377; screenshot `07a`), with no X, U, ←/→ or
auto-advance. The loupe's list is the grid's `ordered` at the moment it opened, i.e. **only the burst representatives
when collapsed**, and → past the last photo wraps to the first (`go()` uses modulo).

**Bursts.** No way in the loupe to see the hidden frames (E: burst frames in filmstrip). Marking a collapsed burst
marks only its representative; the other frames stay unflagged and unseen. A pick or reject made on a hidden frame
(while expanded) is invisible once collapsed: the tile shows only its own marks. No compare (E: C).

**Zoom.** Z or a click zooms to 100% at the point (`zoom()`), loading an 8192 px re-encode ("Loading full size…", G2).
A second click unzooms, so the mouse can't drag to pan: panning is by scrollbars, trackpad, wheel (vertical) or
Shift+wheel (horizontal, undiscoverable). Stepping resets zoom (E: persistence). No face/eye close-up (G13, E).

**Hints.** One chip per tile, in priority misfire > soft > eyes closed > soft face (`Tile.svelte` 47–52). The reason
("softer than the rest of its stack", "eyes closed (2 of 3 faces)") is only in the `title` tooltip: hover with a delay,
never for keyboard users, never in the loupe. Once you flag a shot the chip disappears, so the reason goes with it.
"Suggested rejects" lists unflagged shots with any verdict (`DayView` 123); there is no bulk action, and a false
positive you decide to keep (unflagged or rated) stays in the list and the count forever. D3 is respected (nothing
dims or counts as a reject), and A1's `automatic_verdict_is_not_a_reject` proves it.

**Progress.** Toolbar counts are bursts, picks, rejects. "Unflagged" has no count; nothing says "left". The loupe's
"3 of 15" is a position. Nothing marks the end of the day.

**Undo.** Ctrl/⌘+Z pops one step per file (`marks.set` pushes one undo per shot; `undo.ts` keeps 200). Toast: "Undone:
label Yellow (DSC09811.ARW)" (screenshot `06-day.png`). Undo doesn't take you to that photo. No redo for marks yet.

**Finish.** Flags, stars and labels go to XMP sidecars as you mark (`XmpSettings::default` `sidecars: true`, raws
only), but the day view never says so, nor that Lightroom must "Read Metadata from Files" for photos it already has,
nor that JPEG-only shots get no sidecar. No "done" state, no Export picks (D's export sheet is planned).

## 3. Findings

Severity: **High** = loses or hides marks, or stalls the cull; **Medium** = slows the job or needs guessing; **Low** =
polish. "Owner" names the stream whose files it touches, "new" when no stream covers it.

| id | sev | problem | evidence | concrete fix | owner |
|---|---|---|---|---|---|
| J3-01 | High | **The grid regroups under the user when analysis replies.** Before `cullDay` returns every burst frame is shown; when it returns, non-best frames vanish at once: layout jumps, scroll moves, a focused non-best tile is unmounted and the next P/X does nothing (same failure class as R14, but triggered by analysis, not filtering). On 3,000 shots the user is already culling by then. | `DayView.svelte` 75–83, 109–116; screenshot `12` (marking while "Analysing…") | Never change grouping under the user. Either group from the first paint with a cheap time-only rule (`taken_ms` gaps ≤ `max_gap_ms`, which the shots already carry), refining only the best frame later, or keep frames expanded and show a pill "212 bursts found · Group them (S)". When a burst collapses, move focus/selection to its representative (D1 focus by id). | E (+A2 for focus by id) |
| J3-02 | High | **A pick can disappear into a collapsed burst.** The faces pass re-ranks `best`, so the tile standing for a burst switches; a pick made on the old representative is now hidden behind an unflagged frame. The same happens for any mark made while expanded. The burst tile shows only its own marks. | `app/src/cull.rs` `measure_faces_later` → `cull-faces` → `DayView` `analyse()`; `src/cull.rs` `rank()` (eyes, face, aesthetics); `Tile.svelte` 43–58 | The representative is the user's pick in the burst if any, else the machine's best; once shown, it doesn't change in the session. Badge summarises the burst: "×5 · 1 pick · 3 rejects" (and "×5 · all reviewed"). | E |
| J3-03 | High | **Collapsed by default means the machine decides which frames get looked at.** The loupe walks `ordered` (representatives only), so → never visits 80% of a burst-heavy day. The best-frame rule matches the owner's own picks 45.5% of the time (`src/cull.rs` comment at `rank`), so more than half the bursts show a frame the user wouldn't have chosen, and they don't know there's a choice. "Unflagged" shows the hidden frames (non-"All" filters don't collapse), which is inconsistent. | `DayView.svelte` 109–125, 223; `Loupe.svelte` filmstrip from `v.list`; `src/cull.rs` ~398 | E's "burst frames in the filmstrip" must also define **navigation**: in the loupe, → steps through every frame of the current burst before leaving it (or ↓/↑ enter/leave, like Narrative Scenes), the filmstrip groups a burst's frames under one bracket, and the frame counter reads "Burst 3 of 5 · frame 2 of 7". Same grouping rule in every filter. | E |
| J3-04 | High | **Brackets are handled as bursts.** `StackKind::Bracket` is found but not sent; a bracket collapses to its "sharpest" frame, is labelled a burst, and its under/over-exposed frames can get "softer than the rest of its stack" and land in Suggested rejects, inviting the user to reject the HDR source frames. | `src/cull.rs` 320–330, 433–438; `app/src/cull.rs` `CullDto` (no kind); `Tile.svelte` title "Show all N frames of this burst" | Send `kind` in `CullDto`; label "Bracket ×3"; no best frame and no relative-sharpness verdicts inside a bracket; P on a collapsed bracket picks all its frames; "reject the rest" disabled for brackets. | E (DTO in `app/src/cull.rs`), V for the rule |
| J3-05 | High | **Bulk marks are undone one file at a time.** `marks.set` pushes one undo step per shot; once A2 makes marks apply to the selection (D1), selecting 140 suggested rejects and pressing X then Ctrl+Z restores **one**. Nothing in A2/E/ADR 0010 groups them. There is also no visible way to act on all suggested rejects (Ctrl/⌘+A in that filter isn't discoverable). | `lib/marks.svelte.ts` 56–63; `lib/undo.ts`; ADR 0010 (no grouping); plan A2/E | `marks.setMany(shots, m)` = one undo step ("Rejected 140 photos"), one toast with an **Undo** button. In the Suggested rejects filter, a secondary (not amber, D7) button "Reject these 140…" that confirms in place and is undoable in one step; same for "reject the rest" (E). | A2 (marks on selection) + E |
| J3-06 | Medium | **Suggested rejects never reach zero.** A false positive the user keeps (unflagged, or rated 3★) stays in the filter and its count, so the list can't be "done"; the only way to clear it is to Reject or Pick, which pushes users to reject to tidy the list. | `DayView.svelte` 123, 155 (`!m.flag && suggestedReject`) | Count and list only *unreviewed* hints: drop a shot once it is rated or labelled, and offer U-in-this-filter = "Not a reject" (kept in `.shotseer`, never XMP, so D3's "nothing extra goes to Lightroom" holds). Needs a one-line D3 addendum. Count wording: "Suggested rejects 37 to review". | new (D3 addendum) → E |
| J3-07 | Medium | **Reasons are hover-only and vanish once flagged.** One chip shows even when several verdicts apply; the reason is a `title` tooltip (no keyboard, no touch, nothing in the loupe); flagging hides the chip. | `Tile.svelte` 47–53 | E's "verdict chips in the loupe" should show **all** verdicts with their reason text (as in `src/cull.rs` reasons) and keep them visible (muted) after the user flags. Grid: aria-label via F. Eyes closed/soft face: outline the face(s) concerned (G13). | E, F |
| J3-08 | Medium | **P and X toggle, and key repeat flickers.** P on a pick clears it; LrC's P sets (`` ` `` toggles). A double-tap or held P alternates pick/unpick; Caps-Lock auto-advance makes a stray second P land on the next frame anyway. Not listed as a departure in ADR 0011. With D1 multi-selection a toggle on a mixed selection is ambiguous. | `lib/marks.svelte.ts` 122, 129–130; `keys.ts` 71–72 ("again: clear it"); ADR 0011 | P/X/U set idempotently (as LrC); `` ` `` stays the toggle; ignore `e.repeat` for flag/label keys. If the toggle is kept, list it in ADR 0011 and define mixed-selection behaviour. | A2 |
| J3-09 | Medium | **S opens every burst in the day**; LrC's S toggles the selected stack. Per-burst expand is a 26 px "×5" badge with `tabindex=-1` (mouse only). For 300 bursts the user can only have all open or all closed from the keyboard. | `keys.ts` 66; `DayView.svelte` 169, 196; `Tile.svelte` 56–58 | S = expand/collapse the focused burst, Shift+S = all; the badge becomes a real sibling button (F's nested-control fix). Hint "S burst". | A2 (keys), E |
| J3-10 | Medium | **Auto-advance is invisible and Caps-Lock-only as a mode**; the Shift variants aren't in any hint bar; the loupe hints omit X, U and ←/→; the grid hints sit after the last tile (unreachable on 3,000 shots); in the loupe → wraps from the last photo to the first. On the Mac, users who set "Use Caps Lock to switch to and from ABC" (common for bilingual typists) can't use Caps Lock at all. | `marks.svelte.ts` 87–95; `DayView.svelte` 228; `Loupe.svelte` 285, 377; screenshots `07a`, `13`, `14` | E's "visible auto-advance": a clickable toggle in the loupe bar and grid toolbar ("Auto-advance", state shown; Caps Lock mirrors it), its own setting, so it works without Caps Lock. Loupe hints: P · X · U · 0–5 · ← → · Z · C. Hint bars pinned to the bottom of the pane (F). Stop at the end with "Day done" (E), never wrap. | E, F |
| J3-11 | Medium | **No "how many left".** Toolbar: bursts · picks · rejects; Unflagged has no count; loupe "3 of 15" is a position. | `DayView.svelte` 147–158, 187; `Loupe.svelte` 345 | E's progress line must count **frames** (hidden burst frames included), define "left" as unflagged and unseen-burst frames, show in grid and loupe, and make each number a click target for its filter ("412 left" → Unflagged). | E |
| J3-12 | Medium | **Analysis gives no progress and a silent second wave.** "Analysing…" only; faces fill in later with no signal, so the user can't tell whether "Eyes closed" hints are complete before trusting the Suggested rejects list. | `DayView.svelte` 188; `app/src/cull.rs` 23–51 | A `cull-progress` event: "Checking focus 1,240 of 3,000" → "Checking faces 400 of 3,000" → "Hints ready" (fades). Suggested rejects shows "(faces still being checked)" until then. | E + PIPE (event in `app/src/events.rs`) |
| J3-13 | Medium | **Zoom fights the mouse.** Click toggles, so dragging to pan isn't possible; horizontal pan needs Shift+wheel or a trackpad (Windows mouse users stuck); zoom resets per frame (E plans persistence); 100% waits for an 8192 re-encode (G2/T7); no "zoom to the face". | `Loupe.svelte` 289–304, 363, 411–412 | Drag pans, click without movement toggles (LrC, PM); hold Space = temporary 100% (LrC); E's persisted zoom keeps the same point *relative to the main face* when frames differ slightly; Z with faces present centres on the main subject's eyes (V's FaceSet). | E (viewer), PIPE (speed) |
| J3-14 | Medium | **Compare (planned, E) depends on a selection.** If C needs the user to multi-select frames first (A2), comparing a burst becomes click, expand, ⌘-click × N, C. | plan E "compare view (C) for the selection or a burst" | C on a collapsed burst (or on any frame of one) opens compare of the whole burst, suggested frame marked with the hollow dot; ←/→ change the candidate, P picks it, one key "pick this, reject the rest" (Shift+P in compare), with one undo step (J3-05). | E |
| J3-15 | Medium | **Finish line missing; the Lightroom hand-off is silent.** No done state; flags reach XMP only for raws (JPEG-only shooters' picks never reach LrC, which reads embedded XMP for JPEGs, CLAUDE.md "Known facts"); LrC doesn't re-read changed sidecars for photos it already has until "Read Metadata from Files". The user can't "finish knowing what's picked" in Lightroom. | `src/config.rs` `XmpSettings` (raws); `DayView.svelte` (no state); `SettingsSheet.svelte` 52 | E's "Day done": "All 2,412 photos reviewed · 180 picks · 1,020 rejects. Picks are in the Lightroom sidecars." + Show picks · Export picks (D) · a one-line LrC note ("Already in Lightroom? Select them and choose Metadata ▸ Read Metadata from Files"). Write embedded XMP or say "JPEGs: not sent to Lightroom" plainly. | E, D, new (JPEG XMP) |
| J3-16 | Medium | **Grid speed at 3,000 for the cull's own keys.** ↑/↓ reads `getBoundingClientRect` of every tile per press; every tile is mounted (G4); H2 budgets only "held Shift+P across 50 frames". | `App.svelte` 64–81; plan H2 | Add held ↓ and held → (grid and loupe) at 3,000 shots to H2's budget (< 16 ms per step), and loupe step with burst navigation (J3-03) to PERF T-targets. | H2, PERF |
| J3-17 | Low | **Undo doesn't show what it undid.** Focus stays where it is; the toast names a file ("label Yellow (DSC09811.ARW)"); no redo for marks. | `App.svelte` undo handler; screenshot `06`, `07a` | Undo moves the selection/loupe to the photo it changed; wording "Undid Yellow label on DSC09811" (G's copy sweep); Ctrl+Y / ⇧⌘Z redo for marks too (D4). | A2, G |
| J3-18 | Low | **Filters stop at "Rated".** No ★≥N or label filter (LrC's attribute bar), so a second pass ("my 3★+", "the Yellows") needs smart collections. | `DayView.svelte` 28–30 | Rated becomes a small menu (★1+ … ★5, each label); stays in-day. Filter keys stay deferred. | new (or LIB collections link) |
| J3-19 | Low | **Return from the loupe lands by index, not by photo.** `tiles[lastIndex]` after a filter changed the list (Unflagged + flags made in the loupe) focuses a different shot. | `App.svelte` 37–48 | Covered by D1 (loupe photo = selection focus, by id); confirm in A2's test "loupe in Unflagged, flag 3, G". | A2 |
| J3-20 | Low | **Burst culling is untested on screen.** The UI fixture has no bursts (`06-day.png`: no ×N, every tile ★), so collapse, best frame, reflow (J3-01), representative switch (J3-02) and reject-the-rest have no screenshot or step. | `e2e/tests/ui.rs` `library_day`; `examples/fixture_card.rs` | Add a burst + a bracket to the fixture (`perfcard --bursts` exists) and steps for J3-01/02/04 and E's reject-the-rest. | E, T |
| J3-21 | Low | **The amber ★ on (nearly) every tile** (`06-day`: 15/15) reads as a rating or a pick; known (review "The ★ suggestion", D3). Confirm E's hollow dot also applies in the loupe/filmstrip/compare, and that without a taste model the top share (not every good single) is suggested. | `Tile.svelte` 52; `app/src/cull.rs` 139–160 | As planned (E); add the loupe and compare. | E |

## 4. The three changes that would most improve this job

1. **Make bursts stable and honest (J3-01–04, J3-14).** Group from the first paint and never regroup under the user;
   the burst tile follows the user's own pick and summarises its marks ("×7 · 1 pick · 5 rejects"); the loupe steps
   through every frame of a burst; C compares a burst in one key; brackets are their own thing. Today the fastest
   path through a day only ever shows the machine's choice, which agrees with the photographer less than half the
   time, and can hide a pick the user made.
2. **One visible culling loop with a finish line (J3-10, J3-11, J3-15, J3-08).** An on-screen Auto-advance toggle
   (not only Caps Lock), idempotent P/X, a progress line that counts frames ("412 left"), and a "Day done" state that
   says where the picks went (Lightroom sidecars, what Lightroom must do, JPEG caveat) with Show / Export picks.
3. **Hints you can act on and overrule (J3-05, J3-06, J3-07, J3-12).** Reasons as visible text in grid and loupe,
   analysis progress including the faces pass, "Reject these N…" with a single undo step, and a way to dismiss a false
   positive so Suggested rejects can reach zero. That is what makes the automatic hints trustworthy rather than a
   list to second-guess (Narrative's "warning, not a verdict"; FilterPixel shows why).
