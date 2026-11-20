# siftshot

Import camera cards **once**, into folders by **the day you shot them**, with photos and videos going wherever you want.

siftshot runs in the system tray (Windows and macOS) or as a CLI (Windows, macOS and Linux). Insert a Sony card and it shows what's new; confirm and it copies.

> Status: early. The import core and CLI work; the unified desktop app (import view + library browser) is in progress.

## Rules

1. **The card is read-only.** siftshot never writes to or deletes from it. You reformat in-camera.
2. **Shot date, not file name.** Every file goes to `<library>/{year}/{date}`, using the EXIF `DateTimeOriginal` (photos) or the Sony XML `CreationDate` (video). Shots before 05:00 count as the previous day, so a night shoot stays in one folder.
3. **Idempotent.** Re-inserting a card copies only what's new. Dedupe is by content, so it survives card reformats (which reset `DSC00001` and `100MSDCF`), files you copied in by hand, and folders you have renamed or moved.
4. **Rename day folders freely.** Rename `2026-11-08` to `2026-11-08 Fiesta del Sol` and later imports for that day still land in it.
5. **Photos and videos are separate.** Each has its own destination (usually video lives on another drive), its own on/off switch and its own folder layout.
6. **RAW + JPEG or RAW only.** Camera JPEGs/HEIFs that have a RAW twin are optional. JPEGs without a RAW are always kept. Sony video XML sidecars are optional.
7. **Never overwrite.** Name clashes get a suffix (`DSC00012_1.ARW`), applied to the RAW and its JPEG alike. Copies go to a temp file, are size-checked, then renamed into place, so an interrupted import resumes cleanly.

Library state lives in `<library>/.siftshot/` (an import ledger and a hash cache), so it travels with the drive between machines.

## CLI

```sh
siftshot import --dry-run                       # auto-detect the Sony card, show the plan
siftshot import H:\ --photos F:\Photos --videos J:\Videos
siftshot import --raw-only --no-videos          # one-off: skip videos this time
siftshot organize F:\Photos\100MSDCF --dry-run  # move an old DCIM dump into the dated layout
siftshot info DSC00012.ARW                      # what siftshot reads from a file
siftshot config                                 # where the presets live
```

## Library

`siftshot` is also a Rust crate. Each stage of the pipeline is a separate module: `card` (detection and scanning) → `media` (classification and shot time, without full-file reads) → `library` (content index and ledger) → `plan` (what goes where) → `plan::execute`.

## Roadmap

- Unified desktop app (Tauri): import view with live presets, a first-run preset sheet, and a library browser.
- Culling: blur, misfire and closed-eye suggestions.
- Burst and bracket grouping: similar frames within a time window, auto-labelled, pick the best.
- XMP sidecars, so ratings and labels show up in Lightroom, darktable and Capture One.

## Building

```sh
cargo build --release                                  # native
cargo build --release --target x86_64-pc-windows-gnu   # Windows from Linux (needs mingw-w64)
```

MIT licensed.
