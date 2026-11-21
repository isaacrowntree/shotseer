# 0002. Velopack for the installer and self-update

- Status: accepted (replaces the Tauri NSIS installer)
- Date: 2026-11-21

## Context

We want the simplest, most modern install for a desktop app distributed outside an app store: no wizard, no admin rights, a branded look, and automatic updates that are small and safe. Options considered:

| Option | Install UX | Updates | Notes |
|---|---|---|---|
| Tauri NSIS | Wizard pages | Tauri updater: full downloads, own signing keys | Worked, but dated look; cross-building picked the wrong exe once (case-insensitive name clash) |
| MSI (WiX) | Wizard, admin-leaning | None built in | Heavier and dated |
| MSIX + App Installer | Very clean, native | Built in | Needs a trusted code-signing certificate even for testing; awkward for an unsigned OSS app |
| **Velopack** | One click, branded splash, per-user | Built in, delta updates, rollback-safe | Successor to Squirrel (Discord, Slack); Rust crate; packs Windows from Linux |

## Decision

Use **Velopack**:

- `Setup.exe` installs per user to `%LOCALAPPDATA%\SiftshotApp` (install id `SiftshotApp`: `Siftshot` would be the same folder as the app's data, `%LOCALAPPDATA%\siftshot`, because Windows paths ignore case, and `io.github.siftshot` is WebView2's profile) with a splash (`app/installer/splash.png`, rendered from `splash.html`) and an amber progress bar, adds Start menu and desktop shortcuts, and launches the app. WebView2 is installed if missing (`--framework webview2`).
- The app calls `VelopackApp::build().run()` first thing (`app/src/update.rs`). The uninstall hook removes the Explorer menu entries, the autostart entry and downloaded components (ADR 0003). The user's library, settings and AI index stay.
- Updates: the feed is GitHub Releases (`update::FEED`). Until the repo is public, checks find nothing and stay quiet. `SIFTSHOT_UPDATE_URL` points at another feed or a local folder of `vpk pack` output for testing. The app checks once a day (the last check time is kept on disk, so restarts don't add checks), offers what it finds, and on "Update and restart" downloads deltas and restarts into the new version.
- Verified 2026-11-21: an installed 0.1.0 updated itself to 0.1.1 from a local feed with a 1.6 MB delta (full package 31 MB) and restarted in the tray.
- Packaging: `cargo xtask package` builds the app and CLI and runs Velopack (`vpk [win] pack` from WSL; `cargo xtask mac package` for the DMG) (needs the .NET SDK + `vpk`; works from WSL/Linux).

## Consequences

- No version numbers or public releases yet; when we publish, upload the `Releases/` folder to a GitHub release and installed copies update themselves.
- Unsigned for now: SmartScreen may warn on first install. Signing can be added with `--signTemplate` (cross-platform) or Azure Trusted Signing.
- macOS packages must be built on a Mac (Velopack limitation).
