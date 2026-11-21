# siftshot

Import camera cards **once**, into folders by **the day you shot them**, with photos and videos going wherever you want.

**Siftshot** (the desktop app) waits in the tray. Insert a Sony card and one window opens on an import view: every shot on the card grouped by day, what's new versus what's already in your library, and the photo and video presets beside it, which you can change for this import or save as your default. A library browser shows your days, shots and camera details. `siftshot` (the CLI) does the same from a terminal on Windows, macOS and Linux.

> Status: early but end-to-end tested. See *Testing*.

## Rules

1. **The card is read-only.** siftshot never writes to or deletes from it. You reformat in-camera.
2. **Shot date, not file name.** Every file goes to `<library>/{year}/{date}`, using the EXIF `DateTimeOriginal` (photos), or for video the Sony XML `CreationDate` or the clip's own MP4 recording time (DJI, GoPro, phones). Shots before 05:00 count as the previous day, so a night shoot stays in one folder.
3. **Idempotent.** Re-inserting a card copies only what's new. Dedupe is by content, so it survives card reformats (which reset `DSC00001` and `100MSDCF`), files you copied in by hand, and folders you have renamed or moved.
4. **Rename day folders freely.** Rename `2026-11-08` to `2026-11-08 Fiesta del Sol` and later imports for that day still land in it.
5. **Photos and videos are separate.** Each has its own destination (usually video lives on another drive), its own on/off switch and its own folder layout.
6. **RAW + JPEG or RAW only.** Camera JPEGs/HEIFs that have a RAW twin are optional. JPEGs without a RAW are always kept. Sony video XML sidecars are optional.
7. **Never overwrite.** Name clashes get a suffix (`DSC00012_1.ARW`), applied to the RAW and its JPEG alike. Copies go to a temp file, are size-checked, then renamed into place, so an interrupted import resumes cleanly.

Library state lives in `<library>/.siftshot/` (an import ledger and a hash cache), so it travels with the drive between machines.

## CLI

```sh
siftshot import --dry-run                       # auto-detect the card (Sony, DJI, GoPro…), show the plan
siftshot import H:\ --photos F:\Photos --videos J:\Videos
siftshot import --raw-only --no-videos          # one-off: skip videos this time
siftshot organize F:\Photos\100MSDCF --dry-run  # move an old DCIM dump into the dated layout
siftshot import H:\ --video-event "2026-11-21=Grace City Church Baptisms - Malabar Beach"
                                                # videos → J:\Videos\2026\2026-11-21 Grace City Church Baptisms - Malabar Beach
siftshot components --install                   # fetch the latest ffmpeg / AI runtime / AI model
siftshot info DSC00012.ARW                      # what siftshot reads from a file
siftshot config                                 # where the presets live
```

## Library

`siftshot` is also a Rust crate. Each stage of the pipeline is a separate module: `card` (detection and scanning) → `media` (classification and shot time, without full-file reads) → `library` (content index and ledger) → `plan` (what goes where) → `plan::execute`.

## Desktop app

`app/` is a Tauri 2 app: a Rust backend over the `siftshot` crate, with a **Svelte 5 + TypeScript** frontend (`app/frontend`, Vite, component-scoped CSS) rendered by the system webview (WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux). Windows gets a Windows 11 title bar over Mica with Snap Layouts; macOS keeps its traffic lights inset; Linux keeps its native frame. Icons follow the platform: Fluent UI System Icons on Windows, Lucide elsewhere.

- **First run** opens a preset sheet with defaults already filled in: your Pictures and Videos folders, `{year}/{date}`, RAW + JPEG, and clips + XML.
- **Card inserted** (any camera card: Sony, DJI, GoPro, phones) brings the window up on the import view. Several cards in at once import together in one pass. Each day can name its photo folder and, separately, its video folder (`2026-11-21 Grace City Church Baptisms - Malabar Beach`: videos need more than a date to be found again). Change a destination, switch photos or videos off, or choose RAW only, and the preview updates live. A space meter warns before a drive fills up. Import asks for confirmation, then shows progress you can cancel.
- **Library** shows years and days (renamed folders like `2026-11-08 Fiesta del Sol` show their event name), then shots, then a full-size viewer with the camera, lens, focal length, aperture, shutter speed and ISO.
- **Video previews** are the clip's own first frame through ffmpeg, in the colours the camera recorded (a card's thumbnail file is often toned differently).
- **Thumbnails** come from the JPEG previews cameras embed in RAWs (including DNG 1.7's JPEG XL previews), decoded at reduced size and cached, so a card shows up in seconds.
- **Closing the window** keeps Siftshot in the tray. "Start with Windows" launches it hidden.

```sh
pnpm --dir app/frontend install && pnpm --dir app/frontend build      # the UI → app/dist
cargo build --release -p siftshot-app --target x86_64-pc-windows-gnu   # Windows, from Linux/WSL
cargo build --release -p siftshot-app                                  # native (Linux needs webkit2gtk-4.1 + libayatana-appindicator dev packages)
```

## Performance

Measured with `cargo run --release --example bench -- <folder> [n] [library]` on a Core Ultra 9 285K (24 threads) with an RTX 4070 Ti (Sony A7 V RAWs):

| Step | Before | Now | How |
|---|---|---|---|
| Grid thumbnail | 27 ms | 3.8 ms | the RAW's own 1616 px preview instead of the 33 MP one; SIMD resize |
| AI indexing | 24 /s | 155 /s | fp16 model with fused attention on DirectML (discrete GPU); decoding overlaps the GPU |
| Develop slider | ~150 ms + IPC | < 1 frame | WebGL2 shader (same maths as the export renderer, checked in the UI test) |
| Develop open (2400 px) | 130 ms | 55 ms | SIMD resize |
| Export render + encode | 96 + 53 ms per 4 MP | 20 + 12.5 ms | lookup tables instead of `powf`; SIMD JPEG encoder |
| Import | read, then write + flush | overlapped | the next photos are read off the card while the current one is written |

Culling still judges sharpness on the full-size preview (a camera's small preview hides soft focus).

## Testing

- `cargo test`: end-to-end tests of the import pipeline against synthetic Sony cards built on disk (real TIFF/JPEG/EXIF structures, clips with XML and thumbnails). They cover shot-date folders and the 5 am rollover, idempotent re-import, a card that never changes, name clashes after a reformat, RAW-only, renamed day folders, content dedupe against hand-copied files, cancel and resume, photos off/videos only, and organising an old DCIM dump.
- `SIFTSHOT_TEST_CARD=/mnt/h cargo test -- --ignored`: a read-only check against a real card. Every photo must have an EXIF date, and every file must plan.
- `e2e/`: drives the real `Siftshot.exe` on Windows through `tauri-driver` and Edge WebDriver, written in Rust with `fantoccini`. It runs first-run setup, then the import view of a fixture card mounted as `S:`, then the confirm step, the import itself (checking the files on disk), a re-run showing 0 new, then the library, the day view, the viewer, and the light theme. It checks layout too (no sideways-scrolling panes, the viewer bar not covered, no frontend errors) and saves screenshots of each step. `e2e/prepare.sh <card>` builds the fixture and fetches drivers. Then run `SIFTSHOT_E2E=1 cargo test -p siftshot-e2e -- --nocapture`.

Test hooks (environment variables): `SIFTSHOT_CONFIG` (settings file), `SIFTSHOT_CARD_ROOTS` (only treat these roots as cards), `SIFTSHOT_DEFAULT_PHOTOS` / `SIFTSHOT_DEFAULT_VIDEOS` (first-run defaults).

## Roadmap

- Culling: blur, misfire and closed-eye suggestions.
- Burst and bracket grouping: similar frames within a time window, auto-labelled, pick the best.
- Choosing individual shots to import, not just whole cards.
- XMP sidecars, so ratings and labels show up in Lightroom, darktable and Capture One.

## Components (downloaded on first run)

The installer only holds Siftshot itself. On first run, or any time from Settings → Updates & components, Siftshot fetches what it needs at the **latest** versions, like SVP's installer, and skips anything already on the PC:

| Component | From | Notes |
|---|---|---|
| ffmpeg | BtbN's LGPL Windows builds (GitHub) | Skipped when an ffmpeg at least as new is on PATH |
| AI runtime | ONNX Runtime wheels on PyPI | NVIDIA GPU: `onnxruntime-gpu` plus the CUDA, cuDNN and cuBLAS packages it requires, resolved from its own metadata. Other GPUs: the DirectML build |
| AI model | `onnx-community/siglip2-base-patch16-512-ONNX` (Hugging Face) | Same weights and embeddings as `models/export_siglip.py` (cosine 1.0) |

They live in `%LOCALAPPDATA%\siftshot\components\`; uninstalling removes them. `siftshot components` shows installed vs latest.

## Installer and updates

Siftshot installs and updates itself with [Velopack](https://velopack.io): a one-click, per-user `Setup.exe` with a branded splash (no wizard, no admin), installed to `%LOCALAPPDATA%\SiftshotApp`. Once a release feed exists, the app checks it every few hours, along with its components, offers what's newer, and applies small delta updates on restart. Policy: always the latest, no backwards compatibility, degrade gracefully ([ADR 0001](docs/adr/0001-always-latest-degrade-not-compat.md), [0002](docs/adr/0002-velopack-installer-and-self-update.md), [0003](docs/adr/0003-components-downloaded-at-latest.md)).

```sh
scripts/package.sh            # → target/velopack/Releases/SiftshotApp-win-Setup.exe + update feed (from WSL/Linux)
SIFTSHOT_UPDATE_URL=<folder or URL> Siftshot.exe --update-now   # test an update without the UI
```

Packaging needs the .NET SDK and `dotnet tool install -g vpk`. The splash is `app/installer/splash.html`, rendered by `app/installer/render-splash.sh`.

## Building the CLI

```sh
cargo build --release                                  # native
cargo build --release --target x86_64-pc-windows-gnu   # Windows from Linux (needs mingw-w64)
```

MIT licensed.
