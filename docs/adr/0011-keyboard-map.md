# 0011. The keyboard map follows Lightroom Classic, with listed departures

Accepted, 2026-11-27 (proposed 2026-11-26; implemented by the streams of docs/plans/2026-11-ui-fixes.md: A1, A2, G)

## Context

Photographers arrive with Lightroom Classic habits; siftshot's table is `app/frontend/src/lib/keys.ts`. Some Lightroom
defaults conflict with keyboard accessibility or siftshot's features.

## Decision

Lightroom's defaults, except:
- **Tab** is never a shortcut (it must move focus, WCAG 2.1.1/2.1.2); panels use F7/F8, Lightroom's per-panel keys.
- **Backspace/Delete** do nothing (siftshot never deletes from a key); Back/Forward are Alt+←/→ and ⌘[ / ⌘].
- **Space** zooms in the loupe as in Lightroom, but while tethering it starts a new segment (Z still zooms;
  Ctrl/⌘+Shift+T, Lightroom's "new shot", works too).
- **E** always means loupe and **D** develop (no toggling).
- Video seeking uses Shift+digits so 0–5 rate clips.
- Single-key shortcuts can be switched to need Alt/⌥ (WCAG 2.1.4).
- Menus on both platforms are generated from the table (`app/src/keymap.json` written by `cargo xtask shortcuts`).

## Consequences

One table, documented departures, menus that can't drift from the keys. Users of Capture One get Lightroom's map, not
theirs (not compared yet).
