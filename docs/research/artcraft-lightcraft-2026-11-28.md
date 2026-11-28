# LightCraft (ArtCraft) vs siftshot: what to learn, reuse or skip

Read-only study of 28 Nov 2026. Sources are shallow clones: `storytold/lightcraft` @ `6a165c7`, `storytold/photocraft`, `storytold/craft-libs` @ HEAD (LightCraft pins `b2d2a1e9`), and `storytold/craft-wiki`. They are in
`/private/tmp/claude-501/-Users-isaacrowntree-src-personal/a94ca3c4-5a1e-411c-a1d7-a3caf51ce079/scratchpad/artcraft/`.

- Unless marked otherwise, paths are relative to `lightcraft/`. `craft-libs/…` means the shared library repo.
- siftshot paths are relative to `~/src/personal/siftshot`.
- Nothing was built or run. All numbers come from LightCraft's own docs and tests, not from measurements of mine.

---

## 0. Headline

**What LightCraft is.** A pure-Rust, egui-based clone of Lightroom covering both the library and raw development. It is large:
- ≈390k lines of Rust in 29 crates plus 3 apps (desktop, CLI/MCP, WASM web).
- 226 engine commands.
- 28 WGSL shaders.

**How finished it is.** It is honest about being **alpha**. `docs/target-app-parity.md` puts it at:
- "ready for real work ~62%", and "mainstream practitioner ~51%";
- 340–600 agent-hours to beta.

`docs/gaps.md` is a frank, ranked list of what is missing. The main gaps:
- Camera colour is estimated, not measured.
- AI masks are heuristics.
- No macOS test leg in CI.
- No GPU tests in CI.

**Licence.** LightCraft, PhotoCraft and craft-libs are all **MIT OR Apache-2.0** (`LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, workspace `license`). That is the same as siftshot, so code can legally be copied or depended on with attribution. GitHub's API reports "Apache-2.0" only because it detected one of the two files. Exceptions are in §10.

**Where siftshot is already ahead:**
- **Lightroom round trip.** siftshot *writes* `crs:` develop settings and `xmpDM:pick`. LightCraft writes neither: it uses a private `lc:flag` and `lc:settings` JSON, so Lightroom can't see LightCraft's flags or edits.
- **Culling.** siftshot has faces, eyes, aesthetics, taste learning and people. LightCraft has a 138-line classical focus/burst scorer (`crates/pipeline/src/cull.rs`).
- **Camera-card import, tethering and travel sync.** LightCraft has no tethering (gap #17) and no sync.
- **Edits follow renames.** siftshot keeps identity by content and carries all per-photo records on rename. LightCraft identity is path-only once a file moves outside the app.
- **Multi-platform UI testing with real input.**

**Where LightCraft is far ahead:**
- The raw engine: own decoders for nearly every format, demosaic, a DNG colour model, and a scene-referred float pipeline mirrored on wgpu.
- The depth of develop tools: curves, HSL, grading, NR, masks, heal and geometry.
- Reading Lightroom: a full `crs:` read map, `.lrcat` import, and preset and profile import.
- Catalog persistence engineering: an append-only journal with snapshots.
- Its command registry and automation surface (control protocol plus MCP).
- Its preview cache.
- Its engineering gates: layer check, crate-root lint check, proptest, corpus with SHA-256 pins, skip reporting.

**Top recommendations** (detail in §11):
1. **Process versions for `Edit`** (adopt the idea).
2. **Read Lightroom's `crs:` back into siftshot** (adapt `craft-crs` or its mapping table).
3. **A Rust-side command registry** driving keys, menus, a command palette and an automation/MCP surface (adapt).
4. **Ranged embedded-preview reads plus a never-persisted derived index** for big libraries over NAS/USB (adopt).
5. **Engineering gates:** crate-root `deny(unwrap_used, panic…)` and `forbid(unsafe)` with a named allowlist, a hostile-input sweep, `skip!` reporting, and corpus manifests pinned by hash (adopt).
6. **Optional true raw develop through `craft-raw`** (adapt, later, behind a feature). It is a git-only dependency and alpha.

---

## 1. Lightroom interop

### LightCraft

**XMP sidecars.** Code is in `crates/engine/src/sidecar.rs`, `crates/meta/src/xmp.rs` and `craft-libs/crates/metadata/src/{xmp,xmp_merge}.rs`; the spec is `docs/xmp-interop.md`.

- **Source of truth.** The catalog is the source of truth; sidecars are an optional mirror. Auto-write is **off** by default (`library.xmpPreferences {autoWrite, naming}` in the library's `prefs.json`). A slider drag writes once, at the end of the drag.
- **Naming.** The default is `<stem>.xmp`; `naming: "full"` gives `<file>.xmp`. Reading accepts both names.
  - When files share a stem, the stem sidecar goes to the raw first, otherwise the first file by name; the rest get `<file>.xmp` (`Session::sidecar_naming`, issue #1905).
- **What is written:**
  - `xmp:Rating`, `xmp:Label`
  - `dc:title`, `dc:description`, `dc:rights`, `dc:creator`, plus `xmpRights:*`
  - IPTC location fields, capture date, GPS
  - keywords as `dc:subject` plus `lr:hierarchicalSubject`
- **Flags** go to a private `lc:flag` (`pick|reject|none`), not `xmpDM:pick`. On read, `xmp:Rating=-1` is treated as reject.
- **Develop settings** go to `lc:settings`: the whole `DevelopSettings` as JSON. `docs/xmp-interop.md:100` says: "LightCraft doesn't write `crs:`".
- **Merging into an existing sidecar** follows `MergeRules::owned` / `owned_if_present`:
  - LightCraft's own properties are replaced, or removed when it has no value.
  - Everything else (`crs:`, `xmpMM:History`, unknown namespaces) is kept byte for byte. Ownership is decided by namespace URI, never by prefix.
  - An unparseable sidecar is first backed up to `<name>.xmp.bak-<datetime>`.
  - Writes are atomic: temp file, fsync, rename (`crates/catalog/src/safe_file.rs`).
- **Conflicts on read:** the sidecar wins for every field it states, except that a valid embedded capture time wins over the sidecar.
  - Develop settings come from `lc:settings` first, then from mapped `crs:`.
  - `readMetadataFromFile` never writes back (#934), so it doesn't bury later Lightroom edits under `lc:settings`.
  - Packets with `crs:AlreadyApplied="True"` are skipped.
  - Synchronize Folder treats a sidecar as newer only if it was saved after import or after the last edit. The doc admits the weakness: there are no per-field change times, so reading updates is never the default.
- **`crs:` read map** (`docs/xmp-interop.md` §"Reading crs:"). 2012+ fields only. Covered:
  - basic tone; WB with mired logic for relative-WB raws
  - HSL; B&W mixer; parametric and point curves; split toning and colour grading
  - sharpening and NR; vignette; grain; lens and CA; defringe; calibration
  - Upright mode (not its matrices); crop
  - `RetouchAreas`, via `crates/engine/src/crs_masks.rs`
  - mask groups: gradient, radial, brush, Subject/Sky, luminance/depth range
  - Not mapped: `CameraProfile`, red eye, lens blur, AI features.
- **Embedded XMP** is read from raw, DNG and JPEG only when there is no sidecar. It is never written into originals, except by Convert to DNG.
- **MWG face regions** are read only.

**Lightroom Classic `.lrcat` import.** Code: `crates/engine/src/lightroom_{catalog,sqlite,archive,backup,folder,job}.rs`; doc: `docs/lightroom-catalog-import.md`.

- **Reader.** A clean-room, read-only **SQLite page reader**, not a SQL engine (`craft-sqlite` helpers). It also reads committed WAL pages.
  - Hard limits: 16 GiB, 1M rows, 64 MiB per record.
  - It refuses a catalog that changes during the read.
- **What comes across:**
  - rating, `pick`, colour label, capture time, XMP
  - hierarchical keywords
  - virtual copies (`masterImage`, `copyName`)
  - collections and collection sets; smart collections become static albums
  - develop settings, through the `crs:` mapper
- **What is not imported:**
  - stacks
  - publish services
  - Process Version
  - history and snapshots: kept only as zlib-JSON archives (`Interop/lightroom-import-N.lca`)
- **Re-import identity.** `Interop/lightroom-index.json`, keyed by `Adobe_storeProviderID` plus image id plus path, so re-imports don't duplicate.
- **Other paths and limits:**
  - Lightroom backup `.zip` files import directly.
  - Measured: 2,740 photos in ~2.4 s.
  - There is **no export back** to Lightroom (gap #13).

**Presets and profiles** (`crates/engine/src/preset_import.rs`):
- `.xmp`, `.lrtemplate` (Lua tables), "DNG presets", `.zip`, Luminar, and its own `.lcpreset`.
- Unmapped fields are reported per preset.
- PV2010 fields are approximated.
- Local-adjustment `.lrtemplate` files become mask effects.
- `.dcp` camera profiles are parsed (`crates/raw/src/dcp.rs`); `.cube` LUTs are used as creative profiles.

**DNG:** lossless Convert to DNG and Render to DNG (`crates/raw/src/dngwrite.rs`).

### siftshot today

From ADR 0005, `src/xmp/mod.rs` (1,575 lines), `src/xmp/doc.rs` and `src/lightroom.rs`.

**Writing:**
- It writes `<stem>.xmp` for raws and lone DNGs (with `photoshop:SidecarForExtension`).
- Mapped fields:
  - `xmpDM:pick`, `xmp:Rating`, `xmp:Label`
  - `crs:` Exposure2012, Contrast2012, Highlights2012, Shadows2012, Vibrance, Saturation, and WB converted from as-shot Kelvin
  - the exact crop and angle in sensor orientation
  - `crs:RetouchAreas` for dust
  - LensProfile defaults
  - keywords, IPTC, and opt-in AI or People keywords
- The merge is byte-preserving with **ownership markers under `siftshot:`**. siftshot replaces a group only when Lightroom's value is neutral, is still what siftshot wrote, or the user just changed it in siftshot (`Force`). Otherwise Lightroom wins.
- **Catalog awareness.** The writer holds sidecars for photos already in a Lightroom catalog (`in_lightroom`, `held_for_lightroom`, `tests/xmp_catalog.rs`).
- `lightroom::relink` rewrites `.lrcat` paths after siftshot moves files. It refuses to run while the lock is held, backs up first, and verifies afterwards.

**Reading:** only **marks** come back (`lightroom_marks`, `read_back`). Lightroom's `crs:` edits are not read into siftshot.

**Not done:** presets, `.lrcat` import, and DNG writing.

### Verdict

siftshot's write side and conflict model are **better than LightCraft's** for a "cull here, develop in Lightroom" workflow:
- per-group ownership markers versus LightCraft's whole-namespace ownership;
- real `crs:` and `xmpDM:pick` versus private fields.

The gap is **reading**. siftshot can't show or keep a photo's Lightroom edit.

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **Read `crs:` develop settings back.** Map Exposure/Contrast/Highlights/Shadows/Vibrance/Saturation/WB/crop/angle into `Edit` when siftshot has no edit of its own, and render a "Lightroom edit (approximate)" badge. Reuse `craft-libs/crates/crs` (645 lines; reads and writes `crs:` numbers, curves and crop; depends on `craft-metadata` and `craft-xml`), or copy its field table and `docs/xmp-interop.md` §"Reading crs:" as the spec. | **Adapt** | Fills siftshot's main interop hole. siftshot already has the XML tree (`xmp::doc`), so copying the *mapping* is lighter than taking three git crates. |
| 2 | **Back up an unparseable sidecar** to `.xmp.bak-<ts>` before any rewrite, instead of only skipping it. | Adopt | Cheap. Today siftshot leaves such sidecars alone, which is safe; the backup only matters if a "repair" option is ever added. |
| 3 | **Skip packets with `crs:AlreadyApplied="True"`** (baked-in exports) when reading. | Adopt | One line, and avoids double-applying an edit. |
| 4 | **Rank shared-stem files** (raw first, then `<file>.xmp` for the others) so a JPEG-only sibling of a RAW+JPEG pair can carry its own sidecar if ever needed. | Skip for now | siftshot deliberately keys a pair to the RAW, and Lightroom reads only stem sidecars for raws. |
| 5 | **`.lrcat` import** through a page reader. | Skip (or a small read-only subset) | siftshot already opens `.lrcat` with rusqlite (bundled C SQLite, fine under its licence policy). A *read-only "pull Lightroom picks/stars/labels/keywords"* using rusqlite is the only part worth doing, and it fits ROADMAP's "warn about catalog-only metadata". |
| 6 | **Preset import** (`.xmp`/`.lrtemplate`). | Skip | siftshot's `Edit` has 10 sliders; presets would mostly be "unmapped". |

---

## 2. Non-destructive edit storage and identity

### LightCraft

**Where edits live.** Edits live in the catalog: `Photo.develop: Arc<DevelopSettings>`, `versions`, `history` (cap 200), `history_cursor` (`crates/catalog/src/model.rs`).
- Every change is an `Op` (`SetDevelop`, `PushHistory`, `Relink`, `SetFile`, `Batch`…) applied and journaled.
- Sidecars are an optional mirror.

**Identity:**
- `PhotoId(u64)` plus a **path** (`Source::File`).
- `content_hash` is a SipHash-1-3 over the *whole file* (`crates/preview/src/hash.rs`). It is used for dedupe, cache keys, `findMissing` and the `sameContent` rule.
- Volume serial plus file index (`safe_file::same_file`) is used only to answer "is this target an original?"; it is never stored as identity.

**Moves:**
- Inside the app (rename, move, folder rename): the file and its sidecar move first, then an undoable `Op::SetFile`.
- Outside the app: the photo shows as missing. Recovery tools: `library.findMissing` (same name and size, or same content), `folder.updateLocation`, Synchronize Folder.
- A background availability worker keeps a sleeping NAS from stalling the UI (`crates/engine/src/availability.rs`).

**Versions** are named snapshots, plus Auto versions when you leave an edited photo (20 kept).
- Virtual copies use `copy_of`, sharing the file but having their own settings and history.
- Copy, paste, sync and auto-sync of settings are coarse groups (`crates/engine/src/sync_same.rs`).

**Process versions** (`docs/process-versions.md`). The rule: "A change that alters how existing settings render ships as a new process. V1 is frozen." There are V1–V14. Cache keys include the process.

### siftshot today

- `<library>/.siftshot/edits.json`, keyed by library-relative path of the shot's key file (the RAW of a pair).
- Writes are atomic (temp file, rename), and the `records::touch` bookkeeping feeds sync.
- `Edit::sanitize` clamps hostile values.
- Renames, tidy, segments and sync carry `PER_PHOTO` records.
- The content index is BLAKE3; thumbnails are keyed by size plus the first and last 64 KB.
- Undo is a frontend stack of 200 steps (`app/frontend/src/lib/undo.ts`), per session only.
- No versions or snapshots, no virtual copies, no per-photo history.
- ADR 0001 says "no backwards compatibility… library data is the exception".

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **Process versions.** Add `process: u16` to `Edit`. Freeze the maths behind each number in `develop.rs` *and* `gldevelop.ts`, and give new edits the latest. A retune ships as a new process instead of silently changing every saved photo. | **Adopt** | ADR 0001 forbids discarding library data, but today any change to `tone()` or `gldevelop.ts` silently changes every past edit and export, and the XMP `crs:` equivalence drifts. This is the most important idea in LightCraft for siftshot. It costs a match arm per changed operator. |
| 2 | **Fsync before rename everywhere.** These do `std::fs::write` then `rename` with no `sync_all`:<br>• `src/develop.rs:317-320` (`edits.json`)<br>• `src/library.rs:452-454` (the shared writer behind `flags`, `ratings`, `labels`, `keywords`, `iptc`)<br>• `src/library.rs:277` (`hashes.tsv`)<br>siftshot already has fsyncing helpers that do it right: `records::write_atomic` and `xmp::write_atomic`. LightCraft's `safe_file.rs` and craft-libs' `craft-atomic` do the same. | **Adopt** | `edits.json` and `flags.json` each hold a whole library's data in one file. A power cut, or yanking a USB library drive, after a rename without fsync can leave them truncated or empty on some filesystems. The fix is to switch these calls to `records::write_atomic`. |
| 3 | **Per-photo history plus named snapshots** stored next to edits (e.g. `.siftshot/history.json`, capped), surviving restarts. | Adapt, later | Useful once develop grows. Session undo is enough for culling. |
| 4 | **Virtual copies.** | Skip | Doesn't fit siftshot's "a shot is a file pair" model and complicates XMP and sync. |
| 5 | **Background availability worker** for offline volumes. | Already have | `catalog` plus the offline `thumb://?s=&m=` covers this. |

---

## 3. Library and catalog design

### LightCraft

**Persistence** (`crates/catalog/src/journal.rs`, `docs/catalog-persistence.md`):
- Files: `catalog.snap` (JSON snapshot) plus `catalog.log` (JSON lines `{seq, crc, op}`). Load = snapshot + replay.
- Damage handling: a torn tail is truncated; mid-log damage is set aside as `.damaged-<seq>`.
- Writes and compaction:
  - A dedicated log thread fsyncs, so one flag costs 0.2 ms instead of 305 ms.
  - Failed writes are held and retried, and counted as "unsaved".
  - Compaction runs in the background at 2,000 records or 16 MiB.
- Format upgrades keep the old files; a newer format is refused untouched.
- Locking: `catalog.lock` is an OS lock (`File::try_lock`) plus an owner hint.

**Derived indexes** (`crates/catalog/src/index.rs`): lazy `OnceLock` maps (stack, album, content, folder, name, search text) that are **never saved**, built on first use and updated incrementally by `Catalog::apply`.

**Import** (`crates/engine/src/import.rs`):
- Steps: probe in parallel, dedupe by content, then add in place / copy / move into `Originals/YYYY/YYYY-MM-DD/`, then apply sidecars, preset and keywords. The whole import is one undo step.
- **Move is two-phase** (`import_move.rs`): place the file by hard link or verified copy, and delete the source only after the catalog is saved.
- Rename templates (`{name} {seq:N} {date:%Y%m%d} {camera} …`) are shared by import, batch rename and export.
- There is a watched folder.

**Albums, smart albums and search:**
- Smart albums are a recursive `RuleSet` (All/Any/None, ~60 fields), with cycle detection (`crates/catalog/src/rules.rs`).
- Search takes fielded tokens such as `rating:>=3` and `person:"…"` (`query.rs`).
- Keywords are `parent|child` strings with synonyms and keyword sets.

**Previews** (`crates/preview`, `crates/engine/src/media/{source,cache}.rs`):
- Sizes: thumbnails at 128/256/384/512, Preview ≤2560, Full.
- Disk key: (content hash, settings hash, size, `RENDER_CACHE_VERSION` = 88).
- Files are `.lcthumb` (JPEG under a non-picture extension, so OS galleries ignore them).
- LRU down to 80% of a max(2 GiB, photos × 1.5 MiB) budget.
- Memory: 384 MiB for thumbnail sources and 128 MiB for rendered previews.
- **Smart previews:** ~1 MB scene-linear proxies, so photos stay editable while offline.

**Faces:** YuNet plus SFace/AuraFace on an own ONNX interpreter. Embeddings live outside the catalog in `face-embeddings-<model>.bin`, tagged with the model id and SHA-256. Partial.

**Map:** none. "Show on Map" opens OSM. There is offline reverse geocoding from GeoNames (downloaded on request) and GPX auto-tagging.

**Scale:**
- 85k photos open in 1.7–4.7 s.
- At 100k, smart-album counts take ~14 ms.
- The 100k grid test is still pending.
- Import hashes every raw whole: ~1 s for a 25 MB file over a NAS. They list this as a gap.

### siftshot today

- **Library data:** per-photo JSON maps (`flags`, `ratings`, `labels`, `keywords`, `iptc`, `edits`) plus the `imported.tsv` ledger, the BLAKE3 content index, and the catalog JSON per library for offline browsing.
- **Collections:** smart collections are a flat `Query` over flags, stars, labels, dates, camera, lens, folder, text and people (`src/collections.rs`).
- **Thumbnails:** ladder 160/400/1280/2560, keyed by size plus the first and last 64 KB, LRU at 2 GB, with a 128 MB in-memory LRU of loupe frames.
- **Import:** idempotent card import into shot-date folders, with verify.
- **Search:** SigLIP text search with streamed vectors (28 ms p95 at 50k).

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **Never-persisted derived indexes** (`OnceLock` maps rebuilt on load, updated on each write) for folder→photos, label→photos and keyword→photos behind smart collections and filters. | **Adopt** | Removes repeated whole-map scans as libraries reach 50–100k. It is pure Rust, small, and needs no format change (fits ADR 0001). |
| 2 | **Cheap-key first, full hash later.** LightCraft's gap #26 shows the cost of hashing whole raws at import and browse time. siftshot already keys thumbnails cheaply; make sure no browse path waits on BLAKE3 of a whole file from a NAS or card (import verify needs the full hash; browse doesn't). | Adopt (check) | LightCraft measured ~1 s per 25 MB file over SMB. |
| 3 | **Two-phase move** for tether "move mode" and any future "move from card": hard link or verified copy, commit records, then delete the source. | Adopt | siftshot's tether import already moves. Make sure the source is deleted only after `imported.tsv` and the records are fsynced. |
| 4 | **Fielded search tokens** (`rating:>=3`, `camera:a7`, `lens:35`, `person:"…"`) in the search box, falling through to SigLIP text for the rest. | Adapt | Collections already have the predicates. A parser gives power users a keyboard path. |
| 5 | **Nested rule groups** (All/Any/None) for smart collections. | Adapt, later | Flat queries cover most culling needs. |
| 6 | **Rename templates** shared by import, export and rename. | Adapt | siftshot's export writes `<stem>.jpg` only. Wedding and event users expect `{date}_{seq}`. |
| 7 | **Journal plus snapshot catalog.** | Skip (for now) | siftshot's per-photo JSON files are simple, diffable and synced per record. Move to a journal only if write amplification of large `flags.json` files shows up in profiles; LightCraft's design (CRC per record, torn-tail truncate, background compaction, keep old formats) is the model if so. |
| 8 | **Thumbnail files under a non-picture extension.** | Adopt (trivial) | Keeps OS photo apps and Spotlight previews from indexing siftshot's cache, if they currently do. |
| 9 | **Smart previews** for offline editing. | Adapt, later | siftshot already browses offline from cached rungs. A 2560 rung plus `Edit` lets you edit offline if `gldevelop` runs on the cached rung. |

---

## 4. RAW pipeline and colour

### LightCraft

**Decoders.** All own code, pure Rust: `craft-libs/crates/raw`, 37k lines, plus `crates/raw` for colour.
- Sony ARW, including cRAW, lossless, and ARW6 "HQ" via an own LLVC decoder that does a full-frame file in under 1 s.
- Canon CR3/CRX, CR2 and CRW.
- Nikon NEF (not HE/HE★); Fujifilm RAF, Bayer and X-Trans; PEF, SRW, RW2.
- DNG: LJ92, lossy, deflate, JXL, LinearRaw, ProRAW.
- ORF uncompressed only. The compressed decoder was **withdrawn pending provenance review** (#3775).
- Coverage: 557 of 1,446 Adobe models verified; ~94% of photographers' cameras decode.

**Demosaic and highlights:**
- AHD by default, plus PPG, bilinear and own X-Trans.
- Demosaic runs on the **white-balanced mosaic**, then divides the balance back out.
- Previews and thumbnails are **binned from the mosaic**, with no full demosaic.
- Highlight reconstruction works from nearby chroma (`craft-libs/crates/develop/src/sensor/highlight.rs`).

**Colour:**
- The DNG 1.7 dual-illuminant model goes to linear Rec.2020.
- For non-DNG raws, camera colour comes from one of: 10 bundled profiles, 52 spectral matrices (from rawtoaces), or **a per-file fit to the embedded JPEG** (3×3, hue table, 32-knot tone curve, held-out acceptance gate; median ΔE ~5).
- Gap #1: camera colour is "estimated, not measured".

**Pipeline:**
- Scene-referred float throughout; colour work in OkLCh.
- A log-domain tone map baked into a 4096-entry LUT shared by CPU and GPU.
- Output spaces: sRGB, P3, Adobe RGB, ProPhoto, Rec.2020.
- Own ICC module (`craft-cms`), with moxcms for monitor LUT profiles.

**Display profiles** (`docs/display-profiles.md`):
- macOS: the profile of the screen showing the window.
- Windows: Windows Color System, per monitor (`crates/wincolor`).
- Linux: colord.
- The loupe renders **directly into the display's primaries**. Soft proofing works.
- HDR export uses gain maps, AVIF and PQ, but there is no HDR display (eframe's surface is 8-bit).

**Lens:**
- An own reader for the lensfun XML format, converted into DNG warp and vignette polynomials.
- The lensfun database (CC BY-SA) is offered on first launch, pinned by SHA-256, and never bundled.
- Vendor in-file distortion for some Sony, Fuji, Nikon and Panasonic bodies.
- Gap #8: profiles not validated against Lightroom, no picker.

**GPU** (`crates/gpu`, `docs/gpu-pipeline.md`):
- wgpu compute on Metal, Vulkan and DX12; on Windows DX12 only, after a Vulkan driver crash.
- The **CPU path is the oracle.** Both renderers share the stage plan and cache keys, and the tables are *generated into the WGSL prelude from the CPU values*.
- Equivalence tests: mean < 0.5 LSB, max ≤ 3 LSB.
- Failure safeguards:
  - The alpha channel is cleared first, as a sentinel for unwritten pixels.
  - An all-black result is re-rendered once on the CPU.
  - Submissions are split into ~4 MP bands to avoid the iGPU watchdog.
  - A GPU-crash marker makes the next launch start on the CPU.
- Measured on a 24 MP ARW: exposure drag 3.9 ms (GPU) vs 22–42 ms (CPU); export 0.3 s vs 1.0–1.4 s.
- The equivalence tests do **not** run in CI.

### siftshot today

- Develop runs on the **camera's embedded full-size JPEG**: 8-bit `RgbImage`, with rayon (`src/develop.rs`).
- WebGL preview mirror in `gldevelop.ts`, `glens.ts` and `gldust.ts`, checked by the UI e2e.
- DNG raw develop only when a DNG carries no preview (`src/dng.rs`, `src/ljpeg.rs`).
- Lens correction (ADR 0016): file data first (Sony params, DNG opcodes), then lensfun as a downloaded component, as a 64-entry radial table applied in linear light.
- HEIF through ImageIO on the Mac.

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **CPU is the oracle, GPU is the mirror, and the shared tables are generated.** Generate `gldevelop.ts` constants (tone LUTs, curve knots, lens table layout, matrices) from Rust at build time, the way specta already generates bindings, and keep a numeric parity test with explicit LSB bounds. | **Adopt** | siftshot already maintains the maths twice (CLAUDE.md rule). Generation removes a class of drift bugs. |
| 2 | **Ranged embedded-preview reads**: read a 4 KiB prefix, plan the byte ranges, fetch only those (`docs/raw-preview-reads.md`: 5.9 MB instead of 59 MB, 0.96 s instead of ~10 s over SMB). | **Adopt** | siftshot's `preview.rs` already seeks to the ARW IFD0 JPEG. Check that no path reads whole files on NAS or USB 2 cards, and add a test that fills skipped bytes with 0x00/0xFF and expects the same preview, as their corpus test does. |
| 3 | **Render into the display's primaries** on wide-gamut Macs (P3) instead of sRGB. | Adapt | WebGL in WKWebView can output `display-p3` (canvas `colorSpace: "display-p3"` / `drawingBufferColorSpace`). Cheap if edits stay in linear light. |
| 4 | **Real raw develop via `craft-raw` plus the `craft-develop` sensor stage** (decode, white-balanced AHD, highlight reconstruction, DNG colour model), behind a feature, for the 100% view and export of an edited photo. | Adapt, later | Pure Rust and permissively licensed, and the ARW coverage is excellent. But it is **git-only** (not on crates.io; the crates.io `craft-cms` belongs to an unrelated owner, `aphrody-labs`), moves fast, is alpha, and non-DNG colour is still estimated (gap #1). siftshot's "develop on the camera's own rendering" is a deliberate strength for culling: it matches what the photographer saw. Revisit when the camera-colour gap closes. |
| 5 | **Per-file colour fit to the embedded JPEG** (`crates/engine/src/camera_preview.rs`). | Inspiration | Only useful if 4 happens. It is how they make raw renders look like the camera's. |
| 6 | **Lens: lensfun polynomials converted to DNG `WarpRectilinear`.** | Already equivalent | siftshot's ADR 0016 makes the same choices (file data first, lensfun downloaded, never doubled). LightCraft's vendor tables (`craft-libs/crates/raw/src/arw_lens*.rs`) could fill in Sony bodies siftshot doesn't decode yet. |
| 7 | **GPU-crash marker → CPU next launch**, and an all-black or alpha-sentinel check on WebGL output. | Adopt | Small; protects against bad WebGL drivers on Windows. |

---

## 5. Develop tools

### LightCraft

**One edit model** (`crates/develop/src/settings.rs`), mirrored in `craft-libs/crates/develop-model`. It has:
- profile, WB modes, light, HDR, curves (parametric with movable splits, plus point RGB/R/G/B)
- 8-band mixer, B&W mix, point colour, grading wheels
- texture, clarity, dehaze; sharpening; luminance and joint colour NR
- optics, geometry and Upright, crop
- masks: brush, linear, radial, colour/luminance range, Subject/Sky heuristics, SAM 3 Object/Describe
- spots: heal, clone, fill (PatchMatch)
- red eye, lens blur, grain (crystal model), calibration
- per-section enable switches

**Control specs** (`crates/develop/src/controls.rs`): one `controls!` macro generates `CONTROLS: &[ControlSpec {id, label, section, min, max, default, step, decimals}]` plus `get` and `set` by id. The UI, MCP, CLI and presets all use it.

**Auto:** a recipe fitted to Lightroom's Auto on 24 Sony raws (`craft-libs/crates/develop/src/auto.rs`).

**Presets:** partial JSON; `amount` 0–200% interpolates from the photo's original state.

**Honest gaps:**
- AI masks are heuristics unless SAM 3 is downloaded (Meta licence, no mirror).
- No generative remove.
- AI denoise ships no weights; the default is classical BM3D.
- Upright is tuned on synthetic scenes only.

### siftshot today

- `Edit` has: angle, crop, exposure, contrast, highlights, shadows, temp, tint, vibrance, saturation, lens auto/off, and dust spots.
- Ranges are hard-coded in `sanitize()` and again in the Svelte panel and `gldevelop.ts`.
- No curves, HSL, NR or masks.

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **A control-spec table in Rust** (`id, label, section, min, max, default, step`) generated into TS through specta. `sanitize()`, the DevelopPanel sliders, reset-to-default and the XMP mapping all read it. | **Adopt** | One source of truth for ranges that live in three places today. It is also what a preset, copy/paste or MCP feature would need. |
| 2 | **Copy/paste/sync settings across a selection** (⌘⇧C / ⌘⇧V, Lightroom keys) with a "which groups" choice. | Adopt | Basic culling-to-delivery need, and small with `Edit` as it is. |
| 3 | **Auto tone recipe** (fitted exposure slope plus fixed H/S/C), as a starting point button. | Inspiration | The recipe in `auto.rs` is a few constants fitted to Lightroom. Siftshot could fit its own on the owner's library. |
| 4 | **Masks, heal, curves, HSL, grading, NR.** | Skip | That is LightCraft's whole product. siftshot's position is cull first, light edit, then Lightroom (ADR 0005). Each tool would need a WebGL twin and an XMP mapping. |
| 5 | **Parametric tone curve** if one more tool is added. | Adapt, maybe | It maps to `crs:ParametricShadows/Darks/Lights/Highlights` and splits, so it would survive into Lightroom. |

---

## 6. Culling and AI

### LightCraft

- Assisted Culling (`crates/pipeline/src/cull.rs`, 138 lines):
  - a Laplacian focus score (90th percentile of 16×16 blocks at 512 px)
  - clipping
  - bursts within 10 s grouped by a tiny signature, with optional auto-stacking
  - "no eyes-closed / expression detection" (parity row LR-LIB-CULL 🟡)
  - Window ▸ Bursts lets you fix groups by hand, and hand-made groups are kept when culling reruns.
- Faces: YuNet plus SFace/AuraFace, people panel, partial.
- AI masks via SAM 3 on candle (Metal, or WGSL elsewhere): ~0.6 s per photo on an RTX 5070 versus ~33 s on CPU.
- AI integrations (`storytold/craft-ai-integrations`) are a "first draft" BYO-key layer; keys go in the OS keychain.

### siftshot today

siftshot is far ahead: SigLIP search and tags, taste model, blur, misfires, closed eyes, soft faces, head pitch, Vision aesthetics, people clustering, library-wide near-duplicates.

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **Hand-corrected bursts survive a re-run** ("Regroup bursts I arranged by hand" opt-in). | Adopt (if not already) | A user fixing a stack shouldn't lose it when `cull-v4.json` is rebuilt or the cache key version moves. |
| 2 | **Face-embedding store tagged with model id plus weights SHA-256** in the file header (`"LCFE"` v3). | Already equivalent | siftshot re-embeds stored crops on model switch (ADR 0018). |
| 3 | Everything else in LightCraft's culling. | Skip | Weaker than siftshot's. |

---

## 7. UI/UX

### LightCraft

**Layout.** Like the *newer* Lightroom desktop: one window with views, **no Classic module switcher** (`docs/ui-parity.md`).
- Views: justified Photo Grid and Square Grid (`G`/`⇧G`), Detail (`D`), Compare (`⇧C`), Survey (`N`, up to 48), Reference (`⇧R`), People.
- Panels: right-hand panels (Edit, Crop, Remove, Masking, Info, Keywords, Versions, History), a tool strip, a filmstrip.
- Library, Tools and Presets panels can be docked (craft-ui), with the layout saved in `ui.json`.

**Before/after** with four layouts (`Y`, `⇧Y`, `⌥Y`, `⌥⇧Y`); `\` shows the original.

**Interactive histogram** (`panels/histogram.rs`): hover a zone to name it, drag it to move the matching slider, double-click to reset, one undo step per drag.

**Slider pattern** (`src/widgets.rs`, `panels/edit/sliders.rs`):
- Double-click the name to reset, and the tooltip says so (#1436: people couldn't find it).
- Click the value to type a number; drag the value to scrub.
- The **scroll wheel only acts after the slider is "armed"**, so scrolling the panel doesn't nudge sliders.
- `beginInteraction`/`endInteraction` makes one drag one undo step.
- Alt-drag shows a clipping or mask preview.

**Canvas handles.** Every handle drawn on the photo has a focusable stand-in, so arrow keys can move crop handles, spots and mask pins (`src/canvas_keys.rs`).

**Info overlay** with three modes (`⌘I`), each line chosen in View Options.

**Activity stack** (`docs/background-tasks.md`). One stack for all long work. Each task is an RAII guard with a `kind`, units, a cancel mode and a queue. **"Don't add a progress window, panel or progress toast of your own."** Agents see the same list.

**Errors.** Typed `ErrorKind`, for example `ModelMissing(AiModel)`; the UI decides on the kind, never on the message.
- A blocking "library can't open" window offers Try Again / Choose Another / Continue Without Saving / Quit.
- Notices cover damaged settings files and low disk.

**First run.** A six-page Welcome tour, each page pointing to a menu path; an empty library shows Import and Import Lightroom Catalog buttons; procedural demo photos (`crates/scenes`) are used for `--demo` and tests.

**Themes.** Role-named tokens (`src/theme.rs`) and four themes. Contrast ratios are asserted in unit tests, and the active selection uses a two-tone ring.

**Accessibility:**
- An AccessKit tree audit test over every view, panel and 13 dialogs (`crates/ui-egui/tests/it/accessibility.rs`).
- No live regions found, and never tried with a real screen reader.

**i18n:**
- English source text is the key (`tr("Exposure")`), with JSON catalogs per language: 18 languages, many of them partial.
- `build.rs` generates `tr_format!` so translation placeholders are **checked at compile time**.
- A gaps report lists what is missing instead of failing the build.

**Menus.** One model drives the native macOS menu (muda), the in-window menu and `ui.menu.tree`.

**Keyboard map.** Three tables are merged: engine `cmd!` specs, `UI_COMMANDS` and parameterised `ALIASES` (e.g. `Shift+X → photo.flag {reject, advance}`).
- A `no_conflicting_bindings` test.
- A user keymap editor, storing only the differences in `ui.json`.
- Lightroom-desktop based, with documented deliberate departures.
- Tab is not bound, for accessibility (the same choice as siftshot's ADR 0011).

**Settings:** search across tabs. Export dialog: presets, many formats, sizing, file-size cap, output sharpening, metadata policy, strip GPS, text or image watermark, naming tokens.

**Missing or weak:**
- No Map module; Print is PDF only; no Slideshow module; no video.
- Brush feel.
- Context menus not audited against Lightroom.

### siftshot today

- **Views:** Svelte 5 views (Import, Library, Day, Month, Collections, People, Search, Sync, Tidy), Grid, Loupe, DevelopPanel, Inspector, CropOverlay.
- **Keyboard:** one key table (`app/frontend/src/lib/keys.ts`, ~80 bindings) that generates menus (`keymap.json`), hints, the overlay and `site/shortcuts.html`, plus ADR 0011's documented departures. WCAG single-key switch; layout-aware matching tested.
- **Look and feel:** light and dark tokens with `data-theme`; ~110 `aria-` attributes.
- **Gaps:**
  - No i18n.
  - No compare/survey, no before/after, no histogram.
  - No user keymap editing.
  - No export presets or watermark.

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **Compare (2-up) and Survey (N-up) views** with marks acting on the active photo, and a **before/after** toggle (`\` and `Y`). | **Adopt** | These are the culling views Lightroom users reach for when choosing within a burst. siftshot has stacks and suggestions but no side-by-side. Before/after is nearly free with `gldevelop` (render with the identity `Edit`). |
| 2 | **Slider pattern**: armed wheel, double-click label to reset with a tooltip saying so, click to type, drag to scrub, one undo step per drag, Alt for fine control. | **Adopt** | Small in Svelte, and fixes a real usability trap (accidental wheel nudges while scrolling the panel). |
| 3 | **Histogram** in the loupe and develop panel (computed in the WebGL pass), later draggable zones. | Adopt | Expected by every photographer; cheap from the existing render. |
| 4 | **Activity stack**: one place for import, index, cull, people, export and component downloads, with RAII guards in Rust, a `kind`, units and cancel, mirrored as one specta event. Ban ad-hoc progress toasts. | Adapt | siftshot has several feature-specific progress surfaces (tether bar, toasts, components sheet). One stack makes concurrent jobs legible and testable. |
| 5 | **Typed error kinds** across the Tauri boundary (`ModelMissing`, `LibraryOffline`, `LightroomOpen`, `NotSaved`…) generated by specta. The UI branches on the kind (e.g. "Install components"), never on message text. | Adopt | siftshot already degrades per ADR 0001. Typed kinds make those degradations consistent in the UI and testable. |
| 6 | **i18n with English-as-key** and per-language JSON, typed message functions generated for TS (placeholders checked by `svelte-check`), and a gaps report rather than a failing build. | Adapt, when wanted | Not urgent. If it happens, LightCraft's approach (and storytold/craft-i18n's TSV-plus-CI idea) is the right shape. |
| 7 | **User-editable keymap** saved as a diff, where reassignment *moves* a key, with a reserved list and a conflict test. | Adapt | `keys.ts` already has the table. Add overrides in settings plus a `no_conflicting_bindings` test in `keys-test.mjs`. |
| 8 | **Keyboard stand-ins for canvas handles** (crop corners, dust spots). | Adopt | siftshot's a11y bar is WCAG (ADR 0011). The crop overlay is probably pointer-only today. |
| 9 | **Contrast assertions on theme tokens** in a unit test (3:1 controls, 4.5:1 text), plus the two-tone selection ring. | Adopt | Cheap guard for `global.css` tokens. |
| 10 | **Empty-library state with real buttons**, plus generated demo photos for tests and screenshots. | Adapt | `testkit` already synthesises cards; reuse it for an in-app demo. |
| 11 | **Docking panels, the Print module, the Book module, the slideshow.** | Skip | Out of scope for a culling and library app. |

---

## 8. Automation, agents and testing the UI

### LightCraft

Every action is a **command**: `CommandSpec {id, label, menu, shortcut, params, enabled, run}` declared with `cmd!` (`crates/engine/src/cmd.rs`). Menus, keys, a JSON-lines **control protocol** on loopback (`docs/control-protocol.md`) and an **MCP server** (`crates/mcp`, `docs/mcp.md`) all dispatch by id.

The control protocol:
- Offers `engine.execute`, `ui.widgets`, `ui.clickWidget`, `ui.key`, `ui.dropFiles` and `ui.screenshot`.
- Is hardened: it rejects non-JSON lines (so a browser `fetch` can't smuggle a command in), allows at most 16 connections, and has idle timeouts.

The MCP server **refuses to start without `--automation-read-root` / `--automation-write-root`** and refuses file access outside them (the AGENTS.md rule).

Headless UI snapshots render the whole UI on the CPU (`lightcraft-cli snapshot --script tour.jsonl`), in any language.

UI tests use their own Headless harness (~130 files) plus egui_kittest. `xtask parity` checks that every command id cited in the parity checklist exists.

### siftshot today

- Commands and events are generated by tauri-specta (ADR 0009).
- The e2e suite drives the real app with real input on all three OSes (ADR 0012), through a test-only bridge on macOS.
- There is a CLI for most library operations.
- There is no MCP or general automation surface, and no single registry of user actions (keys live in TS, commands in Rust).

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **A Rust command registry for user actions** (`id, label, menu path, default key, params schema, enabled(state)`) exported through specta. `keys.ts` binds ids to handlers; native menus, a ⌘K command palette and the e2e "perform" step all dispatch by id. | **Adapt** | It unifies the key table (TS) with Tauri commands (Rust), and it is the prerequisite for item 2. Keep `keys.ts` as the binding layer so ADR 0011's matching logic stays. |
| 2 | **`siftshot mcp`** (stdio) exposing library queries and safe actions (search, flag, rate, label, keyword, collections, export, xmp dry-run), **with mandatory read and write roots**, and following CLAUDE.md's "never touch real media unless asked" rule as a server-side guard (dry-run by default for move, import and trash). | Adapt | The owner already works agent-first. LightCraft's root-gating and "unsupported → say so" rules are the right safety model. |
| 3 | **A `parity`-style doc check**: a test that every command or key id named in `docs/` or ADRs exists. | Adopt | Cheap, and keeps ADR 0011 and the shortcuts docs honest. |

---

## 9. Performance architecture

### LightCraft

**One memory budget**, `min(25% RAM, 1.5 GiB)`, split into: ½ engine caches, ¼ decodes in flight (`work_gate`), ⅛ GPU buffer pool.

**macOS memory:** `malloc_zone_pressure_relief` is the only `unsafe`, in `crates/sysmem`; peak RSS went from 1.9–2.3 GB to 0.83–0.99 GB.

**Stage cache:** each stage is keyed by exactly the inputs it depends on, so an exposure drag re-runs only `finish`.

**Source pyramid:** Thumb 512, Preview 2560, Full. Raws are binned from the mosaic for the smaller levels.

**Latency targets:** "≤16 ms draft, ≤60 ms loupe; export ≤1 s/24 MP JPEG". `cargo xtask bench` appends to `target/bench/history.jsonl` and fails `--strict` on a >20% regression.

**Journal writes** happen on their own thread, so a key never waits on the disk.

**Wedding cull numbers:** first photos of a 2,933-raw folder appear in 0.9 s. A 45 MP camera JPEG still takes ~150 ms to decode, so a held arrow key can outrun it (gap #26).

### siftshot today

- Three-lane thumbnail queue with 503 back-pressure, disk ladder, 128 MB loupe LRU.
- Benches exist (`examples/thumbbench.rs`, `searchbench.rs`, `cullbench.rs`, `perfcard.rs`), with T14 targets in the docs.

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **Bench history with a regression gate**: append each bench run to a JSONL file and fail on a >20% regression, run by `cargo xtask bench`. | Adopt | siftshot has the benches but no trend or regression tracking. |
| 2 | **One memory budget split by fractions** (thumbnail LRU, loupe LRU, decode concurrency, ML batch) derived from RAM. | Adapt | Today the budgets are fixed (128 MB loupe, 2 GB disk). A derived budget suits 8 GB travel laptops as well as 64 GB desktops. |
| 3 | **Write marks off the UI path**: a dedicated writer thread for `flags.json` / `ratings.json` with held-and-retried failures counted as "unsaved". | Adapt (measure first) | LightCraft measured 305 ms → 0.2 ms per flag on a slow sync. siftshot rewrites whole JSON maps per mark. Check P/X latency on a USB HDD library. |
| 4 | **`malloc_zone_pressure_relief` after big batches on macOS.** | Inspiration | Measure siftshot's RSS after a cull or index first. |

---

## 10. Platform, distribution and engineering practice

### LightCraft: platform

**Packaging:**
- DMG (signed and notarised), WiX MSI plus Azure Trusted Signing, deb/rpm, AppImage, Flatpak, Arch, FreeBSD, Nix, WASM.
- Releases are drafts with `SHA256SUMS.txt` (`docs/releasing.md`), plus a nightly channel with a signing policy.

**Self-update** (`craft-libs/crates/update`):
- A **signed TOML catalog with a detached Ed25519 `.sig`**, verified against a compiled-in public key, max 1 MiB, trusted for 24 h.
- Fallback to the GitHub Releases API with ETags, then scraping when out of quota.
- Assets are checked by SHA-256.

**Distribution and add-ons:**
- `storytold/craft-launcher` installs and updates all Craft apps.
- Plug-ins: `craft-extensions` is provisional; PhotoCraft has a sandboxed wasmi plug-in host.

**Model downloads** (`crates/fetch`): ordered mirrors, resumable `.part` files, size cap, pinned SHA-256, stall timeouts, cancellation, and only on the user's request.

**Logs and privacy:**
- `<settings>/logs/lightcraft.log`, 16 MiB × 2 rotated, with escaped panics written to the log.
- A GPU-crash marker.
- **No telemetry.**

### LightCraft: engineering

**Layers.** `xtask/src/layers.rs` keeps a table of every crate's layer and checks it against `cargo metadata`. Nothing below L5 may depend on egui, eframe, winit or rfd.

**Crate roots.** `xtask/src/roots.rs` requires `#![forbid(unsafe_code)]` and `#![deny(clippy::unwrap_used, expect_used, panic, unimplemented, todo, unreachable)]` in every production crate, and fails on crate-level `allow`s of those lints. `unsafe` is allowed only in `sysmem` and `wincolor`.

**Workspace lints:** `cognitive_complexity`, `too_many_arguments` and `wildcard_imports` are deny; `clippy.toml` allows unwrap in tests and bans `egui::ComboBox` via `disallowed-types`.

**Errors:** thiserror per crate, **no anyhow**.

**Tests:**
- One integration binary per crate (`tests/it/main.rs`).
- proptest in 12 crates (22 blocks).
- **Hostile-input sweeps**: a crash fix adds its input to the sweep.
- Relation-style assertions, as their testing standard asks.
- `testkit::skip!(Gpu, "why")` logs skips that `xtask ci` reports.
- `target/ci/report.json` with the machine probe.
- **No cargo-fuzz in LightCraft**; PhotoCraft and craft-libs have fuzz targets.

**Corpus:** `cargo xtask corpus --download` fetches pinned URL plus SHA-256 entries; CC0 raw.pixls.us files are listed in `docs/*.sha256`.

**CI:**
- Linux gate (~40 min).
- Windows leg only for Windows code.
- **No macOS test leg and no GPU tests in CI** (gap #9).
- Reusable workflows from craft-common-actions, pinned to `@main`.

**Policy:** **No `deny.toml`**; policy is a written licence allowlist (`craft-contrib/standards/licences.md`).

**Clean room** (`craft-contrib/standards/clean-room.md`):
- They never read GPL, LGPL or AGPL source.
- An observer only writes behaviour specs of proprietary apps.
- No Adobe assets.

### siftshot today

**Engineering:**
- `cargo xtask check` runs fmt, clippy `-D warnings`, svelte-check and tests.
- CI matrix on Windows, macOS and Ubuntu, plus cargo-deny and the notices check.
- Real-input e2e on 3 OSes.
- No workspace `[lints]`, no crate-root deny attributes, ~809 `.unwrap()`s in `src/` (many in tests).
- anyhow everywhere.
- Fuzzing: none; proptest: none.

**Platform:**
- Velopack updates from GitHub Releases, checked by SHA-256.
- Components downloaded with published digests (ADR 0003).
- Log file on macOS.

| Rank | Recommendation | Verdict | Why |
|---|---|---|---|
| 1 | **Hostile-input sweep plus fuzz targets** for siftshot's parsers of untrusted bytes: `xmp::doc` (sidecars from anywhere), `preview.rs` / `media::open_tiff` (cards), `dng.rs` / `ljpeg.rs`, the MP4 `mvhd` reader, Sony XML, and the sync protocol. Add each crash input to a `tests/fixtures/hostile/` sweep. | **Adopt** | Cards and sidecars are untrusted input, and sync is a network surface. siftshot has `sanitize()` for edits but no systematic parser hardening. |
| 2 | **Crate-root lint gate** for the library: `#![forbid(unsafe_code)]` except in named modules (`apple/`, `tether::usb`, `faces::vision`), plus `deny(clippy::unwrap_used, expect_used, panic)` outside tests, with `clippy.toml` `allow-unwrap-in-tests`. Check it with an xtask `roots` step. | **Adopt** (gradually) | Most of the ~809 unwraps are in tests; the rest are latent panics in a desktop app. LightCraft's `roots.rs` is ~100 lines to copy (MIT/Apache). |
| 3 | **proptest** for the geometry and XMP maths: `clamp_crop`, `fill_scale`, `lr_crop` / `lr_white_balance` round trips, `merge` idempotence (merge twice gives the same bytes), `Edit::sanitize` totality. | Adopt | Relation properties ("inside the frame", "idempotent") catch exactly the bugs an XMP or crop mapping produces. |
| 4 | **`skip!` with a reason, reported by `xtask check`** for tests that need models, Vision, a GPU or a camera (e.g. `tests/text_parity.rs`). | Adopt | Skipped work becomes visible instead of silently green. |
| 5 | **Corpus manifest**: a pinned URL plus SHA-256 list of CC0 sample raws (raw.pixls.us, per body siftshot claims: Sony ARW variants, DNG 1.7/JXL), downloaded by `cargo xtask corpus` into a gitignored folder. | Adopt | siftshot's previews, DNG and lens code are verified mostly on the owner's own files (`CLAUDE.local.md`). A public corpus makes CI and contributors able to check them. |
| 6 | **Signed update catalog (Ed25519)** on top of Velopack's SHA-256 feed. | Adapt, later | Velopack plus OS code signing already covers it once notarised (ADR 0013). A signed feed protects against a compromised GitHub account; worth it before going public. |
| 7 | **Panic hook into the log file**, a rotated log on Windows too (not only macOS), and a GPU/WebGL crash marker. | Adopt | Cheap diagnostics, and keeps the no-telemetry stance. |
| 8 | **Layer table check.** | Skip | siftshot is one library crate plus app, CLI and xtask; a layer table would be overhead. Revisit if `src/` is split into crates. |
| 9 | **thiserror instead of anyhow** in the library. | Skip (partial) | Only worth it at the Tauri boundary (see §7 #5, typed error kinds). anyhow is fine inside. |

---

## 11. Licence: what siftshot may reuse

| Repo or part | Licence | siftshot (MIT OR Apache-2.0) may… |
|---|---|---|
| lightcraft (workspace, most crates) | **MIT OR Apache-2.0** (`LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`; Copyright 2026 ArtCraft Team and the LightCraft contributors) | Copy or depend on it. Keep the copyright notice (MIT) or the NOTICE text plus "changed files" marks (Apache), and list it in `THIRD_PARTY_NOTICES.md` (`cargo xtask notices` won't see copied code, so add it by hand). |
| `lightcraft/crates/segment` | **Apache-2.0 only** (a port of HF Transformers SAM 3) | Usable only under Apache terms. siftshot's combined licence stays fine, because Apache-2.0 is one of its two options, but that file can't be offered under MIT. |
| `lightcraft/crates/fetch`, `craft-libs/crates/http-url` | **Apache-2.0 only** (reason not documented) | As above. |
| photocraft | MIT OR Apache-2.0 | Same as lightcraft. Bundled fonts and icons keep their own licences (OFL, ISC). |
| craft-libs (≈250 crates, incl. `craft-raw`, `craft-metadata`, `craft-crs`, `craft-xml`, `craft-cms`, `craft-develop`, `craft-update`, `craft-atomic`) | MIT OR Apache-2.0 (a few "Apache-2.0 OR MIT", same thing) | Same. Note: `vendor/` holds MIT/Apache forks of hayro, krilla and vello; `craft-dwg` uses MPL-2.0 `acadrust` unmodified (irrelevant to siftshot); `craft-text`'s optional `slovak-gpl` feature ships GPL data (don't enable it). |
| `crates/raw/src/spectral_table.rs` | MIT OR Apache-2.0, derived from rawtoaces-data (Apache-2.0) and CIE CMFs (CC-BY-4.0) | Reusable with that attribution. |
| ArtCraft name, logos (`docs/brand/`) | Trademarks, `LICENSE-brand.txt`, **not open source** | Never. |
| Model weights: SAM 3 (Meta SAM Licence, non-OSI), RawNIND (GPL-3.0), AuraFace/SFace | Not part of the repos | Same position as siftshot's ADR 0017: opt-in, user downloads from the publisher, never bundled. |
| lensfun DB (CC BY-SA 3.0), GeoNames (CC-BY-4.0) | Downloaded at runtime, never bundled | siftshot already does the same for lensfun. |
| craft-wiki | No licence file found | Treat as all rights reserved: read it for ideas, don't copy text. |

**Practical caveats:**
- **Git-only.** None of the craft crates are on crates.io. The crates.io `craft-cms` is an *unrelated* crate from `aphrody-labs`, so don't confuse them. Depending on them means a pinned `git = …, rev = …` and the churn of an alpha project that changes daily.
- **Their clean-room rule.** Storytold contributors must not read GPL source; siftshot has no such rule. If siftshot ever *contributes back* upstream, code derived from GPL sources (e.g. ideas taken from darktable, which siftshot's research notes cite) can't go in.
- **Provenance flags.** LightCraft withdrew its compressed-ORF decoder "pending provenance review" (#3775). Check a file's history before copying decoder code.

**Recommended reuse mode:**
1. **Copy small, self-contained pieces** with attribution in a header comment plus a `THIRD_PARTY_NOTICES.md` entry. Candidates:
   - the `crs:` field map (as a spec);
   - `xtask/src/roots.rs`;
   - the ranged-preview read plan idea;
   - `controls!` macro shape.
2. **Depend via git** only for something big and stable enough. The one serious candidate is `craft-raw`, and only later.
3. **Take the rest as inspiration.**

---

## 12. Ranked action list for siftshot

| # | Action | Area | Verdict | Effort |
|---|---|---|---|---|
| 1 | `Edit.process` + frozen maths per process in `develop.rs` and `gldevelop.ts` | Edits | Adopt | S |
| 2 | Use `records::write_atomic` (fsync) in `develop::save_edit`, `library.rs` per-photo map writer and `hashes.tsv` | Edits | Adopt | XS |
| 3 | Read Lightroom `crs:` (basic tone, WB, crop) into `Edit` when siftshot has none, badge "from Lightroom" | Interop | Adapt (`craft-crs` map) | M |
| 4 | Control-spec table in Rust → specta → sliders, `sanitize`, XMP map | Develop | Adopt | S |
| 5 | Compare / Survey views + before/after | UI | Adopt | M |
| 6 | Slider pattern (armed wheel, reset tooltip, type/scrub, one undo per drag) + histogram | UI | Adopt | S |
| 7 | Parser hardening: fuzz targets + hostile-input sweep for xmp/doc, TIFF/ARW/DNG, MP4, sync | Eng | Adopt | M |
| 8 | Generate `gldevelop.ts` tables from Rust; numeric GPU↔CPU parity with LSB bounds | Develop/perf | Adopt | M |
| 9 | Ranged preview reads + "skipped bytes don't matter" test | Perf | Adopt | S |
| 10 | Derived never-persisted indexes behind collections/filters | Library | Adopt | S |
| 11 | Rust command registry → keys, menus, palette, then `siftshot mcp` with read/write roots | UI/automation | Adapt | M–L |
| 12 | Crate-root lint gate + `allow-unwrap-in-tests` + xtask `roots` | Eng | Adopt (gradual) | M |
| 13 | Activity stack + typed error kinds across Tauri | UI | Adapt | M |
| 14 | Copy/paste/sync settings across a selection | Develop | Adopt | S |
| 15 | proptest for crop/WB/merge idempotence; `skip!` reporting; CC0 corpus manifest | Eng | Adopt | S–M |
| 16 | Bench history + regression gate; RAM-derived memory budget | Perf | Adopt/Adapt | S |
| 17 | Rename templates for export (and import) | Library | Adapt | S |
| 18 | Display-P3 WebGL output on wide-gamut Macs | Colour | Adapt | S |
| 19 | Panic hook → rotated log on all OSes; WebGL crash marker | Platform | Adopt | XS |
| 20 | `craft-raw` true raw develop for 100%/export of edited photos | RAW | Adapt, later | L |

**Skip:**
- masks, curves, HSL and grading beyond one parametric curve;
- virtual copies;
- the journal catalog (for now);
- docking, print, book and slideshow;
- the layer table;
- `.lrcat` page reader (rusqlite is fine);
- preset import.

## 13. Where LightCraft is thin (so it isn't oversold)

**Product:**
- **Stage:** alpha by its own measure (`docs/target-app-parity.md`). "Presence is not parity": ✅ rows aren't checked against Lightroom systematically.
- **Lightroom write-back:** none. No `crs:` and no `xmpDM:pick` are written, and the `.lrcat` migration is one-way and approximate. Stacks, history and Process Version are not imported.
- **Colour:** camera colour for non-DNG raws is estimated (JPEG fit or spectral); only one camera is chart-calibrated.
- **AI masks:** heuristics without SAM 3, whose download has no mirror. AI denoise ships no weights.
- **Missing modules:** no Map, Book or Slideshow module, no publish services, no tethering, no video. Print is PDF only.

**Engineering:**
- **CI:** no macOS test leg, GPU equivalence untested in CI, the Windows leg is partial, and there's no fuzzing in LightCraft itself.
- **Identity:** path-based. Files moved outside the app need relink or sync. Import hashes whole files, which is slow over a NAS.
- **Accessibility:** the AccessKit audit exists but there are no live regions and no real screen-reader test.
- **i18n:** 10 of 16 languages partial, no RTL.
