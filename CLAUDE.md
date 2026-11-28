# CLAUDE.md: working on siftshot

Everything needed to build, test, package and run siftshot. Read this first; it replaces per-session memory.
Decisions with their reasons are in `docs/adr/` (read the index there before changing installers, updates, components or AI).

## What it is

Rust workspace, MIT OR Apache-2.0 (ADR 0017), one version (root `Cargo.toml` `[workspace.package]`). `src/` is the `siftshot` library; `src/main.rs` + `src/cli/` the CLI (binary `siftshot`, one file per command family). `app/` is the Tauri 2 desktop app (`Siftshot`): `app/src/` has one module per feature (import, library, develop, ai, cull, tidy, sync, updates, tray, settings, open) sharing `prelude.rs`, and `app/src/platform/{windows,macos,linux}.rs` for OS integration (Explorer menus, eject via `eject.ps1`, the Mac menu bar, CLI on PATH). The Svelte 5 + TypeScript frontend is in `app/frontend` (`lib/state.svelte.ts` core + `sync`, `updates`, `tidy` feature modules). `e2e/` drives the real app with real input (Windows, macOS, Linux in a container); `xtask/` runs every project task; `examples/` are benchmarks and checks; `docs/adr` decisions, `docs/research` the experiments behind them.

| Library module | Job |
|---|---|
| `card` | find camera cards (Sony, DJI, GoPro, phones: `find_cards`), scan them; a card's identity is its volume id (`volume_id`: DiskArbitration UUID / volume serial / fs UUID + root inode), never its mount path; `leftovers`: everything else on the card (proxies, WAV, MXF, unreadable) for the format verdict |
| `media` | classify files, shot time (EXIF, Sony XML, MP4 `mvhd`) |
| `library` | content index (BLAKE3), import ledger `imported.tsv`; per-photo `flags.json`, `ratings.json`, `labels.json`, `keywords.json`, `iptc.json` (`PER_PHOTO`); `skip_dir` (never walk into Photos libraries); `find_moved`/`follow_moved`: a library on another drive letter or mount point found again by its `library-id` |
| `photo_state`, `relpath` | the one registry of per-photo state (ADR 0020): every `.siftshot` store keyed by photo path implements `PhotoStore` (records, people, AI index, clip thumbs, export record, ledger, hashes, identity) and every mover (renames, Tidy, sync, imports from another library) goes through `rekey`/`forget`/`export`/`import`/`copy`; `reattach`: photos moved in Finder/Explorer get their state back by exact content identity (`identity.tsv` size + quick hash, BLAKE3 from `hashes.tsv`); `arrive`: a photo without state takes its marks and `siftshot:Edit` from its sidecar; `save`: the only (fsynced) write. Keys are `RelPath` |
| `plan` | what goes where; `execute` copies + verifies. `video_names` names video day folders |
| `browse` | what the UI shows without a UI: cards, shots, the import preview, library days (tested) |
| `api` | the app's other wire types (`specta::Type`, like those in `browse`, `config` etc.): see Generated files below |
| `thumbs` | the `thumb://` server's queue and caches (app glue: `app/src/thumbs.rs`): three lanes (loupe frame, prefetch, grid), newest first, bounded (overflow and `thumbs_leave(day)` answer 503 no-store; Tile retries when back in view), one worker kept for the loupe; disk ladder 160/400/1280/2560 (a request uses the smallest rung ≥ its width / 1.3, so 480/520 → 400) keyed by content (size + first/last 64 KB, so renames and card → library keep thumbs) under `<cache>/siftshot/thumbs/v5`, LRU to Settings `thumb_cache_mb` (2 GB); an unreachable file (offline library) is served from any cached rung via the catalog's `&s=<size>&m=<mtime secs>`; 128 MB in-memory LRU of the loupe's encoded frames (counted by allocated capacity); a RAW's embedded JPEG is sent as it is (with an EXIF orientation block) for 100% zoom, and at a rung it fits only when upright (the ladder feeds WebGL); `examples/thumbbench.rs` measures it against the old server |
| `preview`, `dng`, `ljpeg`, `develop`, `video` | thumbnails, DNG raw develop, edits, video frames via ffmpeg |
| `lens` | lens detection (EXIF lens tags, Sony Lens Comp. settings) and correction (ADR 0016): the file's own data (Sony raw params, DNG opcodes), else lensfun (component), else none; never on top of the camera's own correction. One radial model → a 64-entry table applied first in linear light by `develop::render` and `gldevelop.ts` (`glens.ts`); `Edit.lens` auto/off; `siftshot info <file or folder>` |
| `dust` | sensor dust per camera body and day: stack of smooth areas in sensor coordinates, verified per photo (`siftshot dust`, ADR 0007) |
| `ml/` (`embed`, `tags`, `taste`, `store`, `index`), `mlx_siglip` | SigLIP 2: ONNX Runtime (Windows/Linux), MLX (macOS) |
| `ml/` (`text`, `search`, `dupes`) | search by any phrase: SigLIP 2 text encoder (MLX / ONNX) + the model's Gemma tokenizer (own BPE), tag search without it; `search`: `.siftshot/vectors.f16` streamed through a top-k heap, rebuilt when the store's generation (SQLite triggers) moves (T14: 28 ms p95 at 50k, `examples/searchbench.rs`); find similar; library-wide near-duplicates (time window + cosine, keep the best by cull score). Parity across routes: `tests/text_parity.rs` (needs the models; see its header) |
| `catalog` | per-library record of every file (size, mtime, time, camera, lens) in `<data>/siftshot/libraries/<library-id>.json` (`SIFTSHOT_CATALOGS`), refreshed incrementally after indexing; serves smart collections and browsing an unplugged library (thumbnails from the cache: `thumb://…?s=<size>&m=<mtime>`) |
| `collections` | smart collections: saved queries per library (`.siftshot/collections.json`) over flags, stars, labels, dates, camera, lens, folder, text, people (`People` trait: the hook for face identities) |
| `cull` | stacks, blur, misfires, closed eyes / soft faces, suggested picks; per-file cache (`cull-v4.json`) |
| `faces` | faces for culling (ADR 0006): Apple Vision on macOS (`vision.rs`, built in), else YuNet + MediaPipe Face Mesh/blendshapes on ONNX Runtime; main subjects, eye closure, head pitch (looking down isn't a blink), face sharpness; Vision also gives aesthetics + a feature print (`Scene`). `SIFTSHOT_FACES=vision\|onnx\|off` forces a step of the chain; `cargo run --release --example faceeval` evaluates (CEW, engine agreement, small faces, real bursts, IQA scores, cull speed) |
| `people` | People (ADR 0018, opt-in): faces → five points (`faces::Engine::identity_faces`; Vision's 76 landmarks mapped by `faces::calibrated_five`) → `align` (112×112 similarity crop) → identity vector (`model`: ArcFace by default, SFace for commercial users and as fallback; MLX via `mlx_net` + `onnxpb` on macOS, ONNX Runtime elsewhere) → `cluster` (incremental, centroid, never across "not this person") in `<library>/.siftshot/people.db` (`store`: faces, JPEG crops, vectors, persons, corrections; `forget_all`). Model switches re-embed the stored crops and carry names. `SIFTSHOT_PEOPLE_MODEL=arcface\|sface\|off` forces a step; `siftshot people setup\|index\|list\|name\|merge\|forget`; `cargo run --release --example peopleeval` (LFW verification, clustering F1, speed, MLX/ONNX parity: docs/research/people.md) |
| `components` | download ffmpeg / AI runtime / AI model / face models / People's identity models at their latest versions |
| `sync` | main library ⇄ travel machine over HTTP + Bonjour |
| `tether` | tethered shooting without camera control: libunftp (ADR 0008; passive only, uploads land flat in `.siftshot/tether/.incoming` and move into staging when complete) receives the camera's FTP transfer into `<library>/.siftshot/tether`, then the normal import runs in move mode when uploads pause (`siftshot tether`, Settings switch); the tether bar's status (D6) comes from `tether::status::Tracker` fed by real signals (accepted connections and connections that close without a login, libunftp presence events, `Auth::check` refusals (wrong password vs unknown user) and lockouts, `bind` errors, stalled uploads = out of reach, importer batches = filing, USB status) as the `tether-status` event; `tether::Control` is the running receiver's login, switch, lockouts (`unlock`) and `stop`, so Settings changes apply without a restart (a new port restarts the FTP part); `tests/tether.rs` simulates the camera over Wi-Fi (LAN address) and USB (127.0.0.2: macOS needs `sudo ifconfig lo0 alias 127.0.0.2`) |
| `tether::usb` | the same receiving over USB from any PTP camera, no driver swaps: `windows.rs` (WPD: cameras opened read-only, `WPD_EVENT_OBJECT_ADDED`, `IPortableDeviceResources` stream) and `macos.rs` (ImageCaptureCore on the main thread: CLIs call `usb::run_main_loop`); the shared part (`.part` + fsync + rename, dedupe per connection, camera status) is tested with a fake camera. `cargo run --example usbcams -- [secs] [dir]` lists cameras and prints their events (Windows: cross-build, copy to `%TEMP%`; Mac: build there). Without a camera nothing more is verifiable: manual plan in `docs/research/tethering.md` |
| `segments` | optional numbered sub-folders of a day (`01 Ceremony`, `02`, `03 Reception - Town Hall`): found by number, named now or later; `rename_folder` carries every registered per-photo store (`photo_state`) and the Lightroom catalog |
| `xmp` (`doc`) | Lightroom XMP sidecars: flags → `xmpDM:pick`, stars → `xmp:Rating`, labels → `xmp:Label`, edits → `crs:` plus the whole edit losslessly as `siftshot:Edit` (so it travels with the file, ADR 0020), opt-in AI keywords, keywords (`lr:hierarchicalSubject` path + `dc:subject` leaf) and IPTC (`dc:title`/`description`/`creator`/`rights`, `photoshop:Headline`/`City`/`State`/`Country`, `Iptc4xmpCore:Location`); byte-preserving merge, atomic writes (ADR 0005) |
| `trash` | the only delete of a photo: to the OS Trash / Recycle Bin from an explicit button (never a key), each batch logged in `.siftshot/trash-*.tsv` for Put back (macOS: NSFileManager's resulting URL; Windows/Linux: the `trash` crate's restore); records are kept. `cargo test --lib trash -- --ignored` round-trips the real Trash |
| `storage` | Settings › Storage: library bytes by kind with free space, Siftshot's caches (clearable) and downloads |
| `tools` | external tools behind one contract (ADR 0021, `docs/tools/contract.md`): `contract` (describe/events/exit codes, the panel's controls from the params schema), `runner` (spawn, JSON lines, cancel by SIGTERM / Ctrl-Break then kill after a grace, idle timeout), `check` (`siftshot tools check`: conformance §5 on a bundled sample, `schema` validates against `docs/tools/describe.schema.json`), `install` (known tools via the `uv` component, pinned git rev, one folder per revision switched by `component.json`), `outputs` (`tool-outputs.tsv`, a registered per-photo store: output ⇄ original, tool, version, params; the library lists an output right after its original with `Shot.made_by`), `fake` (`siftshot tools fake`, hidden: the test tool; `SIFTSHOT_FAKE_TOOL` flags make it slow or misbehave). `SIFTSHOT_TEST_TOOLS=<json>` replaces the tool list in tests; `tests/tools.rs` |
| `testkit` | synthetic cards (structural files, or real pictures and clips) for tests and the UI fixture |

## Rules for changes

- **Never import, move, sync or delete on someone's real media** (their library drives, cards) unless they ask for that specific operation. Build and dry-run, then hand over. Test with throwaway libraries in a scratch folder (`SIFTSHOT_CONFIG=<json>` points the app/CLI at a test settings file).
- Machine-specific notes (build hosts, addresses, the maintainer's own library) live in `CLAUDE.local.md`, which is not committed.
- **Policy (ADR 0001): always the latest, no backwards compatibility, degrade instead.** Don't add migrations or shims for old formats; version cache keys and rebuild. A missing dependency switches its feature off; the rest works. Library data (photos, ledger, flags, edits) is the exception: never discard it.
- Every Windows feature should work on macOS (and the reverse), natively: Mac menu bar, ⌘ shortcuts, menu bar template icon, Finder integration. Linux and phones speak the same sync protocol later.
- Keyboard shortcuts live in one table, `app/frontend/src/lib/keys.ts` (Lightroom Classic's defaults): components `bind({ id: handler })`, App dispatches. Hint bars, the Ctrl/⌘+/ overlay and `site/shortcuts.html` come from it; after changing it run `cargo xtask shortcuts` (`check` fails on a stale page). Never hard-code a key elsewhere.
- **Flaky tests are fixed, never just logged or retried.** Find the shared state (process-wide env vars, OS locks, ports, the clock, other test threads spawning processes) and make the test own its inputs; prove it with repeated full-suite runs under load.
- **Every per-photo store registers with `photo_state::registry()`** (ADR 0020): implement `PhotoStore` (re-key, forget, export, import) and write only through `photo_state::save`; anything else in `.siftshot` goes in `NOT_PER_PHOTO` with its reason. Movers never touch a store directly. Keys are `RelPath` (`RelPath::from_abs` / `parse`), converted at the edges. `photo_state::tests` fail on an unregistered entry or an unsafe write.
- The develop maths exists twice: `src/develop.rs` (exports) and `app/frontend/src/lib/gldevelop.ts` (WebGL preview). Change both; the UI e2e checks they match.

## Build and test

Every task goes through **`cargo xtask`** (`xtask/src/main.rs`; same on Windows, macOS, Linux, WSL). Under WSL, put `~/.cargo/bin` on PATH first.

```sh
cargo xtask check          # fmt, clippy (lib, CLI, app: for Windows from WSL), svelte-check, all tests: what CI runs
cargo xtask ui             # frontend → app/dist (pnpm if present, else node + local Vite; WSL has no pnpm)
cargo xtask app            # desktop app for this OS (from WSL: Windows)
cargo xtask e2e [card-dir] # the UI test, real input, on this machine: the Windows app (from WSL/Windows) or the macOS app;
                           #   synthetic card (examples/fixture_card.rs, src/testkit.rs) by default, a real card's folder
                           #   adds the checks that need real photos (AI search finds portraits)
cargo xtask e2e --linux    # the same steps on Linux (WebKitGTK) in an OrbStack/Docker container (e2e/linux/Dockerfile)
cargo xtask package [ver]  # installers + update feed (Velopack; DMG on macOS)
cargo xtask art            # re-render app/installer/*.png from their .html (headless Edge/Chrome)
cargo xtask gen            # regenerate every generated file (bindings, CLI docs, shortcuts page, notices): after a merge
cargo xtask notices        # regenerate THIRD_PARTY_NOTICES.md + site/licenses.html after dependency changes
cargo xtask mac <task>     # push the source + built frontend to the Mac and run the task there (e.g. `mac package`)
cargo xtask mac-install    # on a Mac: build, sign (stable local identity) and install /Applications/Siftshot.app
                           #   (--no-install, --yes, --cli); ./build-mac.sh checks prerequisites, then runs it
cargo xtask fuzz <t> [secs]  # fuzz one parser (xmp, onnx, media, sync_request; 60 s; needs cargo-fuzz; not in check): fuzz/README.md
cargo xtask clean [-n]     # remove stale build outputs (also runs after check/app/package/e2e/gen; SIFTSHOT_KEEP_BUILDS=1 skips)
cargo test                 # quick: library, import e2e, sync over localhost (tests/sync.rs)
```

- **UI test** (e2e/README.md, ADR 0012): one suite of named steps (`e2e/tests/ui/main.rs` runs the areas in order; each area's steps are in `e2e/tests/ui/<area>.rs`) on three routes. Windows:
  tauri-driver + msedgedriver. macOS: the app built with the test-only feature `e2e` (a 127.0.0.1 bridge with a
  per-run token for page queries, screenshots and clicks through `NSApp.sendEvent`; `package` refuses a binary
  that has it) as its own signed bundle `Siftshot-e2e.app`, with CGEvent keys posted to the app's process, which
  needs the **Accessibility permission** for the app you run cargo from (the test names it; System Settings ›
  Privacy & Security › Accessibility); leave the Mac unlocked and alone during a run. Under
  `SIFTSHOT_TEST_INSTANCE` the app never uses the local network (no Local Network prompt; the run checks). Linux: tauri-driver +
  WebKitWebDriver under Xvfb in the container, building into a Docker volume per checkout (`siftshot-e2e-target-<hash>`: a shared one let cargo reuse another worktree's build), never the
  host's target/. Everything goes to the fixture folder's `run/` (`%TEMP%\siftshot-e2e`, `$TMPDIR/siftshot-e2e`,
  `$TMPDIR/siftshot-e2e-linux`), the app runs with `SIFTSHOT_TEST_INSTANCE=1`, and only the test card is mounted
  (S: by `subst`, a FAT32 image at `/Volumes/SONY_E2E`, a folder). **One run at a time**: `cargo xtask e2e` holds
  `<fixture folder>/.lock` and a second run waits. Steps use real input only (`click`, `press("Mod+z")`, `press_on`,
  `drag`); known bugs run as `xfail!(…, "R13", …)` and a passing one fails the run until its mark is removed.
  `SIFTSHOT_E2E_STEPS=a,b,c` runs only those steps, `SIFTSHOT_E2E_REPEAT=step:n` repeats one (loop a flaky step cheaply). Linux route: `WEBKIT_GST_DISABLE_GL_SINK=1`
  (GStreamer 1.26 + software GL intermittently fails to map a decoded frame, WebKit bug 309438).
  Test hooks: `SIFTSHOT_TEST_CULL_DELAY_MS`, `SIFTSHOT_TEST_IMPORT_PAUSE=<file>` (each landed file waits the ms written in it, while it exists), `SIFTSHOT_TEST_TETHER=<port>:<user>:<password>` (port and login used until Settings has its own), `SIFTSHOT_TEST_NETWORK=1`, `SIFTSHOT_TEST_COMPONENTS=<feed.json>` (the components list from a local fake site, `testkit::downloads`: fast, slow, stalling, offline rows; never the network), `SIFTSHOT_COMPONENTS=<dir>`, `SIFTSHOT_TEST_STALL_SECS`, `SIFTSHOT_TEST_FAIL_BOOT=<file>` (while it exists, starting fails: the couldn't-start screen), `SIFTSHOT_TEST_TOOLS=<tools.json>` (the fake tool through `siftshot-cli tools fake`); the login item and the first-close answer are scratch files beside the test settings.
- `target/` is swept after every build task: cargo keeps a new copy of each changed unit forever (target/ reached 71 GB in a week). Our packages keep the last day's units and the newest 24; dependencies an old variant for 30 days; incremental caches 3 days. Anything removed that was still needed is just rebuilt. A `CARGO_TARGET_DIR` outside the checkout (shared by several worktrees) is never swept automatically, only by an explicit `cargo xtask clean`.
- The app crate builds for Windows and macOS on the host (no webkit dev packages in WSL; `cargo xtask check` checks it for Windows there) and for Linux inside the e2e/linux container.
- Windows paths ignore case: never put `siftshot.exe` next to `Siftshot.exe` in an install or pack folder (the CLI ships as `siftshot-cli.exe`).
- Windows benchmarks (from WSL): copy `target/x86_64-pc-windows-gnu/release/examples/<x>.exe` to `%TEMP%` and run it there (`examples/bench.rs`, `vframe.rs`, `colorcheck.rs`, `dngdev.rs`).

On the Mac (via `cargo xtask mac …` or there directly): `cargo build --release --bin siftshot`; `cargo run --release --example mlxcheck -- x.f32 ref.f32 8` checks the MLX encoder against reference embeddings.

**Mac users build their own copy** until notarised builds exist (ADR 0013): `./build-mac.sh` (thin bash: Apple silicon + macOS ≥ 14, then Command Line Tools, Metal toolchain, Rust, tauri-cli, Node 22 + pnpm, CMake, each asked before installing; `--check` stops there) runs `cargo xtask mac-install` (`xtask/src/macinstall.rs`): the `package_mac` bundle without Velopack, built with `SIFTSHOT_SELF_BUILT=1` baked in (`update::SELF_BUILT`: no feed checks, the Components sheet says "Built from source: update with `git pull && ./build-mac.sh`"; components work as usual; counts as installed in Applications for the login item and CLI link), signed inside-out with the hardened runtime, `--timestamp=none`, with `SIFTSHOT_MAC_IDENTITY`, the hash in `~/.siftshot-signing`, or a new self-signed "Siftshot Local Build" certificate (10 years, login keychain, trusted for code signing for the user) recorded there only if that file doesn't exist; ad-hoc only with a warning. Then installs to /Applications (asks before replacing it or quitting a Siftshot running from exactly that path; ~/Applications if /Applications isn't writable). Test it without touching the login keychain or /Applications: `SIFTSHOT_SIGNING_KEYCHAIN=<temp keychain> SIFTSHOT_SIGNING_FILE=<temp file> ./build-mac.sh --no-install --yes`. Docker can't build the Mac app (macOS SDK, Metal compiler, codesign).

MLX needs macOS ≥ 14 and the Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`); a failed CMake run leaves a stale cache: `rm -rf target/release/build/mlx-sys-*`. MLX is built with JIT kernels (ADR 0015): a 1.5 MB metallib ships, kernels compile on first use; `cargo run --release --example mlxbench` measures it.

## macOS routes and their fallbacks (stream MAC, ADR 0013–0015)

Every Apple-specific route degrades, never errors; `SIFTSHOT_APPLE=0` switches the `src/apple/` routes off to test
the fallbacks (`tests/apple_fallback.rs`), `SIFTSHOT_EP=onnx` the MLX one.

| Route | Falls back to |
|---|---|
| ImageIO for HEIF/HEIC/HIF (`apple::imageio`) | none on Windows: `preview::undecodable` → the thumbnail server's placeholder tile with a sentence |
| AVFoundation first frame for clip thumbnails (`apple::avframe`, ~85 ms vs 2.3 s ffmpeg on 4K 4:2:2) | ffmpeg (`video::frame`), then the card's THMBNL JPEG |
| WKWebView plays Sony 10-bit 4:2:2 HEVC natively (`video::codec_mime`) | `canPlayType` "" or a decode error → the ffmpeg 720p live preview |
| DiskArbitration card events (`apple::volumes`) | the 2 s mount-table poll |
| MLX on the GPU (SigLIP) | `SIFTSHOT_EP=onnx` / no model: AI off with "Install components" |
| Login item via SMAppService (`platform/macos.rs`) | off, with the reason in Settings (`AppInfo.autostart_note`) |
| Removable Volumes privacy | first card read waits for the window (or a library that has imported before); a refusal (EPERM) shows "Open Privacy Settings" (`cards-blocked` event) |

The Mac app starts with its window hidden (`tauri.macos.conf.json` `visible: false`); `RunEvent::Ready` shows it
unless started `--hidden` or as a login item, and installs the Finder service (`NSServices` in `Info.plist`) and the
Dock menu. With no window it uses the Accessory activation policy (no Dock icon, not in ⌘Tab). Components and models
are excluded from Time Machine (`apple::backup`) after each install. What's left after deleting the app: README
"Removing Siftshot from a Mac". Logs go through `tracing` (the library emits events with levels, never `eprintln!`; the CLI prints them as plain lines on stderr, the app as time + level lines; `SIFTSHOT_LOG=debug|info|warn|error|off`, info by default; what the CLI tells its user stays `println!`/`eprintln!`). Unless run from a terminal, the app's stderr goes to a log on every OS (`app/src/logging.rs`):
`~/Library/Logs/Siftshot/Siftshot.log`, `%LOCALAPPDATA%\siftshot\logs`, Linux's state dir (4 MB, one rotated copy;
`SIFTSHOT_LOG_DIR` overrides), and a panic writes `crash-<time>.txt` beside it, offered once in the sidebar. Help ›
Report a Problem… shows the prefilled report (version, OS, components, log tail with home as `~`) and opens it as a
GitHub issue in the browser; Siftshot sends nothing itself.

## Generated files (ADR 0009)

Change the Rust, never these; tests write them, `cargo xtask check` and CI fail if they differ from what's committed (`cargo xtask gen` regenerates all of them, with `site/shortcuts.html` and the notices). They never conflict in a merge: `.gitattributes` marks them `merge=siftshot-generated`, a driver that keeps ours (every `cargo xtask` run configures it in git's config); after a merge run `cargo xtask gen` and commit.

- `app/frontend/src/lib/bindings.ts`: every Tauri command (`commands.appInfo()`…), event (`events.importDone.listen(…)`) and the types they carry, by tauri-specta from `specta()` in `app/src/main.rs` (its `bindings` test). A new command: `#[tauri::command] #[specta::specta]`, then add it to its module's `<module>_commands!` list (top of the module; main.rs joins them in `every_command!`, and its `commands_registered` test fails on a command in no list). A new event: one line in `app/src/events.rs` (`"name" => NameEvent(Payload)`), sent with `NameEvent(p).emit(&app)`, never `app.emit("name", …)`. Wire types derive `specta::Type`. The frontend imports types from `lib/types.ts` (the `_Serialize` shape where a type has two) and calls `commands`/`events` from `lib/bindings`. From WSL the app's tests run as a Windows binary (xtask copies `WebView2Loader.dll` beside it).
- `THIRD_PARTY_NOTICES.md` (every licence text the binaries owe; shipped beside the app by `package`) and `site/licenses.html`: from `cargo metadata` (crates reachable from `siftshot` and `siftshot-app` on the shipped targets), the frontend's runtime packages in `node_modules`, and the hand-kept `COMPONENTS` list, by `xtask/src/oss.rs` (`cargo xtask notices`). Rerun after any Cargo.lock or frontend dependency change. The licence policy is `deny.toml` (cargo-deny: `check` runs it when installed, CI always).
- `docs/cli/man/*.1`, `docs/cli/completions/` (bash, zsh, fish, PowerShell) and `site/cli.html` (the website's CLI reference, styled by `site/style.css`): from the clap definitions in `src/main.rs` by `src/cli/docs.rs` (`cargo test --bin siftshot cli_docs`). Not shipped in the installers yet.

## Packaging and updates (ADR 0002)

- `cargo xtask package` (Windows from WSL: `vpk "[win]" pack`; on the Mac: `cargo xtask mac package`). Needs the .NET SDK in `~/.dotnet` and `vpk` in `~/.dotnet/tools` on the machine that packs. Output `target/velopack/Releases/` (`SiftshotApp-win-Setup.exe`, nupkgs, `releases.win.json`) or `target/velopack-mac/` (`Siftshot-<ver>.dmg`, feed). Rebuilding a version already in the feed clears that feed (Velopack refuses duplicates): bump the version for anything you'll ship.
- Install id is **`SiftshotApp`** (`%LOCALAPPDATA%\SiftshotApp`). `Siftshot` would be the same folder as the data dir `%LOCALAPPDATA%\siftshot`; `io.github.siftshot` holds the WebView2 profile. Never let an installer touch `%LOCALAPPDATA%\siftshot`.
- The version lives once, in the root `Cargo.toml` `[workspace.package]` (lib, CLI, app and installers all read it). Test an update without the UI: build the next version into a folder, then `SIFTSHOT_UPDATE_URL=<that folder> Siftshot.exe --update-now` (it applies and restarts hidden). The installed app checks the feed (GitHub Releases, quiet until public) once a day.
- Installer artwork: `app/installer/splash.html` and `dmg-background.html` → PNGs with `cargo xtask art`.
- macOS: Velopack Mac packaging must run on the Mac (`vpk pack` there). Signed inside-out with the hardened runtime, a secure timestamp and `app/Siftshot.entitlements` (ADR 0013), with a "Developer ID Application" identity from the keychain if there is one, else the certificate whose fingerprint is in `~/.siftshot-signing` (or `SIFTSHOT_MAC_IDENTITY`; neither is in the repo; without them it's ad-hoc). Notarisation comes later (owner's plan, ADR 0013); until then users build their own (`./build-mac.sh`), and the dormant notarise path switches on when a Developer ID and notarytool profile exist. Releases must always use the same long-lived signing identity (ad-hoc would reset users' privacy permissions on every update). Output `Siftshot-<ver>-arm64.dmg` (Apple silicon, macOS 14+). A stable signature is what makes macOS remember Siftshot's privacy permissions across updates. Over SSH the login keychain is locked, so `xtask` runs the signing commands in the logged-in session through a temporary launch agent (someone must be logged in on the Mac). `package_mac` honours `CARGO_TARGET_DIR`.

## Components (ADR 0003, 0004)

`siftshot components [--install]` (or Settings → Updates & components). Stored in the data dir (`%LOCALAPPDATA%\siftshot\components`, `~/Library/Application Support/siftshot/components`).

| | Windows | macOS |
|---|---|---|
| ffmpeg | BtbN LGPL build, newest `nX.Y` (skipped if PATH has one as new) | osxexperts.net arm64 (VideoToolbox; a GPL build) |
| AI runtime | PyPI: `onnxruntime-gpu` + its `nvidia-*` deps if an NVIDIA driver is present, else `onnxruntime-directml` | none: MLX is compiled in |
| AI model | `onnx-community/siglip2-base-patch16-512-ONNX` vision + text fp16 (fp32 on Linux without NVIDIA) + Google's `tokenizer.json` (versioned by file checksums) | `google/siglip2-base-patch16-512` `model.safetensors`, downloaded whole and sha256-checked while streamed, split into vision (as published) and text (f16) tensors, + `tokenizer.json`; `siftshot components --only ai-model` |
| Lens profiles | lensfun database (CC BY-SA 3.0) `data/db/*.xml` at the newest commit of `lensfun/lensfun`, each file checked against its git blob id; ~5 MB | same |
| People: SFace | `opencv/face_recognition_sface` newest float `face_recognition_sface_<yyyymon>.onnx` (Apache-2.0, LFS sha256), only while People is on | same, run on MLX |
| People: ArcFace | `deepinsight/insightface` newest release with `buffalo_l.zip` → `w600k_r50.onnx` (non-commercial research licence: only after the user answers "not commercial" and accepts; GitHub digest, else the sha256 recorded in `INSIGHTFACE_KNOWN`; never hosted by us) | same, run on MLX |
| uv (Python tools) | astral-sh/uv newest release, the static build (`uv-<arch>-pc-windows-msvc.zip`), GitHub asset digest; a uv on PATH is used when there's no own copy | `uv-aarch64-apple-darwin.tar.gz` (Linux: the musl build) |
| Face models | `opencv/face_detection_yunet` newest float YuNet (MIT) + `fernandotonon/QtMeshEditor-models` `mocap/face/face_landmarks.onnx`, `face_blendshapes.onnx` (MediaPipe, Apache-2.0); ~6 MB, needs the AI runtime | "Face checks (Apple Vision)": built into macOS, nothing to download, on by default |

Every row follows one contract (stream ONBOARD): purpose, size, "Without it: …", `needs` (faces and People need the runtime off macOS), Install / Reinstall / Remove / Show in folder, and a failed check or install as a `Problem` (D10: sentence, what to do, raw detail behind Details; offline is one banner). Downloads give up after 60 s without a byte (stall timeout), can be cancelled (`Ctl.cancel`), check free space first, and run in the background (the sheet closes; the sidebar's HealthBar shows progress and Cancel). Sources are checked in parallel. "Later" is remembered (`<data>/components-later`): the startup offer is made once, then only where a feature needs a component. Found updates persist (`update::pending`: sidebar row, tray dot) until installed.

Every download is checked against its published SHA-256 (PyPI digests, GitHub asset digests, Hugging Face LFS oids, the osxexperts page; on macOS ffmpeg and ffprobe are two zips). Installs build in `<id>.new` under a per-component OS lock and swap in; a runtime in use (Windows keeps loaded DLLs) stays staged and is swapped in at the next start (`components::recover_all`). The PyPI resolver honours every specifier and environment marker (small PEP 440/508 evaluator, with tests). Tag vectors are built into the binary (`models/tags.*`; `SIFTSHOT_TAGS=<dir>` overrides).

A locally exported fused fp16 model in `<data>/models/` wins on Windows (227/s on CUDA vs ~100/s for the public one). Embeddings are identical across all routes (cosine ≥ 0.9999), so switching never needs a re-index.

## Sync (main library ⇄ travel machine)

`src/sync.rs`: HTTP/1.1 + JSON on port 47821 (its own small server with socket timeouts), Bonjour `_siftshot._tcp`, `/v2/` paths. Pairing is SPAKE2 over the 6-digit code (5 tries per code); the shared secret never travels afterwards: every request and every answer is signed (device id, time, nonce, body hash), so a device on the LAN can at most relay. File contents are not encrypted. Sync never creates a library folder (an unplugged drive's mount point stays unusable); making a computer the main library marks its folders. Nested libraries are skipped and refused. Content dedupe by BLAKE3; received files land in the main library's existing day folder for that date (even renamed) or keep the travel folder's name; every write is re-read and verified; every registered per-photo store follows (`photo_state`; faces and names only with `PeopleSettings::sync_names` on both computers), and freeing drops the travel machine's state for what left. Freeing travel copies is the user's choice each time (`Keep::Free` default, `Recent`, `All`). CLI: `siftshot sync status|role|serve|pair|push`. The macOS app declares `NSLocalNetworkUsageDescription` and `NSBonjourServices` in `app/Info.plist`. Tested PC ↔ Mac (Mac as main: WSL can't receive LAN connections without a firewall rule).

## Known facts worth not rediscovering

- Sony A7 V clips are HEVC 10-bit 4:2:2 (Rext): Chromium/WebView2 refuses them (`canPlayType` "no"); DJI 10-bit 4:2:0 plays natively. Sony's card THMBNL JPEGs are darker with clipped highlights, so video previews come from the clip's first frame via ffmpeg.
- The media server (`app/src/media.rs`) serves clips like a media server: `Content-Length` always (tiny_http would chunk anything ≥ 32 KB, which WebKitGTK takes for a live stream), `Accept-Ranges`, 206/416 with `Content-Range`, HEAD, a thread per response. The player's `<video>` is `preload="metadata"`: with `auto`, WebKitGTK (2.54, GStreamer 1.26) buffers a clip of known length in GStreamer's on-disk `downloadbuffer`, which can report ~5% mid-clip with the whole file cached; WebKit pauses for buffering and the level never moves again (stall at ~0.16 s).
- DNGs from Adobe DNG Converter 16 carry only raw camera colour plus a 256 px preview; `dng.rs` develops them (Adobe Standard from the file).
- Sony XML times are camera-local; MP4 `mvhd` is UTC.
- Lightroom catalog: `config::lightroom_catalog` (Settings › Lightroom Classic: the saved one, `lightroom_none`, else the only one found; never auto-found under `SIFTSHOT_TEST_INSTANCE`) is what renames, Tidy and the sidecar checks use. A sidecar is never *created* for a photo that catalog has until the user chooses (`xmp.in_catalog`: ask/write/new; held writes surface as the `lightroom-held` event). Tidy's Undo relinks the catalog back instead of restoring the pre-merge backup; cross-drive Tidy originals are removed only after a checksum-verified library copy and backup copy (no backup drive: they stay). Edits of a RAW+JPEG shot are keyed on the RAW (`develop::edit_key`).
- Lightroom Classic ≥ 13.2 reads/writes flags as `xmpDM:pick` (1/0/-1); it reads `<stem>.xmp` sidecars only for raws (and DNGs when newer), embedded XMP for JPEG/HEIC. Its crop corners are in sensor orientation, `source = R(CropAngle)·frame`. `siftshot xmp <dir> --dry-run` previews sidecar writes (docs/research/lightroom-xmp.md).
