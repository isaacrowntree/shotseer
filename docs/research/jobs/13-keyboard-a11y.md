# Job 13: work fast without the mouse, and with assistive tech

Reviewer 13 of 14. Code: `siftshot-wt/REVIEW` at main 92063b1 (frontend `app/frontend/src`). Screenshots: `shots-1fbd264`
(06-day, 07-viewer, 02-import viewed; `shots-92063b1` had not appeared). Read-only review; nothing built or run.
Already in flight and not re-reported: R10–R14, D1/D4/D5, M8/M23/M24 (A2); tokens, contrast, tile aria-label,
toast live region, progressbar, 24px targets (F); menus from the key table, keyboard-reachable month view (G). The
same goes for the UI review's "Accessibility" and "Keyboard parity" bullets (`docs/research/ui-review-2026-11-26.md` §2)
and the Mac review's note on WebKit's Tab behaviour (`mac-review-2026-11-27.md` l.77). Where an in-flight design
**won't** satisfy this job, the finding says so.

## 1. The steps each user expects

**(a) Lightroom / Photo Mechanic veteran, keyboard only, Windows and Mac**
1. Card in → Ctrl/⌘+Shift+I (Lightroom's Import; Photo Mechanic's Ingest is Ctrl/⌘+G) → untick rejects with a key →
   type the shoot name → Enter (or Ctrl/⌘+Enter) imports.
2. G to the grid, arrows to move, P/X/U, 0–5, 6–9, Shift or Caps Lock to auto-advance, E/Space for the loupe,
   ←/→ in the loupe, Z for 100%, `\` before/after, Ctrl/⌘+Z to undo.
3. Ctrl/⌘+Shift+E exports, then a key reveals the file (Lightroom ⌘R / Ctrl+R "Show in Finder/Explorer").
4. Ctrl/⌘+F to find (Lightroom's text filter, every Mac app's Find); Alt+← / ⌘[ to go back.
5. Finds every shortcut inside the app: hint bars, menus showing accelerators, Ctrl/⌘+/ (Lightroom) or F1/Help.
6. Photo Mechanic users expect T to tag, digits for **colour classes** and Ctrl/⌘+digits for **stars** (Camera Bits:
   [Color Class Ratings](https://docs.camerabits.com/support/solutions/articles/48001142942),
   [Star Ratings](https://docs.camerabits.com/support/solutions/articles/48001143067)). Photo Mechanic lets the user
   choose which one the bare digits do (Preferences › Accessibility; custom keyboard snapshots since 2026.01,
   [Custom Keyboard Shortcuts](https://docs.camerabits.com/en/support/solutions/articles/48001271746)).

**(b) Screen reader / Full Keyboard Access / high contrast / large text / reduced motion**
1. Hears "Sony card inserted, Import it" and can act on it without hurrying.
2. Tabs or uses landmarks to reach the import list, hears each shot's name and whether it's ticked, ticks or unticks it,
   names the folder, imports, hears progress at intervals and then the verdict ("safe to format").
3. Opens a day and hears "Fiesta del Sol, 15 photos". Moving through the grid, hears "DSC09813, Pick, 3 stars,
   Yellow, 3 of 15". Pressing P, hears "Pick".
4. In the loupe, hears each photo as it steps. Opens Edit and uses sliders that read their value in units, with a
   keyboard way to reset them.
5. Exports and hears "Exported DSC09813.jpg, Show in File Explorer", then reaches that action.
6. Windows Contrast themes (forced colours) and macOS Increase Contrast keep every state visible: pick, reject,
   focus, selection, current filter, label. Text scales to 150–200% without overlap. Reduce Motion is honoured.

## 2. Walkthrough (keyboard only, against the code)

**Import.** A card arrives: `state.svelte.ts:327` toasts "Sony card inserted. [Import it]". The toast is
`role=status`, so it's announced, but it auto-hides and nothing focuses the action. F's "action toasts persist, F6
focuses" fixes the timing, but F6 is the loupe's filmstrip key (`keys.ts`, `filmstrip`) **and** Lightroom's: see J13-06.
On Windows there's no Import key at all: the title-bar File menu item has no `keys`, and only `macos.rs` binds ⇧⌘I,
outside the table. G will generate menus from the table, but the table has no `import` entry to generate from.
In the import view, Tab passes the toolbar and then every tile (until A2's roving tabindex lands). X toggles the focused
tile's tick (`import-toggle`), but no hint bar in ImportView says so. Its only mention is the tick's mouse-over
`title="Include in import (X)"`. A screen reader can't tell ticked from unticked, because the `role=checkbox` tick is
nested inside the tile `<button>` (`Tile.svelte`, the `.pick` span) and buttons' children are presentational. The
day-level checkbox is correct (`ImportView.svelte:66`, tabindex 0, Space/Enter, `mixed`). The folder-name inputs are
labelled. Enter in a name field does nothing, so reaching Import means Tabbing on through the grid into the Inspector.
The confirm sheet is a real modal `<dialog>` with Cancel first (a safe default). Progress has no role or
announcements (F has this in flight), and the done verdict isn't in a live region (only `d.stopped` is `role=alert`).

**Cull.** Sidebar → date tree: `<details>/<summary>` work by keyboard. The month link is `role=link tabindex=-1`, so it's
mouse-only (G has this in flight). In the day grid, the first arrow press focuses tile 1 even with nothing focused
(`App.svelte` `moveFocus`), which is good. P/X/U, 0–5, Shift/Caps Lock advance, 6–9, `[ ]` and `` ` `` all match
Lightroom (`keys.ts`). Gaps:
- The grid's arrow handler is active wherever focus is (scope `grid` = "not in the loupe"). ←/→ on the
  Picks/Rejects segmented control, or ↓ in the open title-bar `role=menu`, jumps focus into the photo grid.
- The day's hint bar is rendered **after the last tile** (`DayView.svelte:228`), so on a real day it's off screen
  (06-day.png shows it below the fold).
- The screen reader hears nothing when a mark is set: the chip changes inside the focused button and nothing is
  announced.
- Under NVDA (browse mode is the default for web content), P, X, U and 1–6 are NVDA's own quick-navigation keys
  (paragraph, checkbox, unvisited link, heading levels). The app never receives them, because the grid is plain
  buttons rather than a widget role that switches NVDA to focus mode.
In the loupe, ←/→ step, but the title "DSC09813 · 3 of 15" isn't announced. The filmstrip is `role=listbox` whose
options are all `tabindex=-1`, so it's an unreachable, empty-feeling listbox. Clips: VideoPlayer handles J/K/L, M,
`,` `.` `<` `>`, Home/End, ↑/↓ and digits itself (`VideoPlayer.svelte:230`). None of them are in `keys.ts`, so the
Ctrl/⌘+/ sheet doesn't list them. The player's controls fade to `opacity:0` while focused.

**Edit / export.** The sliders are labelled `<input type=range>` (good). They have no `aria-valuetext` (exposure reads
"0.35", not "+0.35 EV"), and reset is double-click only. Crop is pointer-only (`CropOverlay.svelte`, everything
`role=presentation`). D plans "arrow nudge" and typed values. Ctrl/⌘+Shift+E exports and toasts
"Exported … [Show]", which has the same reachability problem as above, and there's no Show-in-folder key (M24 covers
⌘R on the Mac only).

**Find.** Search sits only in the sidebar, with no Ctrl/⌘+F. While the AI component is missing, the field is
`disabled`, so a screen-reader or keyboard user can't focus it or learn why (the reason is only in the placeholder).
Navigating to a view (day, search results) never moves focus or announces the new page: `#main` has
`tabindex=-1` but is only scrolled, never focused. Back/Forward are Alt+← / ⌘[.

**Discoverability.** Ctrl/⌘+/ opens a good grouped sheet from the one table. It's `role=dialog aria-modal=false`
and doesn't take focus, so a screen reader never hears it open, and its Escape capture steals Esc (A2 has this in
flight). Hint bars and kbd chips on buttons (loupe header, tether bar) are good, and better than Lightroom's. There's
no F1 and no `?`.

**Platform and AT settings.**
- *Forced colours / Increase Contrast:* there is no `forced-colors` or `prefers-contrast` CSS anywhere
  (`rg` finds none). Pick ring (`box-shadow`), current filter (`.seg [aria-pressed]` background + shadow), current
  sidebar item (`inset box-shadow`), colour-label badge (background only) and the custom switch (`appearance:none`
  + backgrounds) all vanish under Windows Contrast themes.
- *Text size:* everything is rem, but nothing can change the root size. Tauri's zoom hotkeys are off and Ctrl/⌘+= is
  "bigger thumbnails". macOS has no system text size that reaches a WKWebView. Hard-coded pixel offsets
  (`ImportView` `.day-head { top: 63px }`, titlebar 40px, sidebar 240px, develop 300px) will overlap once text grows.
- *Reduced motion:* honoured globally (`global.css` last rule kills animations and transitions). Satisfied.
- *Mac (both users):* ⌥ as the WCAG 2.1.4 modifier won't match, because `matches()` compares `e.key` and ⌥P
  produces "π". On German and Nordic layouts, `[ ] \ =` need AltGr, which Windows reports as Ctrl+Alt, so `matches()`
  rejects rate-up/down, Before and Bigger. Non-Latin layouts (Cyrillic, Greek, Hebrew) get no letter shortcuts at all.
- *Windows menus:* HTML menus with `role=menu` but no arrow keys, no Alt/F10 to reach the menu bar and no access keys.
  Narrator and NVDA announce "menu", the user presses ↓, and the grid moves instead.

## 3. Findings

| id | sev | problem | evidence | fix | stream |
|---|---|---|---|---|---|
| J13-01 | High | NVDA/Narrator browse (scan) mode swallows P, X, U and 1–6 (NVDA quick-nav: paragraph, checkbox, unvisited link, headings), so a screen-reader user can't cull at all. D1's roving tabindex alone won't fix it: the grid needs a widget role so NVDA switches to focus mode. | `Tile.svelte` (plain `<button>`), `Grid.svelte` (plain div); D1 names no role | Grid = `role=listbox aria-multiselectable=true` (or `role=grid`), tiles = `role=option` with `aria-selected`, roving tabindex. No interactive children (the stack ×N and import tick become keys: S and X, already in the table). Add this to D1 and test with NVDA and Narrator on Windows. | A2 (+F markup) |
| J13-02 | High | Nothing is announced when you flag, rate, label, step in the loupe or change view, so the screen-reader user works blind. F's live region covers toasts only. | `marks.svelte.ts` `markKeys` (no announcement), `Loupe.svelte` `#viewer-title` not live, `App.svelte` `page` effect only scrolls | One app-wide polite `announce()` (the same region as F's toasts but separate text). Mark: "Pick", "3 stars", "Yellow label", "Rejected, next: DSC09814". Loupe step: "DSC09814, 4 of 15, Pick, 3 stars". View change: focus the view's `h1` (tabindex -1) or announce "Fiesta del Sol, 15 photos, 0 picks". | F + A2 |
| J13-03 | High | No forced-colours or Increase Contrast support: Pick, current filter, current sidebar item, colour label and switches vanish under Windows Contrast themes. Pick and focus are both 2px amber rings. | no `forced-colors` / `prefers-contrast` in `app/frontend/src`; `Tile.svelte` `.flag-pick` box-shadow; `global.css` `.seg`, `.switch`; `NavItem.svelte` inset shadow | `@media (forced-colors: active)`: use `outline`/`border` (kept) instead of shadows and backgrounds for state; `forced-color-adjust:none` only on the colour-label swatch, plus a text or letter form for it; `Highlight` for selection. Respond to `prefers-contrast: more`. Add a forced-colours screenshot to Wave 5. | F (extend) |
| J13-04 | High | No way to enlarge the UI text (low vision): no setting, Tauri zoom hotkeys off, Ctrl/⌘+= taken by thumbnails, no OS text size reaches the webview on the Mac. Fixed pixel offsets would break at 150%+. | `global.css` (rem but fixed root); `ImportView.svelte` `.day-head{top:63px}`; `App.svelte` 240px column; `DevelopPanel` 300px | Settings › "Text size" (100–200%) setting the root font size (Lightroom has Preferences › Interface › Font Size), plus View ▸ Text Size in the menus. Replace pixel offsets with sticky stacks or measured heights. Test at 200% (WCAG 1.4.4). | F (new item) |
| J13-05 | High | The WCAG 2.1.4 "need Alt/⌥" mode won't work on the Mac (⌥P gives `e.key` "π"). On Windows, AltGr punctuation (`[ ] \ =` on German and Nordic layouts) arrives as Ctrl+Alt and matches nothing. Non-Latin layouts get no letter keys. | `keys.ts` `matches()` compares `e.key.toLowerCase()` and requires exact `ctrlKey/altKey` | Match letters by `e.code` whenever ⌥/Alt is involved (and as a fallback when `e.key` isn't Latin). Treat Ctrl+Alt with an AltGr character as no modifier (`e.getModifierState("AltGraph")`). Add a UI-test step with a German layout. | A2 |
| J13-06 | Med | F's plan says "F6 focuses toasts", but F6 is already the filmstrip (Lightroom's key), so the design collides. Toast actions ("Import it", "Show") stay unreachable. | `keys.ts` `filmstrip` F6; plan Stream F | Keep F6 = filmstrip. Give each toast action its own table key: Import from card = Ctrl/⌘+Shift+I (both OSes; today only `macos.rs` has it); Show in Explorer/Finder = Ctrl/⌘+R (Lightroom, M24 for both OSes). The toast shows the kbd chip and stays while it has an action. | F + A2 |
| J13-07 | Med | Grid keys are active wherever focus is: ←/→ on the filter segmented control or ↓ in an open title-bar menu jumps focus into the grid. Keyboard and AT users expect arrows to move within the control they're on. | `App.svelte` `keydown` scope `grid = !app.viewer`; `move` handler ignores target; `Titlebar.svelte` `role=menu` without arrow handling | Pass arrows on when focus is inside `[role=menu], [role=group].seg, [role=radiogroup], nav, aside, summary`. Make `.seg` filter groups radio groups with arrow keys. Implement the APG menubar for the Windows title bar (Alt/F10 focuses, ←/→ menus, ↑/↓ items, access keys, Esc returns focus). | A2 (keys) + G (menus) |
| J13-08 | Med | Not every key is in "the one shortcut table": VideoPlayer's J/K/L, M, `,` `.` `<` `>`, ↑/↓, Home/End (and Shift+digits once A2 lands) are hard-coded, so the help sheet, hint bars, site and menus never show them. | `VideoPlayer.svelte:230` (`key()`), CLAUDE.md "Never hard-code a key elsewhere" | Add a `video` scope to `keys.ts` and bind the player through `bind()`. Add a KeyHints row in the player. `check` should fail on hard-coded `e.key ===` in components. | A2 |
| J13-09 | Med | Discoverability gaps: the day's hint bar sits after the last tile (off screen on real days). The import view has no hint bar (X untick is only a mouse-over title). The help sheet doesn't take focus, so a screen reader never hears it open. No F1 or `?`. | `DayView.svelte:228`; `ImportView.svelte` (no KeyHints); `ShortcutsSheet.svelte` (no focus); 06-day.png | Pin hint bars in a sticky status strip (as the loupe footer does). Add an import hint bar (X tick/untick, Ctrl/⌘+Enter import). The sheet focuses its heading and returns focus on close. Add F1 (Windows) and `?` as aliases for help. | A2 + F |
| J13-10 | Med | Screen readers can't tell ticked from unticked shots in import: the `role=checkbox` tick is inside a `<button>`. F's planned label example ("DSC09811, 3 stars, Yellow label, Soft, burst of 5") lists neither the import tick nor the flag. | `Tile.svelte` `.pick` span inside `button.tile`; plan Stream F | The tile label must carry every state: "DSC09811, ticked for import / already in library", "Pick" or "Rejected", stars, label, verdict, "burst of 5, collapsed". With J13-01, use `aria-selected` for selection and put the tick state in the label (or `aria-checked` on an option in a separate import listbox). | F + A2 |
| J13-11 | Med | Nothing finishes import by keyboard: no Import key, Enter in the folder-name field does nothing, and the done verdict ("safe to format") isn't announced or focused. | `ImportView.svelte` inputs; `Inspector.svelte:118` button, verdict not live (only `d.stopped` alert) | Ctrl/⌘+Enter = Import (in the table, shown on the button). Enter in a name field moves to the next name, or to Import from the last one. On done, focus the verdict heading and announce it (politely, or as an alert when not safe). | B2 + A2 |
| J13-12 | Med | No Find key, and search is `disabled` without the AI component, so a keyboard or screen-reader user can't reach it or learn why. | `Sidebar.svelte` `disabled={!app.ai.available}`; no `find` in `keys.ts` | Ctrl/⌘+F focuses search (Lightroom's text filter and the OS convention). Use `aria-disabled` + `aria-describedby` "Needs the local AI component: Enter to install" instead of `disabled` (G already plans "opens Components"). | A2 (key) + G |
| J13-13 | Med | Photo Mechanic veterans' muscle memory does the wrong thing silently: their digits apply colour classes and Ctrl/⌘+digits apply stars; here digits rate, Ctrl/⌘+digits do nothing (and on the Mac ⌘1/⌘2 switch Photos/Videos), and T does nothing. ADR 0011 compares only Lightroom (it says it hasn't compared Capture One). | `keys.ts` `rate`/`label`; `macos.rs` View ⌘1/⌘2; ADR 0011 Consequences | Settings › "Keyboard: Lightroom (default) / Photo Mechanic" preset in the same table (a second `combos` set), shown in the help sheet header. At minimum, map T → pick toggle and note PM differences on the site. Record this in ADR 0011. | new (A2 follow-up, ADR) |
| J13-14 | Low | Loupe filmstrip is a `role=listbox` with no focusable option: screen readers announce an empty or unreachable list. | `Loupe.svelte:384–387` (all `tabindex=-1`) | Either `aria-hidden` it (←/→ already step and the step is announced, J13-02) or give it a roving tabindex. | E (owns filmstrip) |
| J13-15 | Low | Develop sliders read raw numbers and reset only by double-click. Crop can't be moved or resized by keyboard (D's "arrow nudge" must cover resize and announce values). | `DevelopPanel.svelte:43–55` (no `aria-valuetext`); `CropOverlay.svelte` all `role=presentation` | `aria-valuetext` with units ("+0.35 EV", "−12"). Delete/Backspace or Esc on a focused slider resets it (shown in the help sheet). Crop: arrows move, Shift+arrows resize, live text "Crop 3:2, 5,472 × 3,648". | D |
| J13-16 | Low | Video controls fade to `opacity:0` while a control inside has keyboard focus, so the focus is invisible. | `VideoPlayer.svelte:378` `.hide .controls{opacity:0}` | `.player:focus-within .controls{opacity:1}` and `poke()` on keydown. | A2 (player) |
| J13-17 | Low | Focus indicators that rely on a border colour alone: search and shoot-name inputs set `outline:none` and change only the border to amber (about 2:1 on the light well). | `Sidebar.svelte` `.search input:focus`; `ImportView.svelte` `.shoot-name:focus` | Keep the global `:focus-visible` outline (F's opaque `--focus`). | F |

Mac Full Keyboard Access: WKWebView's default Tab reaches only text fields and lists (already in the Mac review). With
J13-01's listbox, the grid itself becomes reachable in both modes, which is one more reason for that role.

## 4. Top 3 changes

1. **Make the grid a real widget and talk back** (J13-01, J13-02, J13-10): `role=listbox` multiselectable grid with
   roving `aria-selected` options, so NVDA and Narrator pass P, X and digits through, plus one `announce()` for marks,
   loupe steps and view changes. Without this, a screen-reader user can't cull, whatever F's labels say.
2. **Make the key table robust and complete** (J13-05, J13-07, J13-08, J13-06, J13-11, J13-12): match by `code` for
   ⌥/Alt and AltGr layouts, arrows stay inside composite controls, video keys in the table, and table entries for
   Import (Ctrl/⌘+Shift+I), Import-now (Ctrl/⌘+Enter), Find (Ctrl/⌘+F) and Show in folder (Ctrl/⌘+R). No F6 for
   toasts. Then G's generated menus give both OSes the full map.
3. **Low-vision support** (J13-03, J13-04): `forced-colors` / `prefers-contrast` styles where every state is an outline
   or text, and a Text size setting (100–200%) with sticky offsets that aren't hard-coded, checked by a forced-colours
   and 200% screenshot in Wave 5.

Sources: [NVDA User Guide, single letter navigation](https://www.nvaccess.org/files/nvda/documentation/userGuide.html#SingleLetterNavigation),
[WAI-ARIA APG listbox](https://www.w3.org/WAI/ARIA/apg/patterns/listbox/) and [menubar](https://www.w3.org/WAI/ARIA/apg/patterns/menubar/),
[WCAG 2.1.4 Character Key Shortcuts](https://www.w3.org/WAI/WCAG22/Understanding/character-key-shortcuts),
[MDN forced-colors](https://developer.mozilla.org/en-US/docs/Web/CSS/@media/forced-colors),
[Lightroom Classic shortcuts](https://helpx.adobe.com/lightroom-classic/help/keyboard-shortcuts.html),
Camera Bits ([colour classes](https://docs.camerabits.com/support/solutions/articles/48001142942),
[star ratings](https://docs.camerabits.com/support/solutions/articles/48001143067),
[custom shortcuts](https://docs.camerabits.com/en/support/solutions/articles/48001271746)).
