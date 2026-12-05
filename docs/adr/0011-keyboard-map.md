# 0011. The keyboard map follows Lightroom Classic, with listed departures

Accepted, 2026-11-27 (proposed 2026-11-26; implemented by the streams of docs/plans/2026-11-ui-fixes.md: A1, A2, G)

## Context

Photographers arrive with Lightroom Classic habits; shotseer's table is `app/frontend/src/lib/keys.ts`. Some Lightroom
defaults conflict with keyboard accessibility or shotseer's features.

## Decision

Lightroom's defaults, except:
- **Tab** is never a shortcut (it must move focus, WCAG 2.1.1/2.1.2); panels use F7 (left) and F8 (right),
  Lightroom's per-panel keys. The grid is one tab stop (a listbox with a roving tabindex).
- **Backspace/Delete** do nothing (shotseer never deletes from a key), except in Edit's Spot tool, where they
  remove the selected hand spot as in Lightroom (an undoable edit, never a file; stream DUST2). The Spot tool
  keeps Lightroom's keys: Q (the tool), H (hide the spots' circles), `[` `]` (spot size; they come before the
  star keys they share, which work as usual whenever the Spot tool is off); Back/Forward are Alt+←/→ on Windows and
  ⌘[ / ⌘] on the Mac, the Finder/Safari habit. In Lightroom ⌘[ ⌘] rotate; shotseer has no 90° rotation yet. If one
  is added it takes ⌘[ ⌘] (Ctrl+[ ] on Windows) and Back/Forward move to ⌥⌘← / ⌥⌘→.
- **Space** zooms in the loupe and opens the selection from the grid, as in Lightroom, but while tethering it
  starts a new segment (Z still zooms; Ctrl/⌘+Shift+T, Lightroom's "new shot", works too).
- **G E D R Z** never toggle: E is always the plain loupe (from Edit too), D always Edit, R crop (again: done), Z zoom;
  from the grid E, D, R and Z open the loupe on the selection first. Esc steps back: an open dialog first (the
  shortcuts overlay never takes Esc from one), then zoom, crop or Edit, the loupe, full screen.
- **P and X set** the flag (again: no change), U clears it, as in Lightroom (the table toggled before); a held
  marking key counts once (key repeat is ignored for marks). Marks apply to the whole selection as one undo step;
  redo is Ctrl+Y (Ctrl+Shift+Z too) on Windows and ⇧⌘Z on the Mac.
- **Video player** keys (while it has focus) are in the table too: Space/K, J/L ±5 s, Shift+←/→ ±10 s, `,` `.` a
  frame, Shift+`,` / Shift+`.` speed, Home/End, M, ↑/↓. Digits are never the player's: 0–5 rate the clip and
  Shift+0–5 rate and go on, exactly as for photos, so YouTube's 0–9 percent jumps are left out. F is the app's full
  screen everywhere.
- **"mod"** is ⌘ on the Mac and Ctrl elsewhere, never both: on the Mac Control+key isn't ⌘+key (⌃Z doesn't undo,
  ⌃↑ is Mission Control) and Control-click is the context menu (ADR 0010).
- **Mac (Lightroom Classic's Mac keys)**: ⌘R shows the selected photo's RAW in Finder (Ctrl+R in File Explorer),
  ⌘D selects none (Ctrl+D), ⇧⌘R resets the edit (Ctrl+Shift+R), ⌘A selects all. ⌘S (Save Metadata to Files) is not
  bound yet: shotseer writes flags, stars, labels and edits to the sidecars on every change when that setting is on,
  and there is no command to rewrite them for a selection (ROADMAP "refresh sidecars"; when it exists it takes ⌘S /
  Ctrl+S). The Edit ▸ Undo/Redo menu items call `perform("undo")` / `perform("redo")` (`lib/keys.ts`) and label
  themselves from `undo.top()` / `undo.next()` (`lib/undo.ts`); ⌘Z/⇧⌘Z typed in the page reach the app's undo
  because the page handles them (WKWebView offers a key to the page before the menu); in a text field they stay
  the field's.
- **Single-key shortcuts** can be switched to need Alt/⌥ (Settings, WCAG 2.1.4); the help overlay and hints show
  the keys as they then are.
- **Matching**: digits and named keys by physical key (`code`), letters by character (P is where the layout puts
  P) or, with Alt/⌥ held, by physical key (⌥P types "π" on the Mac), punctuation by character however it was typed
  (`[ ] \` need AltGr on German and Nordic layouts: Ctrl+Alt on Windows, ⌥ on the Mac). Tested by
  `app/frontend/scripts/keys-test.mjs` (`cargo xtask check`).
- Menus on both platforms are generated from the table (`app/src/keymap.json` written by `cargo xtask shortcuts`).

Not now: a Photo Mechanic keymap preset; F6 for toasts (F6 is Lightroom's filmstrip, kept).

## Consequences

One table, documented departures, menus that can't drift from the keys. Users of Capture One get Lightroom's map, not
theirs (not compared yet).

## Addendum (2026-11-30, owner): D toggles Edit

Lightroom's D only enters Develop. In Shotseer, D pressed in Edit goes back to the loupe (keeping a crop being
drawn, as E does): the owner reached for D to leave Edit on the first real night's edit.
