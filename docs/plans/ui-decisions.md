# UI decisions for the 2026-11 fixes

Settled before any stream starts; every stream follows these. Changing one means updating this file (and the ADR it
points to) first.

**D1. Selection** (ADR 0010). `lib/selection.svelte.ts`: `{ ids, anchor, focus }` per grid view, keyed by the
shot's file (`Shot.thumb`: `Shot.id` repeats across a month's days). Click selects, Ctrl-click (⌘-click on the Mac,
where Control-click is the context menu) toggles, Shift-click and Shift+arrows extend, Ctrl/⌘+A selects all
visible, Ctrl/⌘+D none; a mark on N photos is one undo step ("Rejected 140 photos" · Undo);
double-click or Enter opens the loupe. The grid is one tab stop (roving tabindex). The loupe's current photo is the
selection's `focus` (one source of truth). Marks (P/X/U, stars, labels) apply to the whole selection. Selection
ring ≠ pick ring ≠ focus ring.

**D2. Marks** (ADR 0010). Flag, stars and label travel on `Shot` (from `browse::shots_in`), so day, month, search and
loupe all have them without analysis. `lib/marks.svelte.ts` holds pending changes (optimistic, saved in order per
file through the existing ordered writer) and undo. Cull results carry only verdicts: `stack`, `best`, `blurry`,
`misfire`, `eyes_closed`, `soft_face`, `suggested`, `reasons`. Ids: `Shot.id` everywhere (marks, selection, cull).

**D3. Automatic verdicts never act as user marks.** Soft / Misfire / Eyes closed are chips with reasons and a
"Suggested rejects" filter; they never dim a tile and never count as Rejects. "Skip" is retired. `flag: null` means
unflagged, full stop (nothing else needs storing, nothing extra goes to Lightroom). Suggestions ("this is the best
of its burst") show as a hollow dot labelled Suggested, never ★, never counted as Picks.

**D4. Keys** (ADR 0011; Lightroom Classic defaults unless listed):
- Tab is never a shortcut (keyboard navigation). Side panels: F7 (left: sidebar) and F8 (right: inspector/develop),
  as in Lightroom.
- Backspace/Delete do nothing (Lightroom deletes; shotseer never deletes from a shortcut). Back = Alt+← (Windows),
  ⌘[ (Mac); Forward = Alt+→ / ⌘]. The one exception (stream DUST2, J5-11): in Edit's Spot tool they remove the
  selected hand spot, as in Lightroom (an undoable edit; never a file).
- G grid, E loupe, D develop (no toggling), R crop, Z zoom, F full screen, `\` before.
- Space: zoom in the loupe (Lightroom), open from the grid. While tethering is on: Space = new segment in the grid
  **and** the loupe (Z still zooms), Ctrl/⌘+Shift+T anywhere.
- P and X set the flag (again: unchanged), U clears; key repeat never marks twice (Lightroom).
- Esc priority: open dialog → zoom → crop/tools → loupe → full screen.
- A focused slider keeps ←/→/↑/↓/Home/End/PageUp/PageDown; every other key dispatches; sliders blur on pointerup.
- Video player (keys in the table, scope "video", while it has focus): Space/K, J/L ±5 s, Shift+←/→ ±10 s, `,` `.`,
  Shift+`,`/`.` speed, Home/End, M, ↑/↓. No digit seeking: 0–5 rate and Shift+0–5 rate-and-advance clips exactly as
  photos (the first draft's "Shift+digits seek" collided with rate-and-advance). F is full screen app-wide. Edit,
  crop and export keys on a clip say "Clips can't be edited here".
- "mod" is ⌘ on the Mac and Ctrl elsewhere, never both (Control is not ⌘ on the Mac).
- Redo: Ctrl+Y (Windows), ⇧⌘Z (Mac). Home/End: first/last tile.
- WCAG 2.1.4: Settings → "Single-key shortcuts" (on by default); off = they need Alt/⌥.

**D5. One key table drives menus.** `cargo xtask shortcuts` writes `site/shortcuts.html` and `app/src/keymap.json`;
`app/src/platform/macos.rs` and `components/Titlebar.svelte` build their accelerators from it; `check` fails when
either is stale.

**D6. Tether status** (shown whenever tethering is on): Off, Waiting for camera, Connected (FTP address or USB model),
Last shot N s ago (N in this segment), Login refused, Locked (5 min), Failed: reason. Failures in red with
"Open Settings". From libunftp's PresenceListener, failed logins and the USB receiver.

**D7. Colour and tokens.** Amber only for the primary action, the user's Pick, selection and focus. Add
`--accent-text` (light ≈ oklch(0.50 0.13 65)), raise `--faint` (dark ≈ L 0.62, light ≈ L 0.50), `--control-border`
(≥ 3:1), opaque `--focus`, `--stage`/`--stage-fg`/`--stage-line` for loupe and develop, `--step--2: 0.6875rem` as the
smallest text, radii 3/6/10px, two surround greys (grid/loupe 0.20, chrome 0.235).
As built (stream F): the tokens live once, in `app/frontend/scripts/tokens.mjs`, which writes the block at the top
of `global.css` and checks every pair the UI draws against WCAG 2.2 AA in both themes (`cargo xtask check`); that
check moved `--faint` to L 0.68 (dark) / 0.48 (light), the light `--danger`/`--ok`/`--accent-text` a little darker,
and added `--warn` (orange, for "one copy only": amber stays the pick's), `--stage-*` (dark in both themes; inside
`.on-stage` the chrome's tokens are the stage's) and `--scrim` for chips over photos.
Rebrand (Shotseer, direction C "Burst"): the accent is ultraviolet instead of amber: `--accent` oklch(0.76 0.125 292)
dark / oklch(0.56 0.15 290) light (white ink), `--accent-text` the dark value / oklch(0.50 0.155 290). The light
fill is too dark for the stage, so `--stage-accent` (+ `-ink`, `-soft`) carries the dark theme's violet there and
over photos (`.on-stage` maps `--accent` to it, as it does `--focus`). Apart from `--suggest` by ΔE(OKLab) 10.7 dark /
12–14 light, and by shape (✓ disc vs ◆).

**D11. Accessibility (stream F).** One polite and one assertive live region (`lib/announce.ts`, rendered by
`Toast.svelte`) carry everything a screen reader hears: marks ("Pick", "3 stars"), loupe steps ("DSC09814, 4 of
15"), page changes, import/export progress (at most every 10–15 s) and results, analysis done, every toast (errors
at once). A tile's name carries every state it shows. A toast's action is never lost when the toast goes: it has
a key (shown on its button: Undo is Ctrl/⌘+Z, Import it is Ctrl/⌘+Shift+I), or the toast stays until used or
dismissed; toasts wait while the pointer or focus is on them. Settings › Text size (100–200%) scales every rem;
sizes in components are rem or `--step-*`, never px text. `forced-colors` and `prefers-contrast` keep every state
an outline, border or text. axe-core runs over the main views in both themes in the UI test (`a11y` area).

**D12. Settings is a preferences window** (macOS System Settings, Lightroom Classic's Preferences). The categories
are one table, `lib/settingsTabs.ts` (id, name, icon, sidebar group); `SettingsSheet.svelte` shows one at a time
(WAI-ARIA tabs: arrows, Home/End, automatic activation; along the top when the sheet is narrower than 40em, i.e. a
small window or large text) in grouped rows (`.sgroup` › `.srow`: label and help line, the control at the end;
`.stack` for a full-width one), shared with the categories' own components. Every category stays mounted while
the sheet is open (hidden when not shown), so live parts (tether status, phone library, watermark preview) keep
working and one Save sends all. The search box keeps the categories whose words have the text and marks it (CSS
Custom Highlights); Esc empties it before it closes the sheet. "normal" opens the category last shown (local
storage); a caller opens its own (`app.settingsOpen = "tether" | "phone" | "people" | "library" | …`) and lands on
its row. The UI test chooses a category as a person would (`settings_at`, `settings_tab` in e2e/tests/ui/main.rs).

**D8. Attention, not notifications**: when an import ends with the window unfocused, `request_user_attention`
(taskbar flash / Dock bounce) plus the toast. No notification plugin yet.

**D9. Per-brand FTP steps**: short static text for Sony, Nikon, Canon, Fujifilm in Settings (a select), from the
makers' manuals already cited in `docs/research/tethering.md`.

**D10. Vocabulary.** photo, clip; shot = a photo with its JPEG twin, or a clip. Counts the user decides or reads
are in photos and clips ("Import 15 photos and 3 clips (153 MB)"); file counts only in details. pick / reject /
unflagged; Suggested. Filters: All · Picks · Rejects · Unflagged · Rated · Suggested rejects. "Show in File
Explorer" / "Show in Finder". Day names: "Sat 8 Nov 2026", short "Sat 8". Card: "Sony card (S:)". Errors: a plain
sentence, then what to do, then the raw detail.
