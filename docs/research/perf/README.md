# Performance harness and results

Measures the targets T1–T22 of the [best-in-class study](../best-in-class-2026-11-27.md) (§3) the same way on the Mac
and on Windows. Budgets: [budgets.toml](budgets.toml). Raw runs: [results/](results/). Every speed or memory change
(streams H, H2, PIPE, MAC, DUST, V…) reports a before/after from here.

## Running it

```sh
cargo xtask perf                      # 2k fixture: benches + the app, 3 runs per app scenario
cargo xtask perf --size 10k           # 10k card and library (adds browsing 3 more days: T17)
cargo xtask perf --check              # also fail if a budget is missed by more than 15%
cargo xtask perf --only bench,cull    # parts: bench, cull, search, ingest, video, app
cargo xtask perf --runs 5 --ai        # more runs; --ai links the installed AI model in (indexing runs during the app runs)
cargo xtask perf --reuse              # keep the benches' last results (target: the app part again)
cargo xtask perf --clean              # detach and delete the disk image and scratch ($SHOTSEER_PERF_DIR, default <temp>/shotseer-perf)
```

Not part of `cargo xtask check` or CI (minutes long; shared runners are noisy). Run it before a release on both
machines, and before/after any change that claims a speed or memory win. It waits for `rustc` to go quiet before each
measurement (other worktrees share the machine), but anything else busy on the machine still shows up as spread.

## What it does

1. **Fixture** (`examples/perfcard.rs`): a Sony-style card of N RAW+JPEG shots (7008×4672 full-size embedded JPEG,
   24 MB of sensor-like data, about 35 MB per ARW) and a library with a 3,000-shot day plus ~400-shot days. Pictures
   come from 24 scenes × 3 sharpness variants; bursts of 2–6 frames with mixed sharpness; every file patched in its
   first 4 KB with its shot time and a seed, so its BLAKE3 is unique, and lengthened by up to 4 MB (a hole) so sizes
   differ like real files' (the import's duplicate check compares sizes first). On the Mac the files are APFS clones on
   sparse disk images in the scratch folder (`$SHOTSEER_PERF_DIR`, default `<temp>/shotseer-perf`): the library's at
   `mnt`, the card's at `mnt-card`, so 2 × 50k shots cost a few GB.
   Windows: a Dev Drive (ReFS block cloning) folder, or `--raw-mb 1`.
2. **Library benches** (`examples/*.rs`, `--json` output; shared helpers in `examples/perfkit/`):
   - `bench`: per-item p50/p95 (one thread) and throughput on all cores, peak RSS; AI embedding when installed (T13).
   - `cullbench`: classical cull per shot and per 1,000, `analyse`, faces where installed (T10–T12).
   - `searchbench`: tag search over 50k synthetic vectors as `search_tag` does it, p50/p95 and the memory it adds (T14);
     phrase search and find-similar on the same index; `--old` measures the route before stream LIB.
   - `ingest`: uncached raw read of 8 GB of the card (`F_NOCACHE` / `FILE_FLAG_NO_BUFFERING`), then `plan::execute`
     with verify off, on, and with a second destination (T5). Destination on the host disk.
   - `vframe` on a 4K 10-bit 4:2:2 HEVC clip made with ffmpeg (T20).
3. **The app drives itself** (no WebDriver, so WKWebView and WebView2 run the same scenario):
   - `SHOTSEER_PERF=<trace.jsonl>`: Rust (`app/src/perf.rs`) and the frontend (`lib/perf.ts`, `performance.now()` on
     the epoch clock) append named marks. Each view marks when it has rendered (`view:import`, `view:day`, …); every
     thumbnail load is marked by a captured `load` listener. Unset, nothing runs: no plugin, no IPC, no listener, the
     scenario code (`lib/perfscript.ts`) is never loaded.
   - `SHOTSEER_PERF_SCRIPT=card`: boot, 10 s idle with the library open (T15, T21), then the driver attaches the card's
     disk image (a real mount, which DiskArbitration reports; T1 runs from the moment the mount point changes volume) where
     `SHOTSEER_CARD_ROOTS` points (elsewhere: renames a folder into place), import preview, first thumbnail (T2), viewport (T3), then pages
     through the grid as fast as thumbnails arrive (T4).
   - `SHOTSEER_PERF_SCRIPT=day`: open the 3,000-shot day (T8), wait for its cull, loupe cold open, next ×100 and prev ×100
     at up to 10/s, each step timed to the 2560 px frame decoded (T6), zoom to 100% ×5 (T7), held Shift+P across 50
     frames (main-thread cost per mark, T8), 10 s auto-scroll from `requestAnimationFrame` gaps (T9), then (10k, 50k)
     three more days and the library home (T17/T18). Memory peak over the day and loupe part is T16.
   - Each run gets a fresh home folder (empty thumbnail and cull caches, its own WebKit data; ffmpeg linked in) and a
     freshly re-attached disk image. Under `SHOTSEER_PERF` only, the window is kept on top, WebKit's background
     throttling is off (`backgroundThrottling: disabled`: a hidden page or a locked screen would otherwise suspend its
     timers) and the display kept awake (`caffeinate`). A locked screen draws no frames and WebKit holds back its image
     loads, so the app scenarios wait for the screen to be unlocked (up to 15 minutes) and are otherwise left out
     (`app_skipped` in the results); a frame wait that times out (250 ms) counts as a `stall`, and T9 needs none. Each run records whether the screen was
     locked and the load average.
   - The app is launched with `SHOTSEER_TEST_INSTANCE=1` and scratch settings (standalone: no sync, Bonjour or tether,
     so no Local Network prompt), and the exact process is quit however the run ends.
   - Memory: every 250 ms, the app plus every process it is responsible for (macOS: WebKit WebContent, Networking and
     GPU helpers via `responsibility_get_pid_responsible_for_pid`; physical footprint, as Activity Monitor) or, on
     Windows, Shotseer.exe and its descendants (WebView2), private bytes.
4. **Results**: `results/<date>-<host>-<size>.json` (commit, machine, every metric as median/min/max over the runs,
   each bench's raw output, per-run metrics), a row below, and a table on stderr.

### Limits worth knowing

- Cold means the image's volume cache is empty. The host still caches the sparse image's blocks, and clones share
  blocks, so the "reader" MB/s in T5 is the disk-image driver's speed, not a card reader's: T5's *ratio* is the
  meaningful part. For a real reader number, run `ingest` against a real card (read-only: `--mode raw`).
- The AI model is not linked in by default: indexing a new library would run through every scenario (CPU, GPU and the
  model's memory). `--ai` measures that case.
- Other builds on the machine skew every number. The driver waits up to 5 minutes for `rustc` to go quiet before each
  measurement and records the load average; numbers taken under load are kept (with their spread), not hidden.
- `thumbs::warm_library` starts 15 s after launch and fills 400 px thumbnails newest day first (the 3,000-shot day is
  the oldest), as in normal use.
- T22 (accessibility) belongs to stream F's axe checks; the budget is listed so the summary shows it.
- Windows: the app's caches (`%LOCALAPPDATA%\shotseer`) can't be moved per run, so thumbnails may be warm after the
  first run; run it natively on Windows (from WSL the app's trace isn't reachable). `e2e/tests/perf.rs` (real-input
  cross-check) is still to come, after stream T's e2e restructuring.

## Mac baseline (M3 Pro, 12 cores, 36 GB, macOS 27.2): main at 0a17145 + this harness

Measured 2026-11-27 while seven other worktrees were compiling (load average 60–180 throughout; the driver's 5-minute
wait for a quiet `rustc` rarely got one), so every number here is pessimistic and noisy; re-run on a quiet machine before
quoting them. Raw: [results/2026-11-27-isaacs-macbook-pro-2k.json](results/2026-11-27-isaacs-macbook-pro-2k.json).

**Library benches (2k fixture; the 3,000-shot day, 7008×4672 embedded JPEGs):**

| # | Metric | Value | Budget | |
|---|---|---|---|---|
| T5 | import / raw read, verify off · on | 0.12 · 0.12 (289 · 286 MB/s vs 2,374 MB/s uncached image read) | ≥ 0.90 · ≥ 0.85 | missed |
| T5b | second destination costs | 47% (152 MB/s) | ≤ 10% | missed |
| T10 | classical cull, all cores | 24.8 ms/shot (one photo p50 90 ms, p95 190 ms) | < 10 ms | missed |
| T11 | cull per 1,000 (no faces on the Mac) | 24.8 s | < 30 s | met (classical only) |
| T12 | faces per shot | no face engine on the Mac | < 10 ms | not measured |
| T13 | AI index, MLX pipelined | 19.2 /s (inference alone 17–19 /s) | ≥ 40 /s | missed |
| T14 | tag search over 50k vectors, p95 | 5.1 s (p50 4.5 s), +170 MB per query | < 200 ms, no spike | missed |
| T14 | **after stream LIB** (streamed `vectors.f16` + top-k heap, same machine) | **28 ms (p50 22 ms), +2 MB**; phrase / similar p95 24 ms; index file built once in 189 ms | < 200 ms, no spike | **met** |
| T20 | 4K 10-bit 4:2:2 HEVC first frame (AVFoundation) | 194 ms (168–215) | < 150 ms | missed |
| – | thumbnail 400 px from the 33 MP embedded JPEG | p95 318 ms one thread; 55 /s all cores | (T4 needs ≥ 200 /s) | |

**App scenarios: not in the baseline yet.** The owner's screen was locked for the measured runs; WebKit then draws no
frames and holds back image loads, so the driver skipped them (`app_skipped`). Run `cargo xtask perf --reuse` with the
screen unlocked to add them. One earlier trial run (unlocked, 1 run, load ~100, before two driver fixes) is indicative
only:

- import preview of the 2,000-shot card 2.6 s after it was listed; first thumbnail 3.7 s (T2 ≤ 0.3 s), viewport 4.6 s
  (T3 ≤ 1 s); paging the grid ran at 1.6 thumbnails/s and didn't finish in 4 minutes (T4);
- 3,000-shot day: tiles in 4.7 s (T8 ≤ 1 s), viewport not filled after 60 s, its cull took 94 s; scrolling drew a frame
  every 185 ms (T9);
- the app process alone peaked at 738 MB on the day (T16 ≤ 500 MB, before adding WebKit's processes, which that run
  didn't count).

Not measured on this Mac today: T1 (no unlocked run since the card got a real mount), T6–T7 (the loupe trial was
invalid: its keys went to the components sheet), T12, T15–T19, T21, T22 (stream F). 10k: not run (16 GB left on the
disk after other streams' builds; the 10k library benches use the same 3,000-shot day as 2k, so only the app part
differs).

## Stream H: thumbnail queue and caches (2026-11-27, M3 Pro)

`examples/thumbbench.rs` drives the thumbnail server without the app on a perfcard card (7008×4672 embedded JPEGs,
35 MB ARWs), in two modes: `baseline` reproduces the server before stream H (one FIFO channel, every size rendered,
100% zoom re-encoded at 8192, cache keyed by path + size + mtime + width, no memory cache); `new` is
`shotseer::thumbs` as `app/src/thumbs.rs` runs it (lanes, one worker kept for the loupe, 2 GB cap, 128 MB memory
budget). Each scenario starts from an empty cache; 8 workers in both. Three runs per mode on 2,000 shots, median
(min–max). The machine was shared with other worktrees' builds (load average 30–135 during the runs), so absolute
times are pessimistic; the ratios are the point. Raw: [results/thumbbench-2026-11-27/](results/thumbbench-2026-11-27/).

```sh
cargo run --release --example perfcard -- <dir>/card --shots 10000
cargo run --release --example thumbbench -- <dir>/card --mode baseline --shots 2000 --only grid,scroll,loupe_busy,loupe
cargo run --release --example thumbbench -- <dir>/card --mode new      --shots 2000 --only grid,scroll,loupe_busy,loupe
cargo run --release --example thumbbench -- <dir>/card --mode new      --shots 10000 --only rss
```

| Scenario | Before | After | |
|---|---|---|---|
| Grid, 2,000 tiles at 400 px, thumbnails/s | 51 (43–54) | 65 (41–81) | same decode; the spread is the machine's load |
| First tile of that grid | 99 ms (86–204) | 75 ms (52–242) | (T2's server share) |
| Fast scroll through 960 tiles, stop on the last 60: all 60 on screen | 18.0 s (11.8–23.2) | **1.19 s** (0.99–1.95) | newest first; 576 stale tiles cancelled |
| … first of those 60 | 16.6 s | **0.16 s** | |
| Loupe opened while 500 tiles are queued | 8.9 s (7.0–9.7) | **0.19 s** (0.18–0.21) | loupe lane + its own worker |
| Loupe frame 2560 px, cold, p50 · p95 | 124 · 221 ms | 163 · 274 ms | +content key (128 KB read) and the embedded-JPEG size probe; under load |
| Loupe next / prev from cache, server p95 | 0.10 / 0.06 ms | 0.03 / 0.02 ms | disk cache was already page-cached: both far under T6's 50 ms |
| Zoom to 100% (7008 px), p50 · p95 | 341 · 469 ms | **1.8 · 2.2 ms** | the embedded JPEG sent as it is, no decode or re-encode (T7) |
| 10k-shot day: grid over all + loupe through 500 frames, process footprint now · peak | 166 · 174 MB | 291 · 299 MB | +the 128 MB loupe memory cache (83 MB used: perfcard JPEGs are small) |
| Disk cache after that (10k × 400 px + 500 × 2560 px) | unbounded, per width and path | 152 MB, capped at 2 GB, LRU | T19 |

Found by the 10k run: the first version kept the encoder's output buffers in the memory cache with their spare
capacity (about 4× the JPEG), so the footprint reached 880 MB while the budget said 83 MB. The budget now counts
allocated bytes and buffers are shrunk before they're kept (`the_memory_budget_counts_what_is_allocated_not_just_the_bytes_used`).

Not measured here: the app-level T2–T4/T6 (the WebView's own decode and the 503 retries) need an unlocked screen
(`cargo xtask perf --only app`); the thumbnail decode itself (`bench` "thumbnail 400", T4b's 200/s) is PIPE's
(decoder bake-off), unchanged by H. `cargo xtask perf --only bench,app` on stream H (screen locked, so the app part
was skipped): thumbnail 400 px p50 45.5 / p95 47.2 ms, 180 /s on all cores, on a quieter machine than the
baseline's 55 /s (row below).

## Runs

`met` / `missed` / `not measured` count budgets; `missed` lists value and unit (over budget, whether or not beyond the
15% `--check` slack).

| Date | Host | Commit | Size | Met | Missed | Not measured | Missed (value) | Raw |
|---|---|---|---|---|---|---|---|---|
| 2026-11-27 | isaacs-macbook-pro | 0dddabd | 2k | 1 | 8 | 20 | T5 0.12 ×; T5v 0.12 ×; T5b 0.47 share; T10 24.8 ms; T13 19.2 /s; T14 5105 ms; T14m 170 MB; T20 194 ms | [json](results/2026-11-27-isaacs-macbook-pro-2k.json) |
| 2026-11-27 | isaacs-macbook-pro | 8524517 (stream H; `--only bench,app`, screen locked: app skipped) | 2k | 0 | 1 | 28 | T13 21.8 /s | [json](results/2026-11-27-isaacs-macbook-pro-2k-stream-H.json) |

## Stream LIB: search on a streamed index (2026-11-27, M3 Pro, `searchbench --vectors 50000 --queries 8`)

| Route | Tag search p50 | p95 | Memory added by a query | Notes |
|---|---|---|---|---|
| Before (`--old`: load every vector, describe each) | 3,479 ms | 6,418 ms | +170 MB | same run conditions as below; PERF's baseline 4.5 s / 5.1 s |
| After (`vectors.f16` streamed in 1 MB chunks, top-k heap) | 22 ms | 28 ms | +2 MB | identical hit counts per tag |
| After, phrase search + find similar | 13 ms | 24 ms | +2 MB | one 768-d query vector each |

The index file (half precision, 75 MB at 50k) is rebuilt only when the store's write generation moves on (189 ms at
50k); where it can't be written (read-only drive) the same heap runs over the SQLite rows. No quantisation was needed.
