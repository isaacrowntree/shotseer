# shotseer

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green.svg)](#licence)
[![CI](https://github.com/isaacrowntree/shotseer/actions/workflows/ci.yml/badge.svg)](https://github.com/isaacrowntree/shotseer/actions/workflows/ci.yml)
[![Website](https://img.shields.io/badge/site-isaacrowntree.com%2Fshotseer-orange.svg)](https://isaacrowntree.com/shotseer/)

![Shotseer's day view: a shoot in a grid with suggested picks](site/img/day.webp)

**[Website](https://isaacrowntree.com/shotseer/)** · [Changelog](CHANGELOG.md) · [Roadmap](ROADMAP.md) · [Contributing](CONTRIBUTING.md)

Photo processing for Claude and agents, and your Swiss army knife for photos: cull, develop and publish yourself or through an agent (every command speaks `--json`), with full control of your Lightroom processing (flags, stars, keywords and edits both ways through its sidecars and catalog). Fast because it's Rust, built on the best there is (SigLIP 2, Apple Vision, Google's HDR+ merge, LightCraft's raw libraries), free, and open source under MIT or Apache-2.0 because it's meant to be built together: [contributions welcome](CONTRIBUTING.md). Windows and macOS, on your own computer.

**Shotseer** (the desktop app) waits in the tray (Windows) or the menu bar (macOS). Insert a camera card (Sony, DJI, GoPro, a phone) and it opens on an import view: every shot grouped by day, what's new versus already in your library, where photos and videos will go. Then a library browser with culling, local-AI search and tags, a GPU develop module and exports. Travel with a laptop and it hands everything to your main library when you're home. `shotseer` (the CLI) does the import side from any terminal.

> Status: in final testing, used daily, end-to-end tested. Not yet released.

## Install

| Platform | Support |
|---|---|
| **Windows 10 and 11, x64** | The app and CLI: a per-user installer (`ShotseerApp-win-Setup.exe`, no admin) |
| **macOS 14 or later, Apple silicon** | The app and CLI: built on your Mac with one command, `./build-mac.sh` (a notarised DMG later) |
| Linux | The CLI and library build and pass CI; no packaged app yet |

The Windows installer will be on [GitHub Releases](https://github.com/isaacrowntree/shotseer/releases) from the
first public release, with `SHA256SUMS.txt` beside it; installed copies update themselves. On a Mac you build your
own copy (below) until notarised builds exist. Intel Macs and Windows on Arm aren't built.

### Install on a Mac (build it yourself)

Shotseer for Mac needs **Apple silicon (M1 or later) and macOS 14 or later**. Until it's notarised by Apple, you
build it on your own Mac with one command. A copy you build yourself isn't quarantined, so macOS opens it without
any "unidentified developer" steps.

```sh
git clone https://github.com/isaacrowntree/shotseer && cd shotseer
./build-mac.sh
```

The script checks for what the build needs and offers to install anything missing, asking first: the Xcode Command
Line Tools, Xcode's Metal toolchain (the AI's GPU kernels; it needs Xcode from the App Store), Rust, Node 22+ with
pnpm, and CMake. Then it builds Shotseer, signs it and puts it in Applications (asking before it replaces or quits a
copy that's there), and offers to link the `shotseer` command. Re-running it skips what's already done.

| Measured on an M3 Pro (12 cores, 36 GB) | Time |
|---|---|
| First build: everything, MLX included (the Mac was also building four other copies of MLX) | 18 min 40 s |
| Rebuild after a change to the library and the app (a typical `git pull`) | 2 min |
| Rebuild with nothing changed (re-sign and package only) | 46 s |

- **Updating:** `git pull && ./build-mac.sh`. A copy you built doesn't update itself from the release feed (that
  would swap in the official build); Settings › Updates & components says so, and still installs and updates
  ffmpeg and the AI model as usual.
- **Signing:** the first run makes a certificate of its own, "Shotseer Local Build" (self-signed, valid 10 years, in
  your login keychain), and records it in `~/.shotseer-signing`; every rebuild signs with it, so macOS keeps the
  permissions you gave Shotseer. macOS may ask once for your password (to trust it for code signing) and once
  whether codesign may use the key (choose Always Allow).
- **Options:** `--check` (prerequisites only), `--no-install` (build into `target/` only), `--cli` (link the
  command without asking), `--yes` (ask nothing).

When notarised builds exist there'll be a drag-to-Applications DMG that updates itself; building your own stays the
contributor route.

## What it does

- **Import**: every card once, into `{year}/{date}` folders by shot date; verified, deduplicated by content, resumable.
- **Cull**: bursts stacked with the best frame on top; the A7 V's HDR and NR sets merged into one photo; soft frames, misfires, closed eyes and soft faces set aside; suggested picks that learn from what you've exported.
- **Develop**: raw photos developed from their sensor data, matched to the camera's colour; crop, straighten, light, colour, vignette and looks on the GPU, identical on export; HDR and NR sets merged on the sensor data, with their own sliders.
- **Lightroom Classic**: flags and edits written into the XMP sidecars Lightroom reads, merged with what Lightroom wrote (`shotseer xmp`).
- **Tethered shooting**: the camera's own FTP transfer over Wi-Fi, LAN or USB files each shot as you take it (`shotseer tether`).
- **Local AI**: search and tags by what's in the picture, on your GPU (CUDA, DirectML or MLX). Nothing leaves your computer.
- **People** (opt-in): faces recognised and grouped by person, as a filter ("Picks with Maria") and a People view (`shotseer people`). Off until you switch it on; see *People and privacy* below.
- **Sensor dust**: specks found by stacking a camera body's photos (`shotseer dust`).
- **Travel sync**: a laptop on the road hands everything to your main library when you're home.
- **Old imports**: years of DCIM dumps merged into the dated library, with Lightroom kept pointing at every file.

## Rules

1. **The card is read-only.** shotseer never writes to or deletes from it. You reformat in-camera.
2. **Shot date, not file name.** Every file goes to `<library>/{year}/{date}`, from the EXIF `DateTimeOriginal` (photos), the Sony XML `CreationDate` or the clip's own MP4 recording time (DJI, GoPro, phones). Shots before 05:00 count as the previous day, so a night shoot stays together.
3. **Idempotent.** Re-inserting a card copies only what's new. Dedupe is by content, so it survives card reformats, files copied in by hand, and renamed or moved folders.
4. **Rename day folders freely.** `2026-11-08` → `2026-11-08 Fiesta del Sol`: later imports for that day still land in it.
5. **Photos and videos are separate.** Each has its own destination, switch and layout. Video folders can carry the event: `2026/2026-11-21 Beach Wedding - Byron Bay`.
6. **RAW + JPEG or RAW only.** Camera JPEGs with a RAW twin are optional; lone JPEGs are always kept.
7. **Never overwrite, always verify.** Name clashes get a suffix on the RAW and its JPEG alike; every copy is re-read and checksummed; an interrupted import resumes cleanly.

Library state lives in `<library>/.shotseer/` (import ledger, hash cache, flags, edits, AI index), so it travels with the drive.

## The app

Tauri 2 with a Svelte 5 + TypeScript frontend. It looks and behaves native on each platform:

| | Windows | macOS |
|---|---|---|
| Window | Windows 11 title bar over Mica, Snap Layouts | Inset traffic lights, sidebar vibrancy |
| Menus | Tray icon menu | Full menu bar (File, Edit, View, Go, Window); a short menu bar icon menu (open, cards, quit) |
| Shell | Explorer "Open in Shotseer", Open with | Finder Open With; Install Command Line Tool |
| AI | ONNX Runtime: CUDA on NVIDIA, DirectML on other GPUs | MLX on the Apple GPU |
| Video previews | ffmpeg (first frame, true colours) | ffmpeg with VideoToolbox |
| Install | One-click Setup.exe with splash | `./build-mac.sh` (a notarised DMG later) |

- **Import:** any camera card; several cards at once import together. Each day can name its photo folder and its video folder separately. Live preview of what goes where, a space meter, progress you can cancel, then eject.
- **Library:** years, days (with their event names), shots, a full-size viewer with camera details, culling (bursts, blur, misfires, suggested picks), pick/reject flags, star ratings and colour labels.
- **Keyboard:** Lightroom Classic's shortcuts wherever Shotseer has the feature (P/X/U, 0–5, 6–9, Z, \\, Ctrl/⌘+Shift+C/V …); Ctrl/⌘+/ lists them ([site/shortcuts.html](site/shortcuts.html)).
- **Local AI:** SigLIP 2 image embeddings on your machine: search by what's in the photo, tags, and a taste model trained on your own picks.
- **Develop:** straighten, crop, exposure, white balance, contrast, highlights/shadows, saturation; the preview is a WebGL shader with the same maths as the export renderer.
- **Main library and travel:** see below.
- **Updates:** the app and its components update themselves (see *Installer, updates, components*).

## People and privacy

People is off until you switch it on (Settings → People). It then finds the faces in your photos, groups them by
person and lets you name, merge, split ("Move to a new person"), correct ("Not this person"), hide and forget them.

- **Everything stays on this computer.** Faces, their identity vectors, the small face crops and the names live in
  `<library>/.shotseer/people.db`; nothing is uploaded, and sync never sends faces or vectors. Your photos are only
  read. Names go into Lightroom keywords (`People|Name`) only if you switch that on.
- **Forget all faces** (Settings → People, or `shotseer people forget --all`) deletes every face, vector, crop and
  name of the library in one step and switches People off. `shotseer people forget <name>` forgets one person.
- **Which model.** Switching People on asks one question: *Do you use Shotseer for paid or commercial work?* No (the
  default) uses ArcFace, InsightFace's model, whose licence is **non-commercial research use only**: it is downloaded
  from InsightFace's own release when you install components (never hosted or bundled by Shotseer), and organising
  your personal photos with it is your call under those terms. Yes uses SFace (OpenCV, Apache-2.0). If ArcFace
  can't load, SFace takes over and Settings says why. Changing the answer re-embeds the stored face crops and keeps
  your names (ADR 0018, docs/research/people.md).

## Main library and travel computers

Nominate one computer as the **main library** (Sync in the sidebar) and the others as **travel computers**. Away from home, a travel computer imports as usual. Back on the home network it finds the main library over Bonjour, and after a one-time pairing code sends it everything new: content-deduplicated, written into the main library's dated folders (reusing a day folder you renamed), every byte verified, flags and edits carried across. Then you choose: free the space (the default), keep the last 30 days, or keep everything. The protocol is plain HTTP + JSON (`src/sync.rs`), so other platforms can join later.

## Your library on your phone

Settings › Phone serves the library to phones on the same Wi-Fi as a web app you add to the home screen: browse days, collections and search, and share pictures and clips through the phone's share sheet (Instagram Stories, Feed and Reels, WhatsApp, AirDrop). Off until switched on, paired per phone with a QR code, read-only, and the pictures never leave your network. How to connect: [docs/phone.md](docs/phone.md); how it works: ADR 0025.

## CLI

```sh
shotseer import --dry-run                       # auto-detect the card, show the plan
shotseer import H:\ --photos D:\Photos\Library --videos J:\Videos
shotseer import H:\ --video-event "2026-11-21=Beach Wedding - Byron Bay"
shotseer organize F:\Photos\100MSDCF --dry-run  # move an old DCIM dump into the dated layout
shotseer sync status | role main | serve | pair <code> | push
shotseer tether                                 # receive shots from the camera's FTP transfer as you shoot
shotseer cull <day> | xmp <dir> --dry-run | dust <day>
shotseer components --install                   # fetch the latest ffmpeg / AI runtime / AI model
shotseer index <library>                        # local AI: embed, tag, learn your taste
shotseer info DSC00012.ARW                      # what shotseer reads from a file
```

On Windows the installer puts it on your PATH as `shotseer` (its own folder, `ShotseerApp\current\bin`); on macOS use Shotseer › Install Command Line Tool (or `./build-mac.sh --cli`). Every command takes `--json` and has documented exit codes, for scripts and agents: [docs/cli/json.md](docs/cli/json.md).

### First launch on macOS

Open Shotseer from Applications (see *Install on a Mac* above for getting it there).

macOS asks once before Shotseer reads a camera card (*Removable Volumes*) and, if your library is there, a network drive or your Documents/Desktop folder. If you clicked Don't Allow, Shotseer shows **Open Privacy Settings**: turn Shotseer on under Privacy & Security › Files & Folders. Settings › Open at login adds Shotseer to System Settings › General › Login Items, where you can also switch it off. In Finder, right-click photos, clips or a folder › Quick Actions (or Services) › **Open in Shotseer**.

### Removing Shotseer from a Mac

Drag Shotseer from Applications to the Bin; its login item goes with it. If you installed the command line tool, remove its link first: `sudo rm /usr/local/bin/shotseer`. What's left is Shotseer's own data, never your photos (your library folders and their `.shotseer` index stay where they are):

| Folder | What | Safe to delete |
|---|---|---|
| `~/Library/Application Support/shotseer` | settings, downloaded components (ffmpeg, AI model; kept out of Time Machine) | yes (settings are lost) |
| `~/Library/Caches/shotseer` | thumbnails, video storyboards, cull cache | yes |
| `~/Library/WebKit/io.github.shotseer` | the window's web storage | yes |
| `~/Library/Logs/Shotseer` | the log (`Shotseer.log`, one rotated copy; also in Console.app) | yes |
| `~/Library/LaunchAgents/Shotseer.plist` | only from versions before 0.2 ("Open at login"); newer ones remove it themselves | yes |

### Removing Shotseer from Windows

Settings › Apps › Installed apps › Shotseer › Uninstall removes the app, its Start menu entry and its start-with-Windows entry. What's left is Shotseer's own data, never your photos (your library folders and their `.shotseer` index stay where they are). Settings › Show data folder opens it:

| Folder | What | Safe to delete |
|---|---|---|
| `%APPDATA%\shotseer` | settings | yes (settings are lost) |
| `%LOCALAPPDATA%\shotseer` | downloaded components (ffmpeg, AI runtime and model, face models, lens profiles), thumbnails and caches, `logs\` (`Shotseer.log`, crash reports) | yes |
| `%LOCALAPPDATA%\io.github.shotseer` | the window's web storage (WebView2) | yes |

### Renamed from Siftshot

Shotseer was called Siftshot until 2026-12-05 ([ADR 0031](docs/adr/0031-renamed-shotseer.md)). Nothing of yours is lost:
at its first start Shotseer moves what the old name made (settings, catalogs, components, caches, logs, keychain
sign-ins, phone pairing), and each library's `.siftshot` → `.shotseer` the first time it's opened, with Shotseer's
properties in its XMP sidecars moved to the new namespace (`shotseer migrate-name --dry-run --json [LIBRARY]` shows
what it would do). Left to you: quit the old app first and delete it afterwards (its login item goes with it; turn
on Settings › Open at login in Shotseer if you want it), swap the CLI link (`sudo rm /usr/local/bin/siftshot` → then
Shotseer › Install Command Line Tool), on Windows uninstall the old app from Installed apps (your data has moved by
then), allow Shotseer again where macOS asks (cards, local network), and open the phone library's new address on
your phones and pair them again.

## Installer, updates, components

Shotseer installs and updates itself with [Velopack](https://velopack.io): a one-click per-user installer (no wizard, no admin) on Windows, a DMG on macOS once notarised builds exist (a copy built with `./build-mac.sh` updates with `git pull && ./build-mac.sh` instead). It checks once a day, offers what's new, and applies small delta updates on restart. Heavy dependencies aren't bundled: on first run (or Settings › Updates & components) it downloads the **latest** of each, skipping anything already on the computer:

| Component | Windows | macOS |
|---|---|---|
| ffmpeg | BtbN LGPL build | native Apple Silicon build (osxexperts.net, GPL) |
| AI runtime | ONNX Runtime from PyPI (+ NVIDIA CUDA/cuDNN/cuBLAS on NVIDIA) | MLX, built in |
| AI model | onnx-community SigLIP 2 (fp16) | Google's SigLIP 2 weights (vision half, one range request) |
| Face models | OpenCV YuNet (MIT) + MediaPipe Face Mesh (Apache-2.0), ~6 MB | Apple Vision, built into macOS |
| Lens profiles | lensfun database (CC BY-SA 3.0), ~5 MB | same |

Policy: always the latest, no backwards compatibility, degrade gracefully when something is missing. Decisions and their measurements are in [docs/adr](docs/adr/README.md); the research behind culling, looks and levelling is in [docs/research](docs/research/README.md).

## Building and testing

All project tasks run through `cargo xtask` (the same on Windows, macOS, Linux and WSL):

```sh
cargo xtask check          # fmt, clippy, svelte-check, all tests (what CI runs)
cargo xtask app            # build the desktop app (from WSL: for Windows)
cargo xtask e2e            # drive the real Windows app on a synthetic card
cargo xtask package        # installer + update feed (Velopack; DMG on macOS)
cargo xtask mac <task>     # run a task on a Mac build host over SSH
cargo xtask help
```

- `cargo test`: the import pipeline against synthetic cards (`src/testkit.rs`: real TIFF/JPEG/EXIF structures, RAWs with embedded previews, real clips), the import preview and library browsing, and sync between two libraries over a real localhost server.
- `cargo xtask e2e`: drives `Shotseer.exe` through `tauri-driver` and Edge WebDriver: first run, import, re-import, library, viewer, develop (GPU and Rust renders must match), export, tidy-up, light theme, with screenshots of each step.
- Generated from the Rust source by the tests, and checked for drift by CI: the frontend's typed commands, events and types (tauri-specta), and the CLI's man pages, shell completions (`docs/cli/`) and [reference page](site/cli.html) (clap). `cargo xtask gen` regenerates them.

### From source

```sh
git clone https://github.com/isaacrowntree/shotseer && cd shotseer
cargo install --path . --locked      # the CLI (`shotseer`)
cargo xtask app                      # the desktop app for this OS (target/release)
./build-mac.sh                       # on a Mac: prerequisites, build, sign and install in /Applications
```

Building needs Rust (latest stable), Node 22 with pnpm (frontend), and for the app the platform webview (WebView2 / WKWebView). Cross-building Windows from Linux needs mingw-w64; macOS builds need Xcode with its Metal toolchain (MLX). See [CONTRIBUTING.md](CONTRIBUTING.md) to get started and [CLAUDE.md](CLAUDE.md) for the full map of the code.

## Performance

On a Core Ultra 9 285K with an RTX 4070 Ti (Sony A7 V RAWs; `cargo run --release --example bench`), and an M3 Pro:

| | |
|---|---|
| Grid thumbnail | 3.8 ms (the RAW's own 1616 px preview, SIMD resize) |
| AI indexing | 227 images/s on CUDA; 22 /s with MLX on an M3 Pro (10× ONNX Runtime there) |
| Develop slider | under one frame (WebGL2) |
| Export render + encode | 20 + 12.5 ms per 4 MP |
| Import | card reads overlap writes |

## Related projects

Shotseer's own tools and companions, by the same author:

- [Nexxara](https://nexxara.media/): event galleries for attendees (password-protected, watermarked); Shotseer publishes to it from the library and live while tethering.
- [Minicine](https://isaacrowntree.com/minicine/): your downloads, ready to watch, on your laptop and your phone (Mac, Windows, Linux, iPhone, Android).
- [clean-backdrop](https://github.com/isaacrowntree/clean-backdrop): cleans studio backdrops (shadows, marks) on the GPU; a Shotseer tool for photos.
- [focalcut](https://github.com/isaacrowntree/focalcut): cuts dance and event footage by who the camera follows (per-subject clips, recap reels, editor timelines); a Shotseer tool for clips.
- [Shutterdrop](https://github.com/isaacrowntree/shutterdrop): a phone as a wireless tethered camera; Shotseer's Phone tether source speaks its protocol.
- [color-grade-ai](https://github.com/isaacrowntree/color-grade-ai): targeted .cube LUTs for grading footage (DaVinci Resolve, Premiere), for the clips Shotseer files.

Raw decoding, metadata and parts of the develop come from [LightCraft](https://github.com/storytold/craft-libs)'s libraries (MIT OR Apache-2.0).

## Licence

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The open-source crates and packages built into Shotseer, and their licence texts, are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) (shipped with the app; also on the website's
[licences page](https://isaacrowntree.com/shotseer/licenses.html)). Components downloaded on request keep their own
licences: ffmpeg (LGPL build on Windows, GPL build on macOS, run as a separate program), ONNX Runtime (MIT), NVIDIA's
CUDA libraries on NVIDIA PCs (NVIDIA's licence), SigLIP 2 (Apache-2.0), YuNet (MIT), MediaPipe face models (Apache-2.0).

Help: [SUPPORT.md](SUPPORT.md). Security reports: [SECURITY.md](SECURITY.md).
