# siftshot: how hard is a move to an egui UI, and what to build now so the UI stays swappable

Date: 2026-11-28. Read-only assessment of `~/src/personal/siftshot`. Nothing was built or changed. Line counts come from `wc -l`. The Svelte files have long lines, so bytes are given as well where they matter. LightCraft was only glanced at, because another agent is studying it.

## TL;DR

- **Switch difficulty today: hard, but well bounded.** The engine is fine: the library (~45k lines in `src/`) is UI-free and is reused unchanged. What would have to be rewritten:
  - the Svelte frontend: ~7,150 lines / ~410 KB excluding `bindings.ts`. About 2,200 of those lines are logic in `lib/*.ts`; the rest are dense views.
  - the parts of `app/src` that are Tauri glue: ~5,860 lines, about half orchestration tied to `AppHandle`, statics and Tauri-only middleware.
  - all of `e2e/tests/ui.rs`: 1,600 lines, 47 steps, 303 JS page queries, 213 CSS-selector clicks and key presses.
  - a video player, which the webview gives for free today.

  Rough size: **8–12k lines of new egui Rust plus a rewritten UI test, about 3–5 engineer-months for parity**. Video playback and accessibility are the long poles.
- **The good news.** The Rust side is already well shaped: typed commands and events (tauri-specta, ADR 0009), `browse` as "what the UI shows without a UI", and the `thumbs` queue in the library. The bad news is that the *app's* behaviour sits in three places: TypeScript (selection, marks/undo, filters/bursts, import ticks and disk-space verdict, navigation, keymap), Tauri glue (cull taste trimming, export paths, ordered writes, background job singletons as statics), and the library.
- **Top 5 moves now** (each also pays off today; details in §7):
  1. Data tables generated from Rust: the keymap, filters, verdict reasons and settings form metadata, all written by `cargo xtask gen` and checked like `bindings.ts`.
  2. An `app-core` crate holding the context, jobs and an `EventSink` trait. This is the RUSTQ "no globals" item with a target. `app/src` becomes thin `#[tauri::command]` wrappers.
  3. Domain logic moved out of TS into Rust commands: import totals and blocking, the suggested-reject rule, filter and burst visibility, open-path resolution, and the per-file write ordering.
  4. One shader source: WGSL in the library, turned into GLSL ES 300 by naga at gen time, with the parity check run in `check`.
  5. Behaviour tests against `app-core`, plus golden vectors that pin whatever pure logic stays in TS (selection, undo, key matching) until it moves.
- **What argues against egui (today):**
  - video: the native HEVC 10-bit 4:2:2 playback in WKWebView (ADR 0014) plus the MSE live preview would have to be rebuilt on AVFoundation, Media Foundation or ffmpeg into textures.
  - accessibility: the ARIA/axe/WCAG work done in streams A2 and F has no drop-in equivalent; AccessKit is good, but custom widgets need hand-made nodes.
  - text and IME polish.
  - CSS-grade layout and theming.
  - the cost of re-proving 47 UI steps.

  For egui: a single GPU pipeline in wgpu, no IPC or serialisation, thumbnails straight to textures, no WebKit vs WebView2 divergence (the cause of R13 and the Mac focus bugs), headless `egui_kittest` UI tests on every OS, and LightCraft's wgpu modules.

---

## 1. Where the logic lives

### 1.1 Frontend (`app/frontend/src`, ~7,150 lines excl. the generated `lib/bindings.ts` at 2,750)

| Module | Lines | What it holds | Verdict |
|---|---|---|---|
| `lib/state.svelte.ts` | 627 (31 KB) | Navigation history (`navigate/back/forward`, `reachable`, 200-deep); event wiring for all 33 events; **import state machine** (`ImportState`, `openImport`, `onCardInserted` same-card/busy rules, `present`, `sameCard`); **tick model** (`toggleShot`, `setDay`, `tickable`, `seenNew` auto-tick of newly seen shots); **`selectedTotals` + `importBlocked`** (per-disk need vs free summed across photo/video/backup with a 512 MB margin, then the sentence); `runImport` "exact selection" rule; **speed / time left / stall** estimation (8 s window, 20 s stall); `openPath` (file vs folder by regex, case-folded path match, synthetic "outside" day); `allCards` id joining; `saveSettings` "import follows settings if untouched" rule; `shotsWords` | **Business logic in TS.** Import ticks/totals/blocking and openPath belong in Rust (`browse`/`plan`). Navigation history and toast are UI-core (app-core). |
| `lib/selection.svelte.ts` | 221 | ADR 0010 selection: `ids/anchor/focus`, `only/toggle/extendTo/all/none`, `click` (platform modifier), `move` (arrow keys), `edge`, `reconcile` (R14: the focus moves to the shot that replaced a hidden one), `open` (loupe) | Pure logic, except `rowNeighbour`, which measures DOM rects (`getBoundingClientRect`), and `syncDom` (DOM focus). The reducer belongs in app-core; geometry stays per UI. |
| `lib/marks.svelte.ts` | 166 | Optimistic marks store (`now/pending/done/clock`, `settle` vs stale disk reads), **a per-file write chain** (duplicates the Rust `serial_writes` ordering), failure rollback, `markKeys` (P/X/U set rules, flag step reject→none→pick, label 6–9 toggles, rate up/down, repeat ignored, auto-advance with Caps Lock), group summaries | Mostly domain/UI-core logic. The mark rules (`stepFlag`, label toggle, repeat rule) are pure and portable. The optimistic/settle machinery exists only because state lives on the far side of IPC. |
| `lib/undo.ts` | 66 | Undo/redo stacks, `group` into one step, 200 cap, labels for menus | Pure; app-core. |
| `lib/keys.ts` | 291 (19 KB) | **The keymap table** (`SHORTCUTS`, `SCOPES`), `matches` (layout rules: code vs key, AltGr, ⌥ physical keys, Mac mod), WCAG 2.1.4 single-key mode, display text per platform, `bind/run/dispatch/perform` | The table is data that is *also* needed by Rust: the Mac menu accelerators in `app/src/platform/macos.rs:62-94` are hand-written strings (`"Cmd+,"`, `"Shift+Cmd+I"`, `"Cmd+1"`…). ADR 0011 says menus come from `app/src/keymap.json` via `cargo xtask shortcuts`, **but no keymap.json exists**: the menus and the table can drift today. Matching rules are DOM `KeyboardEvent`-shaped. |
| `lib/sync/tidy/updates/people.svelte.ts` | 149/122/50/80 | Feature state + event wiring; `people.matches` (person filter = set of paths) | Thin; mostly UI state. |
| `lib/gldevelop.ts`, `glens.ts`, `gldust.ts` | 186/53/137 | **Develop, lens and dust maths duplicated in GLSL** (`FS`, `LENS_GLSL`, `SPOTS_FS`) plus TS ports of `fill_scale`, `clamp_crop`, spot placement | Third copy of `src/develop.rs`, `src/lens/mod.rs` and `src/dust/remove.rs` maths (see §3). |
| `views/DayView.svelte` | 341 (21 KB) | **Filters** (`all/picks/rejects/unflagged/rated/suggested`), **`suggestedReject` = blurry‖misfire‖eyes_closed‖soft_face** (the D3 rule), **burst collapse** (stack, best, expanded/allOpen), dust chip filter, person filter, **segment sections**, cull reply sequencing, tether reload-in-place keeping scroll | Domain rules in a view. The suggested-reject rule and the visible-list pipeline belong in Rust. |
| `components/Loupe.svelte`, `VideoPlayer.svelte` | 460 / 405 | Loupe zoom/crop/develop UI; video player over `<video>` + **MediaSource/SourceBuffer** for the ffmpeg fMP4 live stream, `canPlayType` fallbacks | Web-specific rendering (§3). |
| Other views/components | ~3,300 | Import, Tidy, Sync, People, Collections, Settings sheets, Sidebar, DateTree, Inspector, CropOverlay… | Markup and wiring. These need a rewrite in any new UI; no reuse. |

**Estimate.** Of ~7,150 TS/Svelte lines:

- ~1,300 are logic that should be Rust whatever the UI: the import model in `state.svelte.ts`, selection, undo, mark rules, filter/burst/section pipeline, openPath.
- ~380 are shader/maths duplicates.
- ~5,500 are presentation. Presentation is a rewrite in any shell; the logic is a *port* today and would be *reuse* if moved first.

### 1.2 Tauri command layer (`app/src`, 5,861 lines, 105 commands, 33 events)

It is **not a thin adapter**. It holds real logic, global state, threads and caches:

| File | Logic / state that isn't glue |
|---|---|
| `main.rs` | `AppState` (Tauri-managed): `cards`, `scans` (card scan cache), `progress`, `merge_plan`, `pending_open`, `cull_cache`, `pair`, `mdns`, `sync_cancel`. Several startup threads. |
| `cull.rs` | statics `FACE_PASSES`, `RUNS` (per-day cancel flags), `face_engine()` OnceLock, `retrain_taste_later` RUNNING flag. **`cull_day` contains business logic**: the taste-model trimming of suggested picks to `keep_count` (lines ~127–150) belongs in `siftshot::cull`/`ml`. |
| `ai.rs` | statics `TAGGER`, `INDEXING`, `INDEX_AGAIN` (a run-again-after singleton job); `search_tag_now` builds shots and sorts by relevance (fine as a library fn). |
| `find.rs` | static `TEXT: Mutex<Option<Sender<Job>>>`: a text-encoder worker thread. |
| `thumbs.rs` | statics `POOL_QUEUE`, `cache()`; n+1 worker threads; **the `thumb://` URI scheme handler** (Tauri `UriSchemeResponder`, CORS, 503 cancellation semantics). The queue and caches themselves are already in `siftshot::thumbs`. |
| `media.rs` | statics `MEDIA`, `CLIP_FAILS`, `PIPE_FAILS` (pipeline demotion policy: give up after 3 clips), `LIVE`; a **tiny_http server** for `/file` (ranges), `/live` (ffmpeg fMP4), `/story` (sprites): this exists only because the player is an HTML `<video>`. |
| `develop.rs` | static `DEV_CACHE`; `develop_preview` (Rust render → JPEG → base64 data URL: **already a Rust preview path**, used when WebGL2 is missing, `Loupe.svelte:181`); **`export_photos` decides the export folder policy** (`Exports/{year}/{day}`, "Undated"), which belongs in the library. |
| `library.rs` | `serial_writes`: **an `Invoke` middleware that orders writes on a writer thread**. This is Tauri-specific, and it is also duplicated by the per-file promise chain in `marks.svelte.ts`. |
| `import.rs`, `tidy.rs`, `sync.rs`, `tether.rs`, `people.rs`, `update(s).rs`, `tray.rs` | Job orchestration with `std::thread::spawn`, singleton flags (`QUITTING`, `SERVING`, `PUSHING`, `PEOPLE_INDEXING/AGAIN`), progress via `XEvent(..).emit(&app)` (40 emit sites), 37 command fns taking `AppHandle`. |
| `platform/*` | OS integration (menus, Explorer verbs, Finder service, Dock, eject): ~850 lines. Mostly reusable under egui if decoupled from `tauri::App`. The Mac menu uses `tauri::menu` (muda underneath). |
| `e2e_bridge.rs` | Test-only page-query bridge (web-specific). |

**There is no UI-agnostic "app core" today.** egui could call the *library* directly (that part is good). But it would have to re-create:

- the job singletons and their cancel/again semantics;
- the cull cache under its lock;
- the writer ordering;
- the scan cache;
- the event fan-out.

All of these are bound to `AppHandle`/`tauri::State` or to process statics.

## 2. The command/event boundary

- **Contract quality: good.** tauri-specta generates `commands.*`, `events.*` and every wire type (`specta()` in `app/src/main.rs`; ADR 0009). Wire types live in the library (`browse`, `api`, `config`), so a second shell can use the same Rust types natively. This is the strongest asset for swappability.
- **Shape problems:**
  1. Commands are *Tauri functions*, not *core functions*. Each is `#[tauri::command] async fn x(app: AppHandle, …)` with `spawn_blocking`, so there is no `core.x(…)` an egui frame could call.
  2. Events are emitted to the webview (`.emit(&app)`). There is no sink abstraction an egui loop or a test could subscribe to.
  3. State is split between `tauri::State<AppState>` and ~25 process statics (list above). That blocks parallel tests and a second shell, and RUSTQ item 3 already names it.
  4. Some interfaces are transport artefacts:
     - the `thumb://` URL grammar (`?w=&p=&s=&m=`);
     - the media server's token URLs;
     - data-URL JPEGs from `develop_preview` and `people` face crops (`people.rs:50 data_url`);
     - the 503-means-retry contract.

     In egui these become "give me a texture handle for (path, width, lane)", so the queue API in `siftshot::thumbs` is the right level, and the HTTP framing is not.

## 3. Web-specific rendering paths, and whether a Rust/wgpu twin exists

| Path | Today | Rust twin? | egui cost |
|---|---|---|---|
| Develop preview | WebGL2 fragment shader `gldevelop.ts` FS, with `LENS_GLSL` (`glens.ts`) and `SPOTS_FS` (`gldust.ts`) spliced in | **Yes, CPU**: `src/develop.rs` (`geometry`, `tone`, `spots`), `src/lens` (`apply`), `src/dust/remove.rs`; `develop_preview` already composes them. No GPU (wgpu) twin. | Port GLSL→WGSL once (~250 lines of shader), render through an `egui_wgpu` paint callback. Medium. |
| Shader duplication | **Three copies** of the develop maths: GLSL (TS), Rust CPU, and TS helpers (`fillScale`, clamp crop, spot placement). CLAUDE.md: "Change both". Parity: `scripts/glparity.mjs` (headless Chrome vs `examples/dustparity.rs`; **manual, not in `check`**), `gldust-check.mjs`, and a UI e2e pixel check (R5). | | One WGSL source removes the GLSL copy for either shell (§7 M4). |
| Thumbnails | `thumb://` URI scheme into the bounded lane queue (`siftshot::thumbs`); `<img>` tiles retry on 503 | Queue + caches **already library code** (stream H) | Replace the URI scheme with a texture loader over the same queue. Low-medium. |
| Video | `<video>` (native codecs; WKWebView plays Sony 10-bit 4:2:2 HEVC, ADR 0014) + **MSE** fMP4 from ffmpeg `/live`, storyboard sprites, 14 player keys | ffmpeg pipelines + `video::codec_mime` in Rust; **no Rust decoder-to-texture player** | **High.** Needs AVFoundation (Mac) / Media Foundation (Windows) / ffmpeg decode into wgpu textures, A/V sync, audio output, seeking. This is the single biggest egui item. |
| Layout | CSS (`styles/global.css`), justified grid; `rowNeighbour` uses DOM rects | none | egui has no flexbox/grid; a justified grid and virtual scrolling are custom (`ScrollArea::show_viewport`). Medium. |
| Accessibility | 49 `aria-label`, 27 `aria-pressed`, listbox/option grid with roving tabindex, progressbar, radiogroup, live regions; axe-core in the UI test (plan stream F) | none | AccessKit gives roles and names on Mac and Windows, but custom widgets (tile grid as listbox, slider, crop) need hand-made nodes; no axe equivalent (kittest queries the AccessKit tree, which is a partial substitute). Medium-high to reach today's level. |
| Menus | macOS menu bar via `tauri::menu` (muda) with hand-written accelerators; tray; Windows Explorer verbs | Rust already | Use `muda` + `tray-icon` directly (what Tauri uses). Low. |
| Dialogs | `<dialog>` sheets (3) + ConfirmDialog; folder pickers via `tauri-plugin-dialog` (rfd underneath) | pickers via `rfd` | Sheets become egui modals; pickers use `rfd`. Low. |
| Drag and drop / context menu | `drag` steps in the e2e; 4 `oncontextmenu` | | winit file drop + egui context menus. Low-medium. |
| Deep links, single instance, autostart, updater | Tauri plugins | partly (Velopack update is own code) | Replace the plugins (single-instance, deep-link registration per OS). Medium, mostly packaging. |
| Window chrome | `tauri-plugin-decorum` custom titlebar | | winit/eframe decorations. Low. |

## 4. Tests

- **Library/CLI tests** (`tests/*.rs`, in-module tests): UI-independent; survive any swap.
- **UI test** (`e2e/tests/ui.rs`, 1,600 lines, 47 `step!` + 1 `xfail!`): **essentially 100% web-specific.** Steps drive CSS selectors (`click("#main .tile…")`), read the DOM through 303 `js`/`wait_js` calls (`document.querySelector('#settings h1')?.textContent`), and use `window.__TAURI__.core.invoke`. The infrastructure is web-specific too: tauri-driver/msedgedriver/WebKitWebDriver, and the Mac `e2e_bridge.rs`.
- **What is behaviour vs UI.** Many steps assert *behaviour* that does not need pixels:
  - `picks_filter_counts_flags_only`, `filtered_flagging_keeps_selection`, `shift_click_range_then_p`, `pick_sets_never_toggles`, `automatic_verdict_is_not_a_reject`, `next_day_resets_filter`, `tether_batch_keeps_scroll_and_marks`;
  - import verdict sentences and tidy-up wording.

  These could run against an app-core API in milliseconds, on every OS, in CI, with no driver. Real-input concerns (WebKit focus, ⌘-click vs Control-click, AltGr) stay UI tests in whatever shell.
- **Rough split:** about half the steps are core behaviour expressed through the DOM; the rest are interaction, focus or visual checks.

## 5. egui realities (as of late 2026)

- **Accessibility.** eframe integrates AccessKit (Windows UIA, macOS NSAccessibility, Linux AT-SPI). Built-in widgets expose roles, labels and values. Custom painted widgets (the tile grid, crop overlay, histogram) need explicit `WidgetInfo`/AccessKit nodes. Coverage is good for forms and buttons and weaker for complex composite widgets; there is no axe-style linter. Source: egui `docs/accessibility.md`.
- **IME / text.** IME composition handling and visuals were overhauled in egui 0.35 (underlined composition, a visible cursor, `owns_ime_events`). This is usable, but historically the weakest area on macOS and Windows, so test CJK input in the name, IPTC and search fields. Rich text, BiDi and RTL are limited compared with a browser.
- **Native menus.** egui has none; use `muda` (Tauri's own menu crate) for the Mac menu bar and Windows menus, and `tray-icon` for the tray. Accelerators would then come from the same keymap table (§7 M1).
- **Large virtualised grids.** `ScrollArea::show_rows` / `show_viewport` virtualise; textures are managed by hand (load, evict, and lane priority are yours, which matches `siftshot::thumbs`). A justified, variable-width grid is custom layout.
- **Video playback.** Not in egui. Community crates exist (ffmpeg- or GStreamer-based players). For HEVC 10-bit 4:2:2 on a Mac you want AVFoundation hardware decode into a Metal/wgpu texture, which is platform code per OS. The biggest gap against today's webview.
- **GPU image pipeline.** Strong: an `egui_wgpu` paint callback runs your own WGSL pipeline in the egui frame. The same WGSL could also render exports headless through wgpu. LightCraft is a whole non-destructive editor in this shape (GitHub: Rust plus ~145 KB of WGSL, updated 2026-11-28).
- **Theming.** `Style`/`Visuals`: tokens, rounding, spacing. Far less expressive than CSS. Fine for a pro-tool look; a lot of work for today's custom look.
- **Testing.** `egui_kittest` runs the real UI headless, queries widgets by AccessKit role and label (the same tree screen readers use), simulates input and takes snapshots. egui 0.35 also added `egui_inspection` (read and drive a running app's AccessKit tree; `egui_mcp` for agents). This is a real advantage over WebDriver plus a custom Mac bridge.
- **Hot reload.** No CSS-style live reload. Rust hot-patching (Dioxus `subsecond`) works with egui experimentally; the iteration loop is otherwise a recompile. That matters for UI polish velocity.

## 6. Difficulty of the switch today

| Piece | Work | Size |
|---|---|---|
| Views and components (Import, Day/Month/Search, Loupe, Develop, Tidy, Sync, People, Collections, Settings, Sidebar…) | rewrite | ~5,500 TS/Svelte lines → ~6–8k Rust |
| Logic in TS (import model, selection, marks/undo, filters/bursts, nav, keymap) | port to Rust | ~1,300 lines |
| App glue: replace `AppHandle`/`State`/statics with a context and event sink; drop `thumb://`, the media HTTP server and the data URLs | refactor | ~2–3k of 5.9k lines touched |
| Develop/lens/dust shader GLSL → WGSL + wgpu callback | port | ~400 lines |
| Video player (decode → texture, audio, seek, the 14 keys) | new | the largest risk; weeks |
| Accessibility back to the A2/F level | new | weeks |
| UI test rewrite (kittest + a few real-input OS checks) | rewrite | 1,600 lines |
| Packaging and plugins (single-instance, deep-link, autostart, decorum) | replace | days–weeks |

**Overall: about 3–5 engineer-months to parity.** Roughly a third of that disappears if the moves in §7 are made first, because the logic port and the glue refactor are done, and about half of the UI test becomes core tests that carry over.

## 7. What to build now ("stay agile"), ranked by value and cost

Principle (owner direction): **Rust is the single source of truth. TypeScript holds presentation only, and whatever TS still needs (types, tables, shaders) is generated from Rust and checked.**

### Options per kind of thing

| Kind | Options | Recommendation |
|---|---|---|
| Types and commands | tauri-specta (have) | Keep; it stays the single contract. |
| Data tables: keymap, scopes, filters (ids, labels, predicates by name), verdict reasons and chip text, colour labels, settings schema and form metadata, shortcuts page | (a) hand-kept TS (today); (b) **Rust `const`/`static` tables with `serde` + `specta::Type`, written as `export const X = … as const` by `cargo xtask gen`**; (c) fetched at runtime by command | **(b).** Zero runtime cost, typed, the same table feeds the Mac and Windows menus (accelerators), `site/shortcuts.html` and a future egui. (c) only for user-variable data. |
| Coarse domain logic that already needs Rust data (import totals and blocked sentence, tickable, exact-selection rule, openPath resolution, export destination, taste trimming, suggested-reject rule, the day's visible list given filter + marks + cull) | (a) leave in TS; (b) **Rust function in the library/app-core, exposed as a command** | **(b).** IPC cost is ~0.1–2 ms per invoke plus JSON for a few thousand shots; fine for discrete actions (tick, filter change). The results are then correct by construction and tested in Rust. |
| Pure, per-keystroke UI logic (selection reducer, undo stacks, mark rules, key matching, burst collapse) | (a) Rust behind commands: simplest single source, but every arrow key becomes async IPC, forcing optimistic mirrors (today's `marks.settle` machinery) and adding latency jitter; (b) **compile app-core to WASM** and call it synchronously from Svelte: one implementation in both shells, no IPC; costs a wasm-bindgen/tsify toolchain, ~100–300 KB, a second state instance in the webview and a "version counter" bridge to Svelte reactivity; (c) generate TS: not realistic for logic (no maintained Rust→TS transpiler); (d) **keep TS for now, pinned by golden vectors generated from the Rust implementation** | **Now: (d), then (b) when the egui work starts or when parity upkeep hurts.** Write the reducer in Rust app-core first (tests there). A Rust test emits `vectors/*.json` (inputs → expected states), and a node script, like `keys-test.mjs`, runs the TS twin against them in `check`. That gives a single source of *behaviour* with no toolchain change. Selection's `rowNeighbour` stays UI-side (layout geometry), as a function the core takes as a parameter. |
| Shaders | (a) GLSL in TS + Rust CPU (today, 3 copies); (b) **WGSL source in the library, naga → GLSL ES 300 at `cargo xtask gen`** into `lib/generated/develop.glsl.ts`; (c) render in Rust and ship pixels (`develop_preview` exists, but CPU + JPEG + base64 per slider move is tens of ms: too slow for live sliders); (d) wgpu everywhere, including headless exports | **(b) now.** naga's GLSL backend targets ES 300 and is used this way by Vello's WebGL backend. It is "secondary" support and emits uniform blocks, so `gldevelop.ts`'s uniform code changes once to a std140 UBO. Keep the Rust CPU path for exports (deterministic, no GPU needed) and **put `glparity` in `check`** (it is manual today) so CPU and GPU stay pinned. (d) later, under egui, when the WGSL is already there. |

### How `check` keeps generated TS in sync

The same pattern as `bindings.ts` and the CLI docs, plus .gitattributes from RUSTQ:

1. `cargo xtask gen` writes every generated file from Rust:
   - `bindings.ts`;
   - `lib/generated/tables.ts` (keymap, filters, reasons, settings form);
   - `lib/generated/develop.glsl.ts` (naga);
   - `lib/generated/vectors/*.json` (golden behaviour vectors);
   - `app/src/keymap.json` or a Rust `include!` for menus;
   - `site/shortcuts.html`.
2. A test per generator regenerates into memory and diffs against the committed file. `check` and CI fail on any difference, with "run `cargo xtask gen`" in the message.
3. `check` runs the consumers:
   - `svelte-check` (types);
   - `keys-test.mjs` plus a new `vectors-test.mjs` (the TS logic against the Rust vectors);
   - naga validation of the WGSL (it fails at gen time if invalid);
   - a WebGL compile of the generated GLSL;
   - `glparity` (CPU vs GPU pixels).
4. A merge driver for generated files (RUSTQ "Generated files" row): take either side, then regenerate after the merge.

### The moves, ranked

| # | Move | Value | Cost | What changes | Helps today? |
|---|---|---|---|---|---|
| **M1** | **Keymap and other data tables in Rust, generated to TS** (`SHORTCUTS`/`SCOPES`, filters, verdict reasons, label names, settings form metadata) | High: removes the menu↔table drift that exists *now* (`platform/macos.rs` accelerators are hand-written; ADR 0011's `keymap.json` was never built); the table is reusable by egui and `muda` | Low: 2–4 days. Move the data; keep `matches` in TS for now (DOM events), with key-matching vectors | `lib/keys.ts` loses its table (imports generated); `xtask shortcuts` reads Rust; Mac and Windows menus built from the table | Yes: menu parity Mac/Windows, fewer merge conflicts (RUSTQ settings row), one place for copy |
| **M2** | **`app-core` crate: `Context` (settings, caches, job registry) + `EventSink` trait + core functions; `app/src` becomes macro-generated thin wrappers** | Very high: the prerequisite for any second shell, and for behaviour tests without UI | Medium: 1–2 weeks, incremental per module. Same work as RUSTQ items 3 (no globals) and 8 (crate split) and the per-module command lists | The statics (`POOL_QUEUE`, `RUNS`, `FACE_PASSES`, `TAGGER`, `INDEXING/AGAIN`, `DEV_CACHE`, `TEXT`, `MEDIA`, `CLIP_FAILS`, people/sync flags) move into `Context`. A generic `Job` (singleton + run-again + cancel + progress) replaces the 6 hand-rolled copies. `serial_writes` becomes a core per-file write queue. Events are a typed enum through `EventSink` (Tauri impl = today's `XEvent.emit`; test impl records; egui impl = channel + `request_repaint`). | Yes: parallel-safe tests (CLAUDE.md flaky-test rule), fewer `main.rs` merge conflicts, clearer ownership |
| **M3** | **Move domain logic out of TS and Tauri glue into Rust** | High: correctness by construction plus Rust tests | Medium: ~1 week | `browse::import_summary(preview, ticks, settings) -> {totals, blocked: Option<String>, exact}`; `browse::visible(day, cull, marks, filter, bursts, dust, people) -> sections`; `cull::suggested_reject` as a field on `CullDto`; `ml::trim_picks` (out of `cull_day`); `exports::dest_for(photo)` (out of `export_photos`); `open_target(path) -> {stream, day, index}`. TS keeps calling commands; DayView and state.svelte.ts shrink | Yes: Windows/Mac parity, rules tested in `cargo test`, the review's import bugs (R1–R4 class) testable without the UI |
| **M4** | **One shader source**: `src/develop/develop.wgsl` (+ lens, spots) → naga → generated GLSL ES 300; `glparity` in `check` | Medium-high: removes the "change both" rule's GLSL half; the WGSL is egui/wgpu-ready (and close to LightCraft's world) | Medium: 3–6 days (port GLSL to WGSL, UBO binding in `gldevelop.ts`, a headless WebGL check in CI) | `gldevelop.ts`/`glens.ts`/`gldust.ts` keep only texture and uniform plumbing; maths lives in WGSL + Rust CPU | Yes: unblocks deferred items that "need the same filter in both develop implementations" (output sharpening, plan Deferred list) at lower cost |
| **M5** | **Behaviour tests against app-core + golden vectors for the TS logic that remains** (selection reducer, undo, mark rules, key matching) | High: about half the UI steps become ms-fast core tests that survive a swap; vectors keep TS honest until it moves (or moves to WASM) | Medium: ~1 week to stand up and port 10–20 behaviour steps | Rust `SelectionState`/`Undo`/mark rules in app-core; `xtask gen` writes vectors; `vectors-test.mjs` in `check`; UI steps keep only real-input, focus and visual checks | Yes: faster CI, fewer runs needing the owner's Mac or Windows PC |
| M6 | **Transport-neutral media APIs**: thumbnails as `thumbs::request(path, w, lane) -> bytes/handle` (the URI handler becomes an adapter); data-URL images replaced by the same; the media server's policy (`CLIP_FAILS`/`PIPE_FAILS`, live stream lifecycle) moved into a core `video::Player` service | Medium | Low-medium | `thumbs.rs` and `media.rs` keep only HTTP/URI framing | Some: testable demotion policy; smaller payloads than base64 |
| M7 | **Keep the UI test's step list shell-neutral**: per-area step files (RUSTQ), and a small `Driver` trait (`click(target)`, `press`, `read(target)`) whose targets are semantic names (`"grid.tile[3]"`, `"settings.title"`) mapped to CSS today and AccessKit roles/labels under kittest | Medium | Low-medium | e2e helpers gain a semantic layer; selectors live in one map | Yes: less brittle selectors, a11y names become test hooks (encourages good labels) |
| M8 | **WASM build of app-core for the webview** (selection, filters, undo, key matching run in-process, synchronously) | Medium now, high when the egui work starts (one implementation, both shells) | Medium-high (toolchain, reactivity bridge, two state instances) | Replaces the golden-vector twins with the real Rust code | Marginal today; do it when the twins become a maintenance cost |
| M9 | **Video behind a trait** (`Player`: open, play, seek, frame-step, rate, volume, a texture or URL output) with today's HTML/MSE as one impl | Medium (de-risks the biggest egui gap) | Medium | Player keys and state in core; the Svelte player renders it | Little |

**Order:** M1 → M2 (with RUSTQ items 3 and 8 and the per-module command lists) → M3 → M5 → M4 → M6/M7 as touched → M8/M9 only when egui is actually on the roadmap.

**What to move first in TS → Rust:**

1. The keymap table (M1);
2. the import summary/blocked/exact rules and the suggested-reject rule (M3: most bug-prone, already need Rust data);
3. the day's visible-list pipeline (filters, bursts, sections);
4. the selection, undo and mark rules as an app-core reducer with vectors (M5);
5. key matching last (it is DOM-event-shaped; keep `keys-test.mjs` and add vectors).

## 8. Interaction with the RUST quality stream (`docs/plans/2026-11-ui-fixes.md`, "Rust quality", stream RUSTQ)

RUSTQ already plans most of what swappability needs. Aim it:

- **"No hidden global state … context passed in" (item 3)** *is* M2. Name the context `app_core::Context` and put the event sink and the job registry in it.
- **"Per-module `macro_rules!` command lists" (App commands row)**: generate the `#[tauri::command]` wrappers from app-core functions with the same macro, so app-core never depends on Tauri.
- **"Generic `Hook<F>` and `JsonStore<T>`, then remove the globals"**: the `xmp::on_failed`/`on_held` hooks become `EventSink` events (`LightroomFailed`, `LightroomHeld`) rather than process-wide setters.
- **Crate split (item 8)**: add `app-core` (depends on `siftshot` sub-crates, not on Tauri) beside the media/ml/xmp/sync/people seams. Heavy dependencies behind features help an egui binary too.
- **"Settings: field + default + form + bindings type in four places"** is M1's settings-form table, generated to TS.
- **Generated files merge driver** covers the new generated tables, GLSL and vectors.
- **Errors (`thiserror` in the library, `anyhow` at the edge)**: app-core is "the edge" for the shells. Give it a typed `CoreError` so egui and Tauri map it the same way (today every command returns `Res<T> = Result<T, String>`).
- **`tracing`** helps both shells and the kittest runs.
- **Conflict note:** the plan's file ownership streams (A1/A2/G own `state.svelte.ts`, `keys.ts`, Loupe) would collide with M1/M3. Schedule M1/M3 as a RUSTQ-adjacent stream that owns those files for its duration, after the open UI waves merge.

## 9. Things that argue against egui, or for waiting

1. **Video**: today the webview plays most codecs natively (including Sony 10-bit 4:2:2 HEVC on the Mac) and MSE covers the rest. egui means writing a player per OS.
2. **Accessibility and WCAG work already done** (listbox grid, roving tabindex, live regions, axe in tests): AccessKit can express it, but it is rebuild work with no linter.
3. **Text, IME and typography**: better in egui 0.35, still behind a browser for CJK composition, BiDi and rich layout (names, IPTC, search).
4. **Look and feel and iteration speed**: CSS plus Vite HMR against a recompile (hot-patching is experimental). The marketing site and shortcuts page share the web stack today.
5. **Re-proving behaviour**: 47 UI steps and the review fixes (R1–R21) were proven in the web UI. A rewrite re-opens them unless M5 moves them to core tests first.

For egui, conversely: one wgpu pipeline (no GLSL/CPU drift), no IPC or optimistic-mirror complexity, no WebKit vs WebView2 divergence (R13-type bugs), smaller memory than a webview, headless kittest UI tests on every OS, and LightCraft's wgpu editor modules.

**Recommendation:** don't switch now. Do M1–M5 (about 4–6 weeks, all of which pay off in the Tauri app), then reassess. At that point an egui shell is "views + video + a11y" against an app-core that already exists and is tested.

## Sources

- Repo files cited inline (`app/frontend/src/lib/*.ts`, `views/DayView.svelte`, `app/src/*.rs`, `app/src/platform/macos.rs`, `e2e/tests/ui.rs`, `docs/adr/0009–0011`, `docs/plans/2026-11-ui-fixes.md`).
- egui 0.35.0 release notes (IME overhaul, `egui_inspection`/`egui_mcp`): https://newreleases.io/project/github/emilk/egui/release/0.35.0
- egui accessibility doc: https://raw.githubusercontent.com/emilk/egui/main/docs/accessibility.md
- egui_kittest docs: https://docs.rs/egui_kittest
- naga (GLSL ES 300+ backend, secondary support): https://docs.rs/crate/naga/30.0.2 and https://docs.rs/crate/naga/29.0.2/source/src/back/glsl/mod.rs
- Vello compiling WGSL→GLSL ES 300 with naga for WebGL: https://docs.rs/crate/vello_sparse_shaders/0.0.8/source/src/compile.rs
- LightCraft repo metadata (`gh repo view storytold/lightcraft`): pure-Rust non-destructive editor, Rust + ~145 KB WGSL.
- Not verified by search (from general knowledge): egui video playback options, `muda`/`tray-icon` for native menus, `subsecond` hot-patching with egui.

## Addendum (owner review, 2026-11-28): third-party components

Per ADR 0001/0003 (prefer latest, download components at install with checksums, degrade gracefully):
- **Video** is solved by a downloaded component: libmpv (or ffmpeg) fetched at latest by the installer, frames
  rendered into an egui/wgpu texture through libmpv's render API; AVFoundation / Media Foundation as fallback.
  Downloading (not bundling) also keeps LGPL compliance simple. Moves from "against egui" to "component".
- **Accessibility** is not solved by a download: AccessKit is already egui's; the cost is per-widget roles, names,
  states and focus order that HTML gives a webview for free.
- **IME / RTL** is OS input via winit; it improves with egui/winit releases (picked up by "prefer latest"), not a component.
- **Iteration speed** is developer-only: `subsecond` / `hot-lib-reloader` hot patching and the crate split reduce it.
Net: the remaining real cost of an egui shell is accessibility, then IME for some languages.
