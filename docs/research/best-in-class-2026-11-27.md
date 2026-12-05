# Best in class: benchmark, gaps, targets (2026-11-27)

The owner's goal is for Shotseer to be "best in class for UI, speed and memory and usage of hardware acceleration, niceties for library and auto
vision management, the works". This note covers three things:

1. What the leading tools do and the numbers they publish.
2. Where Shotseer's code stands today (read on `main` at f9e63eb; nothing was run).
3. Measurable targets, with a harness that checks them on the Mac (M3 Pro, 36 GB) and on the Windows PC.

Each gap names its owning stream from [the UI-fix plan](../plans/2026-11-ui-fixes.md). Three new streams are proposed at the end.

Source labels: **[V]** vendor claim, **[I]** independent review or measurement, **[C]** a competitor's test, **[U]** user report. Very little is
measured independently. No vendor publishes time to first thumbnail, ingest MB/s, loupe latency in ms, accessibility, or NPU use for culling AI. If
Shotseer publishes its own numbers, it leads on transparency by default.

## 1. Competitive benchmark

### UI

| Behaviour | Best in class | Notes / numbers |
|---|---|---|
| Time to first thumbnail after card insert | Photo Mechanic: the contact sheet appears "instantly" from embedded JPEGs [I][1] | darktable also shows the embedded JPEG first [V][27]. LrC's "Embedded & Sidecar" import skips rendering [V][7]. No ms figure is published anywhere. |
| Next/previous in the loupe | Narrative renders during ingest, so moving to the next image has no wait [I][14]. Photo Mechanic 6 is "2–3× faster than PM5" at viewing [V][2]. | Capture One's Cull view is reported as sluggish [U][11] |
| Culling flow | LrC: P/X/U, 0–5, Caps Lock auto-advance [U][9]. Capture One: Select Next When rated or tagged [V][11]. Aftershoot: G/X/S, A swaps with the duplicate [I][12]. | Shotseer follows LrC's keys (ADR 0011). Auto-advance is in stream E. |
| Compare / survey | Aftershoot's Survey shows up to 16 images [V][12]. Narrative has Scenes plus Close-ups (eye and expression ellipses, face-focus curve) [V][15]. LrC 15.4 has a Faces panel with per-face Eye Focus and Eyes Open [V][8]. Capture One 16.9 marks focus and eyes per face in the viewer [V][10]. | Face close-ups are now the norm in culling UIs |
| Keyboard-only use | Photo Mechanic has customisable keys [V][4]. LrC sets the de-facto map. | — |
| Accessibility | Not published for any of the tools | Being verifiably accessible (axe, WCAG 2.1.4 switch) would make Shotseer the only one |

### Speed

| Area | Best in class | Numbers |
|---|---|---|
| Ingest throughput | Photo Mechanic is limited by the disk ("disk read/write is the bottleneck") [V][3] | LrC: about 5 s per 250 photos without previews; import is not GPU-accelerated [I][6]. No vendor publishes MB/s. |
| Ingest verification | **Nobody documents checksum verification.** Photo Mechanic, LrC and Capture One offer only a second copy [V][5]. | Shotseer's BLAKE3 re-read is ahead here, provided it really re-reads the disk (see gap G7) |
| Embedded preview reuse | Photo Mechanic, darktable, LrC "Embedded & Sidecar" | Shotseer already does this (`preview::embedded`) |
| AI cull per 1,000 shots | FilterPixel 3–8 min (cloud; its own figures conflict) [V][17]. Aftershoot "under 4 min" [V][13], about 10 min on M3 [C][17], about 15 min [I][18]. Narrative about 18 min on M3 [C][17]. | Fstoppers: Aftershoot took 4.3 s per photo on old hardware [I][12]. LrC Assisted Culling reached 18.7 GB RAM after 170 photos [U][9]. |
| AI search indexing | Excire: about 22k raws per hour (about 6/s) on an M3 Pro [I][19]; 0.85/s in another test [I][20]; "several hours" for a 70k-photo catalog [I][21] | Apple Photos: scene analysis under 7–9.7 ms per photo on the Neural Engine [V][23][24]. Shotseer's SigLIP: 22.3/s MLX on M3 Pro, 227/s CUDA (ADR 0004, CLAUDE.md). |
| Face pipeline | digiKam 8.6: YuNet + SFace, 25–50% faster [V][25] | Shotseer already uses YuNet plus Face Mesh: about 20 ms per photo across all cores on a 285K (faces.md) |

### Memory

| Area | Best in class | Numbers |
|---|---|---|
| Published RAM needs | LrC, Aftershoot and Narrative: 8 GB minimum, LrC recommends 16 GB [V][6b][13b][16]. Excire: 16 GB, 32 GB for very large collections [V][22]. | Nobody publishes footprint at 3k, 10k or 50k shots |
| Thumbnail cache | darktable: in-memory cache of 512 MB or more (128 MB on "mini") plus a disk mipmap cache that is never pruned [V][26] | Photo Mechanic Plus bounds its catalog by proxy preview size [V][4b]. Capture One wants previews sized to the display [V][11b]. |
| Scale | Excire: 650k-image database stays fast [I][22b]; recommends up to 1 million per database [V][22] | Photo Mechanic Plus markets "a million photos" [V][4b]. Aftershoot and Excire cap culling projects at 10k [I][19]. |

### Hardware acceleration

| Area | Best in class | Notes |
|---|---|---|
| GPU develop | darktable OpenCL "often as much as 10× faster" [V][26]. Capture One uses OpenCL or Metal [V][11b]. LrC uses DX12 or Metal and recommends 8 GB VRAM or 16 GB unified memory [V][6b]. | LrC: Denoise takes about 10.4 s on an RTX 4070 SUPER [I][6c] |
| AI on NPU / ANE | Apple Photos (Neural Engine) [V][23] | Adobe turned off the ANE path for Denoise in 14.0 [U][6d]. No culling tool documents DirectML or NPU use. |
| Video decode | LrC and Adobe have hardware 4:2:2 HEVC on Apple silicon (mac-review [6]) | — |
| Local vs cloud | Aftershoot "100% offline" [V][12]. Narrative culls locally [V][15]. Excire is 100% local [V][22c]. FilterPixel is cloud, or contradicts itself [V][17]. | Shotseer is fully local, a selling point to keep |

### Library niceties

| Feature | Best in class |
|---|---|
| Duplicates | LrC 15.3/15.4 groups exact duplicates, including renamed files, into stacks [V][8]. Apple Photos finds near-duplicates [U][23b]. digiKam has fingerprint fuzzy search [V][25b]. |
| Smart collections | LrC Smart Collections; Capture One Smart Albums over its AI tags [V][10] |
| Keywords / people | LrC 15.4 syncs keywords everywhere [V][8]. Apple Photos clusters faces overnight [V][24b]. digiKam recognises with SFace [V][25]. Excire has face search [V][22c]. |
| Search | Apple Photos natural language ("Dad smiling") [V][24c]. Excire "Find by text prompt" [I][19]. |
| Ratings sync / XMP | Aftershoot writes XMP [V][12]. Excire reads XMP [I][19]. Shotseer writes byte-preserving XMP (ADR 0005). |
| Catalog-free / offline volumes | Photo Mechanic (folders) [I][1]. Excire culls with the source drive disconnected [I][19]. |
| Backups / travel | Photo Mechanic: second destination plus incremental ingest history [V][5] |

### Auto vision

| Feature | Best in class |
|---|---|
| Eyes closed / eye focus | LrC Assisted Culling (subject, eye sharpness, eyes open) with a Culling Info panel [V][7b]. Capture One Assisted Review, including while tethered [V][10]. |
| Best of burst / grouping | Narrative Scenes ranked by first-pass assessment [V][15]. Aftershoot duplicates with a 10/20/30% keep rate [I][12]. |
| Explanations | Narrative gives a reason for every flag, "a warning, not a verdict" [V][16]. FilterPixel shows why a photo was rejected [U][17b]. |
| Learns from you | Aftershoot "90%+ match after 3–4 shoots" [V][12]. Narrative's Personal AI needs 1,500 edited photos [V][16]. |
| Auto-tagging / aesthetics | Excire (aesthetic score for every photo) [I][19]. digiKam (auto-tags, Image Quality → pick label) [V][25]. |
| Auto-straighten | No tool publishes accuracy. Shotseer's own study (README: GeoCalib 0.99°, Hough 0.98°) shows the problem is a judgement call on people shots. |

## 2. Shotseer today vs best in class

What already matches or beats the best:
- Embedded-preview thumbnails (`preview::embedded`, DCT-scaled decode, SIMD resize, SIMD JPEG encode).
- BLAKE3-verified ingest with a hidden part file and rename.
- Read-ahead copying (`plan::execute`).
- Fully local AI: MLX at 22.3/s already beats Excire's measured 6/s.
- Faces on the same model family as digiKam 8.6.
- Cull results cached per file.
- Burst bests measured against the owner's own exports (45.5%).
- Lightroom XMP, catalog-free folders, signed travel sync.

### Gaps (by user impact; G# referenced in §4)

| # | Gap (in the code) | Where | Owner |
|---|---|---|---|
| G1 | **The import preview is all-or-nothing.** Every file's EXIF is read serially (`card::scan_with` → `Item::from_path`), then `plan::build_from_items` runs (it may hash duplicates), and only then does the first tile appear. On a 2,000-shot card the first thumbnail waits for the whole scan. Best in class shows the sheet "instantly". | `src/card.rs`, `app/src/import.rs` `preview_import` | **PIPE** (new); the B2 import view consumes the streamed preview |
| G2 | **The loupe goes through the grid's FIFO thumbnail pool and re-encodes.** Each frame is decode, resize to 2560, JPEG q82 encode, then decode again in the WebView. 100% zoom re-encodes at 8192. While a grid is filling, the loupe waits behind hundreds of 400 px jobs. | `app/src/thumbs.rs`, `Loupe.svelte` (`thumbUrl(…, 2560)`, `8192`) | **H** (priority, cancel); **PIPE** (serve the embedded JPEG bytes as they are when they fit, orientation via CSS; a decoded-image LRU) |
| G3 | **Loupe prefetch is ±1** with no in-memory cache. Holding → outruns it, and zoom isn't prefetched. | `Loupe.svelte` `$effect` | **E** (zoom persistence plus prefetch); **H** skips prefetch on key repeat |
| G4 | **No memory budget anywhere.** DayView mounts every tile, so Chromium/WebKit keep decoded 400 px bitmaps (~0.4 MB each, ~1.3 GB at 3k if retained). `app.dayCache` is an unbounded Map. The filmstrip renders every shot. The cull cache is one whole-library JSON (`cull-v4.json`, faces included) kept in RAM and rewritten on every day open. `search_tag` loads every vector (50k × 3 KB = 150 MB) per query. | `DayView.svelte`, `Grid.svelte`, `state.svelte.ts`, `src/cull.rs` `Cache`, `app/src/ai.rs` | **H2** (grid), **E** (filmstrip ±100), **A1** (dayCache LRU), **PIPE** (cull cache → SQLite next to the embeddings), **LIB** (search on an index) |
| G5 | **The disk thumbnail cache is unbounded.** The key is path + size + mtime + width, so every requested width (240/400/1280/2560/8192) is a separate file and a rename or segment move orphans them. 50k shots browsed in the loupe would use tens of GB. | `app/src/thumbs.rs` `cache_file` | **H** (cap + LRU eviction, size setting); **PIPE** (content-keyed, a fixed ladder of sizes) |
| G6 | **No measurements of the app itself.** Only `examples/bench.rs` (CPU hot paths, cached disk) exists: no time to first tile, loupe p95, RSS or import MB/s against the reader. | `examples/`, `e2e/`, `xtask` | **PERF** (new) |
| G7 | **Verification reads the page cache, not the media.** `write_verified` calls `sync_all` and then `hash_file(&tmp)` straight away, which is served from RAM. It proves what was written to the cache, not what is on the disk. | `src/plan.rs` `write_verified` | **B2** (read back with `F_NOCACHE` on macOS, `FILE_FLAG_NO_BUFFERING` on Windows; ADR) |
| G8 | **The backup copy is serial and re-reads the primary**, so a second destination roughly doubles import time. The bytes are already in memory (`Prefetched`). | `src/plan.rs` `backup_copy` | **B2** (write both destinations from the same buffer in parallel; verify each) |
| G9 | **No ingest-time analysis.** The bytes are in RAM during import, but thumbnails, cull signals and embeddings are all produced later by re-reading the library. Narrative's zero-wait loupe comes from rendering during ingest. Culling also runs only when a day is opened (not after import), and faces only after that. | `plan::execute`, `app/src/cull.rs`, `app/src/ai.rs` | **PIPE** (an observer hook in `execute` that fills the thumb ladder and cull signals; queue the day's faces and embeddings) |
| G10 | **No culling on the card before import.** Photo Mechanic, LrC Assisted Culling and Capture One all cull in the importer; Shotseer's import grid has only the include tick. | `ImportView.svelte`, `cull_day` (library only) | **E** + **B2** (later wave; signals can be cached by file stamp on the card) |
| G11 | **Faces run on the CPU only** (no EP in `faces/onnx.rs`); **none on the Mac** (M7). Best in class runs faces on the ANE (Apple) and GPU. | `src/faces/*`, `src/components.rs` | **V** (Apple Vision on the ANE; DirectML EP for YuNet/mesh on Windows) |
| G12 | **Only fixed-tag search.** No free-text phrase search (the text encoder is on the ROADMAP), no "more like this", no people. Apple Photos and Excire have prompt search. | `src/ml/tags.rs`, `app/src/ai.rs` | **LIB** (text encoder, similarity, query index); **V** (people clusters) |
| G13 | **No face close-up / Faces panel.** The data exists (`FaceSet`: boxes, eye closure, sharpness) but isn't shown. LrC 15.4, Narrative and Capture One 16.9 all show eyes per face. | `Loupe.svelte`, `Compare.svelte` (new) | **E** (UI), **V** (data API) |
| G14 | **Taste retrains only from the CLI**, and the pick share is a fixed 15%. Aftershoot learns from each shoot. | `app/src/cull.rs`, `src/ml/taste.rs` | **V** (already on its list) |
| G15 | **Library organisation is thin.** No smart collections (rating/flag/label/tag/camera/date/people queries), no keyword or IPTC editing, no near-duplicate finder across the library (BLAKE3 exact only, at import), no people, no GPS or map. XMP is CLI-only (M24 ⌘S is in G). | `src/library.rs`, `src/xmp`, views | **LIB** (new); G for ⌘S |
| G16 | **Video thumbnails decode in software** (`video::frame`, no `-hwaccel`). 4K 4:2:2 HEVC cards are slow. | `src/video.rs` | **MAC** (VideoToolbox, measured); **PIPE** for Windows `-hwaccel d3d11va` |
| G17 | **No HEIF/HIF** (blank tiles on both platforms). | `src/media.rs`, `src/preview.rs` | **MAC** (M6; WIC or degrade on Windows) |
| G18 | **JPEG decode is `jpeg_decoder`** (pure Rust, single-threaded per image). zune-jpeg, libjpeg-turbo and ImageIO/WIC are typically faster. The decode share is what limits thumbnails/s and MLX's 22/s. | `src/preview.rs` `decode_jpeg` | **PIPE** (measure with bench, switch behind an ADR); **MAC** (MLX decode overlap) |
| G19 | **The card watcher polls every 2 s** (Mac `getmntinfo`). That is up to 2 s added to "insert → card shown". | `app/src/platform/*` | **MAC** (DiskArbitration callback), **G** (Windows `WM_DEVICECHANGE`) |
| G20 | **Offline or sleeping drives show an empty library** (R16), and the library can't be browsed while its drive is offline. Excire culls with the drive disconnected. | `state.svelte.ts` | **A1** (R16); **LIB** (offline browse from the cached thumb ladder) |
| G21 | **No Mac UI or perf automation** (M26: no WebDriver for WKWebView) | `e2e/` | **PERF** (self-driving scenarios, below) + **MAC** |
| G22 | **Accessibility is unverified** (nested controls, live regions, contrast) | components | **F** |
| G23 | **Exports develop on the CPU** (`develop.rs`); only the preview is WebGL. ARW edits use the embedded JPEG. | `src/develop.rs` | Deferred (ROADMAP raw develop); revisit with a GPU export ADR |
| G24 | **Auto-advance, progress line, Day done** | DayView / Loupe | **E** (planned) |

## 3. Measurable targets

| # | Metric | Scenario | Target | Today | Method (automatable) |
|---|---|---|---|---|---|
| T1 | Card insert → card listed | any card | < 500 ms | ≤ 2 s poll + scan | `perf` trace: OS mount event time (DiskArbitration / `WM_DEVICECHANGE` timestamp) → `CardsChanged` emitted |
| T2 | **First thumbnail** | synthetic card, 2,000 ARW+JPG, cold cache | **< 300 ms** after the card is listed | whole scan + plan first (G1) | Frontend `performance.mark` on the first tile `onload` → trace file |
| T3 | Visible viewport filled | same | < 1 s | — | Mark when every tile in the viewport has loaded |
| T4 | **Grid fully thumbnailed** | same | **< 10 s** (UHS-II reader); ≥ 200 thumbs/s from SSD | — | Count `thumb://` 200s in `app/src/perf.rs`; first-to-last time |
| T5 | **Import throughput** | 20 GB synthetic card on a disk image / real card | **≥ 90% of raw reader MB/s** verify off; ≥ 85% verify on (true re-read); a second destination costs ≤ 10% | serial backup, cache verify | `examples/ingest.rs`: raw sequential read with no cache (`F_NOCACHE` / `NO_BUFFERING`) = baseline, then `plan::execute`; ratio |
| T6 | **Loupe next/prev** | 3,000-shot day, held → at 10/s | **p95 < 50 ms** (prefetched); cold first open < 150 ms | ±1 prefetch, re-encode | Mark from the keydown to the `img.decode()` of the new frame resolving; p50/p95 over 200 steps |
| T7 | Zoom to 100% | ARW 7008 px | p95 < 250 ms | 8192 re-encode | Same, on `Z` |
| T8 | Day interactive / mark cost | 3,000-shot day | < 1 s; < 16 ms per mark (H2) | not measured | H2's `performance.now()` scenario, via the perf script |
| T9 | Scroll smoothness | 3,000-shot day, 20 s auto-scroll | < 5% frames over 16.7 ms | — | `requestAnimationFrame` deltas in the perf script |
| T10 | **Classical cull** | per shot, all cores | < 10 ms/shot (285K and M3 Pro) | 6–10 ms (285K) | `bench.rs` "cull measure" (add p95) |
| T11 | **Full cull per 1,000 shots** (classical + faces, cold) | real day | **< 30 s** on M3 Pro and 285K (about 10–30× faster than published AI cullers' 4–18 min) | ~20 ms/shot faces on CPU, Windows only | `examples/cullbench.rs` (new): `measure_all_with` timing on a folder |
| T12 | Faces per shot | all cores | < 15 ms Windows (DirectML), < 10 ms Mac (Vision/ANE) | 19–21 ms Win CPU; none on Mac | `examples/faces.rs` + timing |
| T13 | **AI index** | images/s | ≥ 40/s M3 Pro (decode overlapped), ≥ 200/s CUDA, ≥ 80/s DirectML; 10k library < 5 min on Mac | 22.3 / 227 / ~100 | `bench.rs` "AI embed (pipelined)" |
| T14 | Search latency | 50k-photo library | < 200 ms, no 150 MB spike | loads every vector | `examples/searchbench.rs` on a synthetic store |
| T15 | **Memory (app + WebView processes, total)** | idle, library open | < 250 MB | unknown | Mac: `footprint` summed over the app pid and its `com.apple.WebKit.*` children. Windows: `Get-CimInstance Win32_Process` children of Shotseer.exe, `PrivateMemorySize64` summed. Sampled by `xtask perf` every 250 ms; peak and steady state. |
| T16 | Memory | 3k-shot day + loupe through 500 frames | < 500 MB peak | — | same |
| T17 | **Memory** | 10k shots (month/search views + 3 days) | **< 600 MB** | — | same |
| T18 | Memory | 50k library browse + search | < 800 MB; AI model released 60 s after indexing ends | — | same |
| T19 | Disk caches | 50k library | Thumbs ≤ user cap (default 2 GB, LRU); cull DB < 100 MB | unbounded | `du` of the cache dirs after the 50k scenario |
| T20 | Video thumbnail | Sony A7 V 4K 4:2:2 HEVC clip | < 150 ms first frame (hardware decode) | ffmpeg software | `examples/vframe.rs` with and without `-hwaccel` |
| T21 | App start → window interactive | warm | < 1 s | — | Process start to the first `perf` mark from `App.svelte` `onMount` |
| T22 | Accessibility | main views | 0 axe violations (serious or critical); token contrast ≥ 4.5:1 for text, ≥ 3:1 for UI | — | F's axe and contrast checks |

### Harness (stream PERF)

- **Synthetic data.** `examples/perfcard.rs <dir> --shots N --raw-mb M [--bursts] [--library]` scales `testkit::Card` up. It:
  - writes unique content per file (seed bytes), so BLAKE3 dedupe doesn't collapse them;
  - creates bursts of 2–6 frames with sharpness variation, so culling has work;
  - with `--library`, lays out day folders (10k and 50k).

  On the Mac, files are APFS clones of one template, patched in their seed block (`clonefile` + a 4 KB write), so 50k shots cost little disk. On Windows, a Dev Drive (ReFS block cloning) does the same, or plain small files with `--raw-mb 1`. For the "real card" figures, put the card on a disk image: `hdiutil create -fs ExFAT` and attach, or a VHDX on Windows. Detach and reattach between runs to clear the cache; use the owner's real card or a USB SD reader for the reader numbers.
- **Library-level benches.**
  - Extend `examples/bench.rs`: p50/p95 per item instead of a mean, peak RSS (`getrusage` / `GetProcessMemoryInfo`), and a `--json` output.
  - Add `examples/ingest.rs` (T5), `examples/cullbench.rs` (T10–T12) and `examples/searchbench.rs` (T14).
- **App-level timing that works on both OSes without WebDriver.**
  - `SHOTSEER_PERF=<file.jsonl>` makes the app append trace marks: Rust events (card listed, `thumb://` served with queue wait and decode ms, cull and index progress) from a new `app/src/perf.rs`, and frontend marks through a `perf_mark` command from `lib/perf.ts`.
  - `SHOTSEER_PERF_SCRIPT=<scenario>` makes the frontend drive itself (open the import, open a day, step the loupe 200×, zoom, scroll, mark 50 frames) through the same handlers the keys call. That runs identically under WebView2 and WKWebView.
  - On Windows, `e2e/tests/perf.rs` repeats the latency scenarios with real WebDriver input, as a cross-check that the self-driven numbers aren't optimistic.
- **Driver.** `cargo xtask perf [scenario…] [--card <dir>]`:
  1. builds the fixtures in a scratch folder (`SHOTSEER_CONFIG` test settings; never real media);
  2. launches the release app with the env vars;
  3. samples process-tree memory;
  4. parses the trace;
  5. compares the results with `docs/research/perf/budgets.toml`.

  It takes the e2e lock.
- **Where results go.**
  - `docs/research/perf/results/<yyyy-mm-dd>-<host>.json`: the raw run (git SHA, machine, OS, card or reader).
  - `docs/research/perf/README.md`: one summary row per run, with T1–T22 against their budgets.
  - `cargo xtask perf --check` fails when a budget is exceeded by more than 15% (not in CI at first: CI runners are noisy; run it before each release on both machines).

## 4. Proposed new streams

| Stream | Scope | Owns | Wave |
|---|---|---|---|
| **PERF**: performance harness and budgets | T1–T22 measurement (§3). Baseline numbers on the Mac and Windows *before* H, H2 and PIPE land, so their wins are proven. | new `examples/perfcard.rs`, `examples/ingest.rs`, `examples/cullbench.rs`, `examples/searchbench.rs`; `examples/bench.rs`; new `app/src/perf.rs` (+ its `perf_mark` command in `main.rs` `collect_commands!`: named hunk); new `app/frontend/src/lib/perf.ts` (+ one mark call per view: named hunks); `xtask/src/main.rs` `perf` task (named hunk); new `e2e/tests/perf.rs`; `docs/research/perf/` | Start now, alongside Wave 0 (read-only on product code) |
| **PIPE**: decode and cache pipeline | G1 streamed card scan (parallel EXIF, tiles before the plan); G2/G5 thumbnail ladder (160/400/1280/2560 + passthrough of embedded JPEG bytes for the loupe), content-keyed, LRU with a size cap and an in-memory decoded LRU; G9 ingest-time thumbs and cull signals from `Prefetched` bytes; G4 cull cache → SQLite; G18 JPEG decoder bake-off (zune-jpeg / turbo / ImageIO / WIC); G16 Windows hwaccel frames. Each change is backed by a PERF number and an ADR where it replaces a route. | `src/preview.rs`, `src/card.rs` (scan), `src/cull.rs` `Cache` only (after A1's lookup/measure split), `src/video.rs` (`frame` args), `app/src/thumbs.rs` (**after H merges**; H keeps queue priority and cancel), a new observer hook in `src/plan.rs` `execute` (named hunk; B2 owns the file) | Wave 3, after H and B2 |
| **LIB**: library organisation and search | G12 free-text search (SigLIP 2 text encoder: ONNX and MLX), "find similar", a vector index (in memory, f16, lazy); G15 smart collections (saved queries over flag/rating/label/tag/camera/lens/date/segment), keyword and IPTC editing written to XMP, a library-wide near-duplicate finder (dHash + embedding), offline browsing of an unplugged drive from cached thumbs (G20), people browser once V provides clusters | new `src/collections.rs`, `src/ml/text.rs`, `src/ml/store.rs` (search index), `app/src/ai.rs` search, new `views/CollectionsView.svelte`, `SearchView.svelte` (after A1), Sidebar entries (named hunk in G's file), `src/xmp` keywords (named hunk) | Wave 4 (after G and A1) |

Changes to existing streams (named in the gaps above):
- **B2** adds G7 (true re-read verify) and G8 (parallel dual destination).
- **E** adds G13 (face close-ups) and G10 (card culling) as later items.
- **V** adds a DirectML EP for faces and exposes per-face data for E.
- **MAC** adds the G19 DiskArbitration watcher.
- **H** adds the G5 size cap if PIPE is not approved.

## Sources

[1] Fstoppers, Photo Mechanic Plus review part 1 (importing): https://fstoppers.com/originals/photo-mechanic-plus-lightroom-killer-depth-fstoppers-review-part-1-importing-525089
[2] PetaPixel, Photo Mechanic 6 up to 300% faster: https://petapixel.com/2019/04/02/photo-mechanic-6-up-to-300-faster-brings-new-ui-and-features
[3] Fstoppers, Photo Mechanic 6 news: https://fstoppers.com/news/photo-mechanic-6-faster-improved-ui-more-compatible-346797
[4] Camera Bits, what's new: https://home.camerabits.com/whats-new-in-photo-mechanic/ · [4b] PM Plus catalog: https://docs.camerabits.com/en/support/solutions/articles/48001179060
[5] Camera Bits, ingest docs: https://docs.camerabits.com/en/support/solutions/articles/48000207409
[6] Puget Systems, LrC 15.2 performance: https://www.pugetsystems.com/labs/articles/lightroom-classic-15-2-performance-analysis/ · [6b] Adobe LrC system requirements: https://helpx.adobe.com/lightroom-classic/desktop/system-requirements/2025.html · [6c] PugetBench LrC GPU compare: https://www.pugetsystems.com/pugetbench/results/compare/Puget%20Bench%20for%20Lightroom%20Classic/29/GPU/NVIDIA%20GeForce%20RTX%204070%20SUPER/Intel%20Arc%20B580%20Graphics/ · [6d] Adobe community, Neural Engine status: https://community.adobe.com/t5/lightroom-classic-discussions/p-status-of-apple-neural-engine-use/m-p/15222899
[7] Embedded & Sidecar previews: https://havecamerawilltravel.com/lightroom/lightroom-classic-new-embedded-previews/ · [7b] Adobe, Assisted Culling: https://helpx.adobe.com/au/lightroom-classic/desktop/organize-photos-in-lightroom-classic/assisted-culling.html
[8] Adobe, LrC 15.4 announcement: https://community.adobe.com/announcements-673/lightroom-classic-v15-4-is-live-cull-people-shots-faster-auto-detect-duplicates-sync-keywords-everywhere-1627070
[9] Adobe community, Assisted Culling feedback: https://community.adobe.com/questions-675/p-assisted-culling-feedback-thread-lrc-1627467/index5.html · auto-advance thread: https://community.adobe.com/questions-675/holding-z-or-x-with-caps-lock-causes-stuttering-during-rapid-culling-1637633
[10] Capture One 16.8: https://www.captureone.com/explore-features/whats-new/16-8 · 16.8.6 / 16.9: https://camerajabber.com/photography-news/capture-one-16-8-6-adds-assisted-review-while-tethering-and-wireless-tethering-for-canon-eos-r3-and-r6-iii/
[11] Capture One Cull view: https://support.captureone.com/hc/en-us/articles/7185822431645 · [11b] hardware acceleration: https://support.captureone.com/hc/en-us/articles/360002412798 · user thread: https://support.captureone.com/hc/fr/community/posts/16661419811101-Cull-Mode-feature-request
[12] Aftershoot culling: https://aftershoot.com/culling/ · Fstoppers review: https://fstoppers.com/reviews/speed-your-culling-and-editing-aftershoot-pro-and-edits-629141
[13] Aftershoot comparison: https://aftershoot.com/?p=92900 · [13b] requirements: https://support.aftershoot.com/en/articles/5353902-what-s-the-suggested-system-requirements-for-running-aftershoot
[14] Fstoppers, Narrative Select review: https://fstoppers.com/reviews/fastest-way-cull-your-photos-reviews-narrative-select-558836
[15] Narrative Scenes: https://help.narrative.so/en/articles/8119179-using-scenes-in-narrative · Narrative vs Photo Mechanic: https://narrative.so/select-vs-photo-mechanic
[16] Narrative vs Aftershoot: https://narrative.so/compare/aftershoot-vs-narrative · requirements: https://help.narrative.so/en/articles/7337411-what-are-the-minimum-system-requirements-for-select
[17] FilterPixel comparison (competitor-run): https://filterpixel.com/best-photo-culling-software · https://app.filterpixel.com/best-photo-culling-software · [17b] smart panel: https://filterpixel.com/blog/posts/filterpixel-grand-tour-how-to-get-rid-of-your-bad-shots-automatically-using-smart-panel/
[18] Unite.ai Aftershoot review: https://www.unite.ai/?p=254415
[19] Digital Camera World, Excire Foto 2025: https://www.digitalcameraworld.com/tech/software/excire-foto-2025-review
[20] ExpertPhotography, Excire Foto: https://expertphotography.com/excire-foto-review
[21] Digital Camera World, Excire Search 2026: https://digitalcameraworld.com/photography/photo-editing/excire-search-2026-review-ai-powered-image-searching-in-lightroom-classic
[22] Excire, how many photos: https://support.excire.com/portal/en/kb/articles/how-many-photos-can-excire-foto-manage · [22b] Amateur Photographer: https://amateurphotographer.com/review/excire-photo-2025-excire-search-2026-review-organising-photos-has-never-been-easier/ · [22c] Photofocus: https://photofocus.com/news/excire-search-2026-brings-ai-culling-search-panel-and-focus-detection-to-lightroom-classic/
[23] Apple Photos tech brief 2019: https://apple.com/ph/ios/photos/pdf/Photos_Tech_Brief_Sept_2019.pdf · [23b] Duplicates album thread: https://discussions.apple.com/thread/256109570
[24] Apple ML, on-device scene analysis: https://machinelearning.apple.com/research/on-device-scene-analysis · [24b] recognizing people: https://machinelearning.apple.com/research/recognizing-people-photos · [24c] MacRumors natural-language search: https://www.macrumors.com/how-to/ios-use-natural-language-search-photos/
[25] digiKam 8.6.0: https://digikam.org/news/2025-03-15-8.6.0_release_announcement · [25b] 8.8.0: https://www.digikam.org/news/2025-10-19-8.8.0_release_announcement/ · KDE bug 498024: https://bugs.kde.org/show_bug.cgi?id=498024
[26] darktable memory and performance: https://docs.darktable.org/usermanual/development/en/special-topics/mem-performance/
[27] darktable thumbnails: https://docs.darktable.org/usermanual/4.0/en/lighttable/digital-asset-management/thumbnails/

Internal: [ADR 0004](../adr/0004-mlx-for-ai-on-apple-silicon.md) (MLX 22.3/s), [ADR 0006](../adr/0006-face-checks-in-culling.md) and
[faces.md](faces.md) (face timings), [README](README.md) (burst and horizon studies), [mac-review](mac-review-2026-11-27.md) §3.
