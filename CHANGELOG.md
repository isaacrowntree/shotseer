# Changelog

All notable changes to shotseer (library, CLI and app share one version: the root `Cargo.toml`'s
`[workspace.package]`). The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and shotseer
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html); before 1.0 any minor version may change
behaviour. Dates are when the version was cut; releases are tagged `v<version>`.

## [Unreleased]

### Changed

- **The product is Shotseer** (it was called Siftshot until 2026-12-05: an App Store app already had the name;
  [ADR 0031](docs/adr/0031-renamed-shotseer.md)). Every name follows: the app, the `shotseer` CLI, `shotseer://`
  links, `SHOTSEER_*` variables, the bundle id `io.github.shotseer`, the install id `ShotseerApp`, the website
  (isaacrowntree.com/shotseer/) and the repository. Nothing is lost on the way: the first start moves this
  computer's settings, catalogs, components, caches, logs, keychain sign-ins and phone pairing to the new name, and
  each library's `.siftshot` → `.shotseer` when it's first opened, its sidecars' Shotseer properties moved to the
  new XMP namespace and every other byte left as it was (`shotseer migrate-name --dry-run` shows it). Phones pair
  again at the phone library's new address.
- Looks are a list, as Lightroom Classic's Presets: nothing shows a look until it's clicked.
- **Settings is a preferences window.** Categories in a sidebar with icons (General, Library & import, Lightroom
  Classic, Develop & export, Watermarks, Culling, People, Tethering, Phone, Sync, Map, Storage, Updates & components,
  Advanced; along the top in a small window or at large text sizes), one at a time in grouped rows with a short help
  line each; arrow keys move between them, a search box keeps the categories that have a word and marks it, and the
  last one shown opens again. The tether bar, the phone badge and People open Settings at their own category.
- Tethering's FTP server is now [libunftp](https://github.com/bolcom/libunftp) instead of shotseer's own: passive only,
  a lockout after repeated wrong passwords, and nothing can be downloaded back.
- **Generated plumbing.** The app's commands and events are typed end to end: tauri-specta writes them, with every
  type they carry, into the frontend (replacing ts-rs and the hand-written `invoke`/`listen` calls), so a renamed
  command, argument or event payload fails the build instead of the app. Segments carry their folder name from
  Rust. The CLI's man pages, shell completions (bash, zsh, fish, PowerShell) and a [command line
  reference](site/cli.html) for the website are generated from its clap definitions.
  ([ADR 0009](docs/adr/0009-tauri-specta-for-commands-and-events.md))

### Added

- **HDR and NR sets as one photo.** The Sony A7 V's Shooting for HDR and NR Shooting sets (4–16 raws at 30 fps) are
  found from the camera's maker note and shown as one tile ("HDR ×4", "NR ×4") that never opens into frames.
  Shotseer merges them itself on the sensor data, no Imaging Edge needed: frames lined up per tile to a fraction of a
  pixel; NR sets merged as Google's HDR+ does (per frequency, against a noise model fitted from the frames, so moving
  parts leave no ghost and keep the noise reduction elsewhere: about half the noise of one frame from four); HDR sets
  take what the normal exposure clipped from the darker frames and roll it into the picture. Edit's Merge section:
  Highlights, Shadows and Ghosting for HDR, Smoothness and Ghosting for NR; exports and Publish use the merge.
- **Vignette** (Edit › Effects): Lightroom's Post-Crop Vignetting in Highlight Priority (Amount, Midpoint, Roundness,
  Feather, Highlights) with Lightroom's shape at its defaults, read from and written to Lightroom's sidecars.
- Brackets that hold the exposure compensation and step shutter and ISO instead are brackets, not bursts.
- **Third-party notices.** `THIRD_PARTY_NOTICES.md` (shipped with the app) and the website's licences page list
  every crate, package and component shotseer is built from or downloads, with their licences; `cargo xtask check`
  and CI keep them current and enforce the licence policy with cargo-deny.
- **Lightroom Classic's keyboard shortcuts.** Star ratings (0–5), colour labels (6–9), Shift+P/X/U and Shift+number
  to flag or rate and move on (or Caps Lock, as in Lightroom), backtick, Ctrl/⌘+↑/↓, Z zoom, \ before, Ctrl/⌘+Shift+C/V
  copy and paste develop settings, Ctrl/⌘+Shift+E export, Ctrl/⌘+Z undo, Tab, F. Ctrl/⌘+/ lists them all; so does
  the website's shortcuts page. All from one table in the app.
- **Star ratings and colour labels**, stored with the library like flags, shown on tiles and in the loupe (a ★ filter
  in the day view), carried by sync and folder renames, and written to Lightroom's sidecars (`xmp:Rating`,
  `xmp:Label`) by the same never-clobber rules as flags.
- **Segments.** A day can hold numbered sub-folders (`01 Ceremony`, `02`, `03 Reception - Town Hall`). While tethered,
  Space (or Ctrl/⌘+Shift+T, as in Lightroom) starts the next one without a dialog; name it and add a place in the
  tether bar, or later from the day view. Renaming keeps flags, edits, the AI index and Lightroom in step.
  `shotseer segment list|rename`. Suggested by Federico.
- **Tethered shooting.** Receive shots from the camera's own FTP transfer (Wi-Fi, LAN or USB) and file them like a
  card import as you shoot; the open day refreshes live. `shotseer tether`, or Settings → "Receive shots from the
  camera". No camera control: the camera stays in charge.
- **Tethered shooting over USB** (Windows, macOS): any camera plugged in is watched through the system's own
  camera stack (Windows Portable Devices, ImageCaptureCore; no driver swaps) and each new file it reports is filed
  through the same importer as FTP, segments included. On by default alongside FTP (Settings → "Also receive from
  a camera plugged in over USB", `shotseer tether --no-usb`). Nikon Z bodies in MTP/PTP mode are the likely
  first fit; Sony, Canon and Fujifilm may report shots only to their own software (docs/research/tethering.md).
- **Lightroom Classic interop.** Flags and basic edits are written into the XMP sidecars Lightroom reads
  (`xmpDM:pick`, `crs:`), merged byte-for-byte with anything Lightroom wrote. `shotseer xmp <dir> --dry-run`.
  ([ADR 0005](docs/adr/0005-lightroom-via-xmp-sidecars.md))
- **Closed eyes and soft faces** in culling (Windows/Linux): YuNet + MediaPipe Face Mesh on ONNX Runtime, as a
  6 MB "Face models" component. Burst picks favour sharp faces with open eyes.
  ([ADR 0006](docs/adr/0006-face-checks-in-culling.md))
- **Sensor dust detection.** `shotseer dust` stacks a camera body's photos over smooth areas, in sensor
  coordinates, and lists the specks it finds. ([ADR 0007](docs/adr/0007-sensor-dust-from-the-stack.md))

## [0.1.5] - 2026-11-21

### Added

- Sync between a main library and travel computers: SPAKE2 pairing over a 6-digit code, every request and answer
  signed, staged and verified receiving; free the travel copies, keep the last 30 days, or keep everything.
- Video player: native playback with range requests, or a live preview stream (Quick Sync / VideoToolbox) for
  clips the webview can't play (Sony 10-bit 4:2:2 HEVC).

### Changed

- macOS: signed builds keep their privacy permissions across updates; the bundled CLI and the AI work on any Mac.
- Ten review rounds of hardening across import, decoders, components, sync and the app.

## [0.1.4] - 2026-11-21

The first builds, 0.1.0 (2026-11-20) to 0.1.4, together.

### Added

- Idempotent card import into shot-date folders: content dedupe, verify, resume, RAW+JPEG rules, backup mirror,
  multi-card, video event folders, eject.
- Desktop app (Tauri 2 + Svelte 5): import view, library, loupe and filmstrip, GPU develop (crop, straighten,
  light, colour) with JPEG export, culling (bursts, blur, misfires, suggested picks), local AI search, tags and a
  taste model (SigLIP 2: ONNX Runtime on Windows/Linux, MLX on Apple Silicon).
- "Old imports": merge old camera dumps into the library while keeping a Lightroom Classic catalog pointing at
  every file that moves; exports re-organised by shoot.
- Velopack installer and self-update; heavy dependencies (ffmpeg, AI runtime, model) downloaded at their latest
  versions and checked against published SHA-256.

[Unreleased]: https://github.com/isaacrowntree/shotseer/compare/v0.1.5...HEAD
[0.1.5]: https://github.com/isaacrowntree/shotseer/releases/tag/v0.1.5
[0.1.4]: https://github.com/isaacrowntree/shotseer/releases/tag/v0.1.4
