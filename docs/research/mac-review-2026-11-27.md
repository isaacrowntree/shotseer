# Mac review, 2026-11-27 (5 lenses)

A macOS-native pass over the app, after the Windows-centric [UI review](ui-review-2026-11-26.md). Lenses: (1) HIG and
current macOS conventions, (2) Lightroom Classic on the Mac, (3) cards, volumes, privacy and install, (4) Windows ⇄ Mac
parity, (5) Apple Silicon. Duplicates merged; each item names its lens(es) and the plan stream it fits
([plan](../plans/2026-11-ui-fixes.md): A1, A2, B1, B2, C1, C2, D, E, F, G, H, H2), or **MAC** for the new stream proposed
at the end.

**How this was checked.** Code at main `32d2b51`. The installed build (`/Applications/Shotseer.app`, **0.1.5**, older
than main) was run once as a test instance (`SHOTSEER_TEST_INSTANCE=1`, `SHOTSEER_CONFIG` and `SHOTSEER_CARD_ROOTS` on an
empty scratch library), its window and menu bar captured with `screencapture`, and its menus read through the
Accessibility API (System Events). `codesign`, `spctl`, `plutil` and `tmutil` were run on the installed bundle. No card, camera, real
library or Lightroom catalog was touched. Items marked *(seen)* were seen in 0.1.5 and the code on main still has them;
everything else is from the code, so confirm while fixing. The UI tests can't run on a Mac, so none of this is covered
by them.

## 1. Bugs and parity gaps

Ordered by harm. "Seen" = observed in the running 0.1.5.

| # | Problem | Where | Fix | Lens | Stream |
|---|---|---|---|---|---|
| M1 | **Gatekeeper rejects the app** *(seen: `spctl -a` → "rejected")*. Signed with an *Apple Development* certificate (meant for the developer's own devices), no hardened runtime (`flags=0x0`), no secure timestamp, not notarised, DMG unsigned. Since macOS 15 a Control-click → Open no longer gets past this: every new user has to go to System Settings › Privacy & Security › Open Anyway. `codesign --deep` is deprecated for signing. | `xtask/src/main.rs` (`package` on macOS, `codesign --force --deep --sign`) | *Developer ID Application* certificate; sign inside-out (shotseer-cli, UpdateMac, then the app) with `--options runtime --timestamp` and a minimal entitlements file (none may be needed: MLX/Metal, child ffmpeg and WebKit's own JIT work under the hardened runtime; test); `notarytool submit --wait` + `stapler staple` on the app and the DMG; sign the DMG. Velopack's `vpk pack` takes `--notaryProfile`. Without the paid Developer Program none of this is possible: say so on the download page ("Open Anyway" steps with a screenshot). | 3, 4 | MAC |
| M2 | **A second, in-window menu bar on the Mac** *(seen)*: `File View Help` sit beside the traffic lights, under a real menu bar that already has them all. Its File menu ends with "Close window **Alt+F4**". No Mac app does this. | `components/Titlebar.svelte` (`{#if platform !== "linux"}` renders `.menus` on the Mac too) | On the Mac render only the drag region (and later a toolbar); menus live in the menu bar. The Windows-only items it holds (Old imports…, Hide side panels) go into the Mac menus (M9). | 1, 4 | G |
| M3 | **⌘Q, logout or restart during an import ends the copy at once.** Only the menu bar icon's Quit runs `quit_after_import` (cancel + up to 10 s to finish the file); the app menu's predefined Quit (and ⌘Q, Dock › Quit, logout) go straight to exit: the run loop only handles `Reopen` and `Opened`. Windows has no equivalent path (closing hides the window). | `app/src/main.rs` `.run(…)`, `app/src/platform/macos.rs` (`.quit()`) | Handle `RunEvent::ExitRequested { api, .. }`: while an import, merge or sync runs, `api.prevent_exit()`, ask "Stop the import and quit?" and then `quit_after_import`. UI test (manual on Mac): ⌘Q mid-import leaves no hidden temp file and a correct ledger. | 1, 3 | B1 (named hunk in main.rs) |
| M4 | **"Main Library & Travel…" shows as "Main Library  Travel…"** *(seen in File)*: muda reads `&` as a mnemonic marker and drops it (on Windows the tray item gets an underlined T instead). | `platform/macos.rs` (`sync` item), `app/src/tray.rs` (`tray-sync`) | `&&`, or reword ("Main Library and Travel…"). A test that no menu label contains a single `&`. | 1 | G |
| M5 | **Failed eject tells Mac users it's "safe to pull out".** On macOS pulling a mounted card gives "Disk Not Ejected Properly" and can leave the exFAT volume dirty (the camera or the next Mac offers to repair it). Finder and Spotlight write `.fseventsd`/`.Spotlight-V100` to a mounted card; `mds` indexing a fresh card is the usual reason `diskutil eject` fails, followed by Photos/Image Capture and Lightroom. | `app/src/import.rs` (`eject_note`), `platform/macos.rs` `eject_volume` (`diskutil eject`, exit code only) | Mac text: "macOS couldn't eject the card because *Spotlight* is using it. Everything is copied and verified. Eject it in Finder before you take it out." Name the dissenting app: eject with DiskArbitration (`DADiskEject`; the callback's dissent has the status, and `diskutil` prints "dissented by PID n") and map the PID to its name. Retry after 2–3 s for `mds`. | 3 | B1 |
| M6 | **HEIF photos (Sony `.HIF`, iPhone `.HEIC`) get no thumbnail or preview** (from code; both platforms). `media.rs` puts `hif/heif/heic` in `JPEG_EXT`, and `preview::decode` reads every `Kind::Jpeg` with `jpeg_decoder`, which can't read HEVC-coded HEIF. Sony A7 V users who shoot HEIF instead of JPEG see blank tiles, and culling, AI and develop skip those photos. | `src/media.rs:33`, `src/preview.rs` (`Kind::Jpeg` arm) | macOS: decode HEIF with ImageIO (`CGImageSourceCreateThumbnailAtIndex`, which also handles 10-bit HIF with hardware HEVC decode). Windows: WIC (needs the HEIF + HEVC Video Extensions) or libheif. A testkit HIF in the import e2e. Confirm first with a real HIF. | 4, 5 | MAC (+ H for Windows) |
| M7 | **No face checks on the Mac** ("Eyes closed", "Soft face", face-weighted suggestions): the component isn't offered (ADR 0006). The biggest culling gap between the platforms. | `src/components.rs` (macOS returns before the faces component), `src/faces/mod.rs` (`Engine::Onnx` only) | Two steps. (a) Parity now: offer the same YuNet + MediaPipe models on ONNX Runtime for macOS arm64 (CPU; `SHOTSEER_EP=onnx` already proves ORT loads on the Mac). Results then match Windows on the same photos. (b) Then an `Engine::Vision` variant (§3) where it measures better. | 4, 5 | MAC |
| M8 | **Edit ▸ Undo / Redo don't undo flags, ratings or edits.** They are predefined items that send `undo:` to the WKWebView's own undo manager (text fields only); the app's undo is JS (`keys.ts` `undo`). The ⌘Z key probably works only because the page sees the keydown before the menu (verify). Clicking the menu item does nothing, and there is no Redo anywhere (D4 adds ⇧⌘Z). | `platform/macos.rs` (`.undo().redo()`), `lib/undo.ts` | Custom Undo/Redo items (ids `undo`/`redo`, ⌘Z/⇧⌘Z) that emit `MenuEvent` unless a text field has focus (then `document.execCommand("undo")`); label them "Undo Pick" / "Redo Rating" from the undo stack top (send `set_enabled`/`set_text` from the UI). | 1, 2 | A2 (keys) + G (menu) |
| M9 | **Mac menus are thin and hard-coded.** No Photo menu (flag, rate, label, Show in Finder, Open With, Export: the Lightroom Mac habit); no Show/Hide Sidebar (⌃⌘S is the macOS 26 standard), Inspector, Filmstrip, Grid/Loupe/Develop in View; Go has only Back/Forward (no Previous/Next Day, Library, Import); accelerators are typed in `macos.rs`, not taken from `keys.ts` (D5). ⇧⌘S for Sync is macOS's "Save As/Duplicate" and Lightroom's "Save Metadata" is ⌘S (M24). | `platform/macos.rs` `mac_menu` | Generate menus from `app/src/keymap.json` (D5) with a Photo menu; add Sidebar/Inspector/Filmstrip toggles; Go menu; move Sync off ⇧⌘S (no key, or ⌥⌘S). The xtask test that accelerators match the table covers both platforms. | 1, 2 | G |
| M10 | **Card label is a mount path on the Mac**: `card_info` prints `Sony card /Volumes/Untitled` where Windows prints `S:`. Most cards are "Untitled" or "NO NAME", so two cards read the same. | `src/browse.rs` `card_info` | Mac: `Sony card (Untitled)`; with two of the same name add the capacity ("Sony card (Untitled, 128 GB)"), as Finder's sidebar distinguishes them. Matches D10's "Sony card (S:)". | 1, 4 | B2 |
| M11 | **Windows words on the Mac**: first-run text "Shotseer waits in the tray"; "Open folder" (DayView, LibraryView, Inspector, import toast) and "Show in folder" (Loupe), not "Show in Finder"; tooltip "waiting for a camera card" is the tray's. | `SettingsSheet.svelte:35`, `views/*.svelte`, `Loupe.svelte:331`, `state.svelte.ts:396` | D10 vocabulary per platform: "menu bar" / "tray", "Show in Finder" / "Show in File Explorer". `Show in folder` should also reveal the **RAW**, not `shot.thumb` (which may be the JPEG twin). | 1 | G |
| M12 | **The sidebar vibrancy is configured but does nothing**: `tauri.macos.conf.json` asks for the `sidebar` window effect, but the window isn't transparent, `macOSPrivateApi` is off and `body` paints an opaque `--bg` (only `:root.windows` goes transparent for Mica). *(seen: flat grey sidebar)* | `app/tauri.macos.conf.json`, `styles/global.css` | Either do it properly (`transparent: true` + `macOSPrivateApi: true`, `:root.mac body` transparent, sidebar background `transparent`, content area opaque) or drop the effect. Respect Reduce Transparency (`prefers-reduced-transparency`). | 1, 4 | F |
| M13 | **Open at login uses a LaunchAgent plist** (`tauri-plugin-autostart`, `MacosLauncher::LaunchAgent`): macOS 13+ shows a "Background Items Added" notice attributed to the binary, lists it under *Allow in the Background* not *Open at Login*, and the plist outlives the app (dragging Shotseer to the Trash leaves a launchd job that fails at every login). | `app/src/main.rs` (autostart plugin), `settings.rs` `set_autostart` | `SMAppService.mainApp` register/unregister (macOS 13+; via `objc2-service-management`): listed in Login Items under "Shotseer", removed with the app, and the user can switch it off in System Settings (read its status back, don't cache). Pass "hidden" by checking `SMAppService` launch or keep `--hidden` via a launch-at-login flag in settings. | 3 | MAC |
| M14 | **Started hidden at login, Shotseer still sits in the Dock and ⌘Tab with no window.** The window is hidden but the activation policy stays *Regular*. A menu-bar-resident app is expected to vanish from the Dock until its window opens. | `app/src/main.rs` (`start_hidden`), `tray.rs` `show_main`, `on_window_event` | `app.set_activation_policy(Accessory)` while no window is visible, `Regular` in `show_main` (and back to Accessory when the window is closed). Keeps Dock reopen working while shown. | 1, 3 | MAC |
| M15 | **Photos / Image Capture open on top of Shotseer when a card goes in**, and nothing tells the user how to stop it. Every Mac photographer hits this on day one. | — (first-run, import view) | A one-time tip on the first card: "Photos opened too? In Photos' import pane untick *Open Photos for this device*; or in Image Capture set *Connecting this camera opens* to *No application* (or Shotseer)." Optionally a "Stop Photos opening" button that runs `defaults -currentHost write com.apple.ImageCapture disableHotPlug -bool YES` after consent (affects every app, reports say it needs a re-login; reversible with NO). [1][2] | 3 | B2 |
| M16 | **Privacy prompts arrive unexplained, sometimes from a hidden app.** The card watcher reads `/Volumes/*/DCIM` every 2 s, so the *Removable Volumes* prompt fires the first time any card is in, even at login with the window hidden; a NAS library triggers *Network Volumes*; a library in Documents/Desktop triggers those. Info.plist has no `NSRemovableVolumesUsageDescription`, `NSNetworkVolumesUsageDescription`, `NSDocumentsFolderUsageDescription`, `NSDesktopFolderUsageDescription`. A "Don't Allow" is never detected: the card just never appears. With an ad-hoc or changed signature the prompts come back after every update (CLAUDE.md). | `app/Info.plist`, `src/card.rs` (`mac_volumes`, `has_camera_dcim`), `tray.rs` watcher | Usage strings in Shotseer's words; bring the window forward before the first card read when hidden; detect `EPERM` on a mounted volume and show "Shotseer isn't allowed to read cards: System Settings › Privacy & Security › Files & Folders › Shotseer › Removable Volumes" with an *Open System Settings* button (`x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders`). M1's stable Developer ID signature keeps the grants. | 3 | MAC |
| M17 | **USB tethering grabs every camera-class device, iPhones included, without asking.** `did_add_device` opens a session on each `ICCameraDevice` (iPhone/iPad appear as one), never calls `ICDeviceBrowser.requestContentsAuthorization` (macOS 10.15+; developer reports tie camera file access to it), and while open it can keep Lightroom's tether, Capture One or Photos from the camera. | `src/tether/usb/macos.rs` | Request contents authorization before `start()` and report a denial in the D6 status ("Not allowed to read the camera"); skip Apple devices (`productKind`/vendor); a "Release camera" when tethering is switched off (C2 has it). Verify with a real body (ROADMAP). [3] | 3, 4 | C2 |
| M18 | **Re-downloadable components are in Time Machine** *(seen: `tmutil isexcluded` → Included for `~/Library/Application Support/shotseer/components`)*: ffmpeg plus 374 MB of SigLIP weights (and models) in every backup. Thumbnails and the cull cache are in `~/Library/Caches` (excluded already). | `src/components.rs` (data dir), `src/ml/mod.rs` (models) | Set `NSURLIsExcludedFromBackupKey` (sticky, no admin; `tmutil addexclusion` without `-p` does the same) on `components/` and `models/` after install. | 3 | MAC |
| M19 | **Nothing is cleaned up when the app is deleted** (Windows' uninstall hook removes menus, PATH, links). Left behind: the LaunchAgent (M13), `/usr/local/bin/shotseer`, `~/Library/Application Support/shotseer`, `~/Library/Caches/shotseer`, `~/Library/WebKit/io.github.shotseer`. | `app/src/update.rs` `velopack_hooks` (no-ops on Mac) | SMAppService (M13) removes itself; "Uninstall Command Line Tool…" next to Install; a support page listing the folders (and `shotseer uninstall --purge` in the CLI if wanted). | 3, 4 | MAC |
| M20 | **Finder integration is far behind Explorer's.** Windows: right-click *Open in Shotseer* on photos/clips, *Open folder in Shotseer* on folders and folder backgrounds, plus an Open-with entry. Mac: only *Open With ▸ Shotseer* (Alternate) for files; Finder doesn't offer Open With for folders, so folders can only be dragged onto the Dock icon. | `app/Info.plist`, `platform/windows.rs` `register_explorer_menu` | An `NSServices` entry ("Open in Shotseer", accepting `public.folder`, `public.image`, `public.movie`), which Finder shows under right-click › Quick Actions/Services, and a services provider (objc2 `NSApp.setServicesProvider`) that calls `request_open`. Or a bundled Quick Action workflow. | 1, 4 | MAC |
| M21 | **Help menu is empty in 0.1.5** *(seen: 0 items, so no menu search either)*; main adds one item (Keyboard Shortcuts). | `platform/macos.rs` | Help: *Shotseer Help* (site), *Keyboard Shortcuts* ⌘/, *What's New*, *Report a Problem…*, *Show Logs in Finder*. The Help menu search then also finds every menu item. | 1 | G |
| M22 | **Menu details off the HIG** *(seen)*: View's item reads "Toggle Full Screen" (HIG: Enter Full Screen ⌃⌘F, AppKit then flips it to Exit); Close Window appears in both File and Window; the in-app F (full screen) uses a native Space, whose animation is slow for Lightroom's instant F preview. | `platform/macos.rs`, `App.svelte` `toggleFullscreen` | Label "Enter Full Screen"; Close only in File; consider `set_simple_fullscreen` for F (instant, no new Space) and keep ⌃⌘F for the real full screen. | 1, 2 | G |
| M23 | **"mod" means Ctrl *or* ⌘ on the Mac**: `keys.ts` `matches` takes `ctrlKey \|\| metaKey`, so ⌃Z undoes and ⌃↑ flags; D1's "Ctrl/⌘-click toggles" collides with Ctrl-click = secondary click, which every Mac user knows as the context menu (and WebKit sends `contextmenu`, not `click`). | `lib/keys.ts` `matches`, D1/ADR 0010 | On the Mac `mod` = `metaKey` only; ⌘-click toggles, Ctrl-click opens the context menu. Put the rule in ADR 0010/0011. | 1, 2 | A2 |
| M24 | **Lightroom Mac keys missing or taken**: ⌘S (Save Metadata to Files) does nothing (ROADMAP wants "refresh sidecars" in the app); ⌘R (Show in Finder) is unbound; ⌥⌘E / ⌘E (Edit in other app / Photoshop) has no counterpart; ⌘D (Select None) and ⇧⌘R (Develop: Reset) are unbound. ⌘[ / ⌘] are *Rotate Left/Right* in Lightroom but Back/Forward here (Finder/Safari habit). | `lib/keys.ts`, ADR 0011 | ⌘S = write XMP sidecars for the selection (or day); ⌘R = Show in Finder (Ctrl+R / "Show in File Explorer" on Windows); ⌘D select none (A2 selection); ⇧⌘R reset (D). List ⌘[ ⌘] as a departure in ADR 0011 (no rotate-90 exists yet; if one is added, put it on ⌘[ ⌘] and move Back/Forward to ⌥⌘← / ⌥⌘→). Edit-in: M25. | 2 | A2 (+D, G) |
| M25 | **No "Edit in" round trip** (Lightroom: ⌘E Photoshop, ⌥⌘E other app; Windows shares the gap). | — | *Open With ▸* in the Photo menu and the tile context menu (apps from LaunchServices for the file's type: Photoshop, Affinity, Pixelmator, Preview); remember the last as ⌥⌘E. Round trip: the day view picks up `DSC0001-Edit.tif/.psd` beside the original (watch the folder) and stacks it with the original. | 2, 4 | G |
| M26 | **No Mac UI test.** `cargo xtask e2e` drives WebView2 over WebDriver; WKWebView has no WebDriver for Tauri, so every Mac regression (M2–M4, M8, M21, M22 were all visible in a minute) waits for a manual Wave 5. | `e2e/`, `xtask` | A Mac smoke test: launch as a test instance on a scratch config, read the menu bar through the Accessibility API (as this review did with `osascript`), check labels/accelerators against `keymap.json`, press menu items, `screencapture -l` the window for a screenshot diff. Runs on the build Mac via `cargo xtask mac`. | 4 | MAC (with T) |
| M27 | **Intel Macs can't run it** (arm64-only binary, MLX), and nothing says so before download. macOS 14 minimum. | `tauri.macos.conf.json`, site | State "Apple silicon, macOS 14 or later" on the download page and DMG name (`Shotseer-0.2.0-arm64.dmg`); `LSArchitecturePriority = [arm64]`. Decide (ADR) whether Intel is out for good. | 3 | MAC |
| M28 | **Settings is an in-window modal sheet with Save/Cancel** *(seen)*; Mac apps open a separate Settings window (⌘,) whose changes apply immediately, with toolbar tabs (General, Import, Lightroom, Tethering, Sync, Updates). Windows 11 apps also apply at once. | `components/SettingsSheet.svelte` | Apply on change on both platforms (undoable toast for destructive ones). On the Mac, Settings as its own small window (a second `WebviewWindow` with a `#settings` route) is the native shape; lower priority than the rest. | 1 | MAC (later) |
| M29 | **No Dock menu** (Windows' tray menu has Import, Sync, Updates, Settings; the Mac menu bar icon deliberately has only Open/cards/Quit). | `app/src/main.rs` | `applicationDockMenu:` with the inserted cards ("Import from Sony card (Untitled)…") and Import…; needs an objc2 delegate method on Tao's app delegate. | 1, 4 | MAC (later) |
| M30 | **Window size and position aren't remembered** (both platforms). Mac apps reopen where they were, on the same display. | `app/src/main.rs` | `tauri-plugin-window-state` (size, position, maximised/full screen), validated against the current displays. | 1 | G |
| M31 | **No context menus anywhere** (G adds tile menus), and WKWebView's own right-click menu shows wherever the app doesn't handle it (verify what appears in a release build: Reload / Look Up / Copy on text). | `components/*` | G's `ContextMenu.svelte`, with Mac items: Show in Finder, Open With ▸, Share ▸, Quick Look, Copy (the file), Set Flag/Rating/Label; `preventDefault` on `contextmenu` everywhere else except text fields. Use native menus (`tauri::menu::Menu::popup`) on the Mac so they look and behave like the system's. | 1 | G |
| M32 | **UI font stack starts with Segoe UI** on every platform; on a Mac with Segoe UI installed (some Microsoft installs add it) the app renders in it. | `styles/global.css` `--font-ui` | `:root.mac { --font-ui: -apple-system, system-ui, sans-serif; --font-mono: ui-monospace, "SF Mono", monospace }`. | 1 | F |

## 2. Mac-native improvements

**HIG and today's macOS (lens 1)**
- **Title bar → unified toolbar** (G/F): with M2 fixed, the 40 px bar holds the traffic lights and a drag region. Put the
  view title, Back/Forward and the search field in it (as Finder, Photos, Lightroom's Mac chrome do), and make the bar
  52 px (the macOS 26 toolbar height) so the traffic lights sit centred; tune `set_traffic_lights_inset(14, 20)` to it.
- **Sidebar look** (F): macOS sidebars use sentence-case 11 px bold grey headers, not tracked capitals; rows with a rounded
  accent-tinted selection; the folder name, never the path *(seen: full `/private/tmp/…` path under Photos)*. Lightroom's
  capitals can stay on Windows if wanted. Show/Hide with ⌃⌘S.
- **Gestures in the loupe** (E): trackpad pinch zoom and two-finger double-tap smart zoom (WebKit `gesturestart/
  gesturechange` events, not `ctrl+wheel` as in Chromium), two-finger swipe left/right for previous/next photo (horizontal
  wheel with momentum), Force Click for Quick Look. Zoom.svelte has no gesture handling today.
- **Drag and drop** (G): drag tiles out to Finder, Mail, Messages or Photoshop (`tauri-plugin-drag` or a native
  `NSDraggingSource`; tiles are `draggable="false"` today); drop folders or files on the window and on the Dock icon
  (the Dock part works through `CFBundleDocumentTypes` → `Opened`; confirm).
- **Share** (D): after an export, *Share ▸* (AirDrop to a phone, Messages, Mail) through `NSSharingServicePicker`; Windows
  has the Share UI too (`DataTransferManager`), so both.
- **Dock tile** (B2): progress during an import (Tauri `set_progress_bar`, which drives the taskbar on Windows and the
  Dock tile on the Mac) and a badge with the number of cards waiting; D8's `request_user_attention` bounces once at the end.
- **Menu bar extra** (B2/C2): one status line at the top of its menu ("Importing 412 of 2,000…", "Receiving from
  ILCE-7M5 · 38 shots") and *Eject* for each card.
- **Accessibility** (F): test with VoiceOver and with *Keyboard navigation* both off (WebKit's default: Tab reaches text
  fields and lists only, ⌥Tab everything) and on; the roving-tabindex grid must work in both. Honour
  `prefers-contrast: more` and `prefers-reduced-transparency` (macOS Increase Contrast / Reduce Transparency).
- **Accent colour** (F): amber stays the brand accent (D7), but text-field focus and native controls (checkbox ticks,
  selects) follow the system accent when the user picked one; don't fight it with `accent-color` on everything.
- **Services and Quick Actions** (MAC): beyond M20, a Quick Action "Import with Shotseer" on a card's folder in Finder.
- **App Intents / Shortcuts** (MAC, later): "Import card", "Export picks of today", "Write sidecars" for the Shortcuts
  app. The `shotseer://` scheme and the CLI cover automation until then.

**Lightroom Classic on the Mac (lens 2)**
- The shortcuts overlay and hint bars already show ⌘/⌥/⇧ glyphs (`comboText`). Keep the Lightroom Mac departures in
  ADR 0011 complete: ⌘[ ⌘] (M24), Space while tethering, ⇧⌘S.
- **XMP sidecars on shared exFAT drives**: photographers often keep the library on an exFAT drive used by both Mac and
  Windows. Any extended attribute written there becomes a `._DSC0001.ARW` AppleDouble file, which Windows Lightroom tries
  to import. Shotseer's scans skip dot-files already; measure after an import to exFAT that it creates no `._` files
  (`plan::execute`'s temp-then-rename write, `xmp` atomic writes), and if it does, write without xattrs.
- **Catalog**: the `.lrcat.lock` check is right for the Mac too; also check whether recent Lightroom Classic leaves
  a `Lightroom Catalog.lrcat-wal` beside the catalog and, if so, refuse while it exists (a catalog read without its WAL
  is stale). Not verified: check against a real catalog.
- **Show in Finder** reveals the RAW, selected, as Lightroom's ⌘R does (M11, M24).

**Cards and volumes (lens 3)**
- **DiskArbitration instead of polling** (MAC): `DARegisterDiskAppearedCallback`/`Disappeared` gives instant card
  detection, the volume name, whether the media is removable/ejectable (so a backup SSD that happens to hold a `DCIM`
  folder isn't offered as a card), and eject with dissenter details (M5). The 2 s `getmntinfo` poll is cheap and safe, so
  this is a polish item, not a fix.
- **Sandboxing**: not sandboxed, and shouldn't be (reads `/Volumes`, runs ffmpeg, listens for FTP, ImageCaptureCore
  sessions); the Mac App Store isn't a target. Record that in an ADR with M1's notarisation plan.
- **Updates**: Velopack's Mac update replaces the bundle in place; check it on a *standard* (non-admin) account with the
  app in `/Applications` owned by an admin, and after M1 that the updated bundle still passes `spctl`.
- **Firewall**: with the macOS firewall on, the tether FTP server and the sync server prompt "Accept incoming network
  connections?"; with an unstable signature the prompt returns after updates. M1 fixes the repeat; C2's setup text should
  mention the prompt.

## 3. Apple Silicon opportunities (measure before building)

Each replaces something only on the Mac; ADR 0001 says the latest/best route wins, ADR 0006 already leaves room for a
second face `Engine`. Every row has the measurement that decides it.

| Opportunity | Replaces | Expected gain | Risk | Measure first |
|---|---|---|---|---|
| **Vision faces**: `VNDetectFaceRectanglesRequest`, `VNDetectFaceLandmarksRequest`, `VNDetectFaceCaptureQualityRequest` [4] | M7(a)'s ONNX YuNet + Face Mesh + blendshapes on CPU | No download; runs on the Neural Engine/GPU; *face capture quality* is a holistic 0–1 score (blur, lighting, occlusion, expression, pose) made for picking the best of a burst | No blink blendshape: eye closure must come from landmark eye aspect ratio, calibrated; results differ from Windows on the same photos; Apple can change model revisions (pin `revision`) | On the 295-shot test day (faces.md): ms/photo vs ONNX on the same Mac; agreement on "eyes closed"/"soft face"; burst-best accuracy with capture quality vs the current rule against real exports (baseline 45.5%) |
| **Vision aesthetics**: `CalculateImageAestheticsScoresRequest` (macOS 15+): `overallScore` in [-1, 1] and `isUtility` [5] | Part of the taste model / misfire rule for suggestions (E) | A second signal for "Suggested" and for misfires (lens-cap, pocket shots, screenshots) at near-zero cost | macOS 15+ (min is 14: degrade); opaque model; one global taste, not the user's | Rank correlation with the user's exports per day; how often `isUtility`/very low scores are real misfires |
| **Vision horizon**: `VNDetectHorizonRequest` | `develop::auto_straighten` (line-based) | Robust on seascapes and soft horizons | Returns nothing on many frames; must fall back | Angle error on the `docs/research/horizon` set vs the current estimator |
| **Saliency**: `VNGenerateAttentionBasedSaliencyImageRequest` / objectness | Whole-frame blur measure in culling | Judge sharpness on the subject, not the background: fewer "Soft" flags on shallow depth of field | Saliency on busy scenes is diffuse | False "Soft" rate on f/1.4–2.8 portraits with and without saliency weighting |
| **Feature prints**: `VNGenerateImageFeaturePrintRequest` | Stack/burst grouping signals | Cheap near-duplicate detection across non-consecutive frames | Not comparable with SigLIP embeddings (don't mix stores) | Stack agreement with the current grouping on 3 days |
| **AVFoundation playback of Sony 10-bit 4:2:2 HEVC in WKWebView** | The ffmpeg 720p live preview (`needs_preview` is set from `pix_fmt` before `canPlayType` is ever asked) | Full-resolution, instant seek, no ffmpeg process, less battery. Adobe enabled hardware 4:2:2 HEVC decode on Mac ARM [6]; QuickTime plays these files on Apple silicon | WebKit may refuse the Rext profile in `<video>` even where AVFoundation decodes it; per-chip differences (base M1 vs Pro/Max media engines) | `canPlayType('video/mp4; codecs="hvc1.4.10.L153.B0"')` and a real A7 V clip in the installed app on this M3 Pro; CPU % and seek latency vs the live preview; then base M-series |
| **ImageIO decode** (`CGImageSource`, `CreateThumbnailAtIndex`) | `jpeg_decoder` for HEIF (M6, currently broken) and, optionally, embedded RAW previews | HEIF/HIF works (hardware HEVC); 10-bit HIF kept 10-bit for develop | Two decode paths (Windows keeps Rust); colour management must match `gldevelop.ts` | Thumbnails/s for HIF and ARW vs the Rust path (`examples/bench.rs`) |
| **Core Image `CIRAWFilter`** | ROADMAP "true raw develop for ARW" on the Mac | Real raw develop on the GPU with Apple's camera profiles | Apple's RAW list may not include the A7 V yet [7]; a third copy of the develop maths (CLAUDE.md requires `develop.rs` and `gldevelop.ts` to match); Windows wouldn't have it | Which of the library's bodies Apple supports (`sips -g all` on one ARW per body); only then an ADR |
| **QuickLook thumbnails** (`QLThumbnailGenerator`) | Fallback for formats shotseer can't read | Thumbnails for anything the OS knows (CR3, NEF, PSD, round-trip TIFFs from M25) | Slower than embedded previews; per-format quality varies | Coverage only; use as last resort |
| **MLX tuning** (ADR 0004: 22.3 images/s on M3 Pro vs 227/s CUDA) | — | Batch size, bf16 vs fp16, `mx.compile` from Rust, overlap decode and encode | Small | Images/s at batch 8/16/32; decode share of the time (likely the bottleneck: decode on ImageIO in parallel) |
| **Neural Engine for SigLIP** (Core ML) | MLX GPU | Lower power while indexing on battery | ADR 0004: conversion failed with coremltools 9 | Retry with the newest coremltools when it ships; re-measure |
| **VideoToolbox frames for thumbnails/storyboards** | Software decode in `video::frame` and storyboards (the live preview already uses `-hwaccel videotoolbox`) | Faster clip thumbnails on cards full of 4K 4:2:2 | ffmpeg's VT path for 4:2:2 depends on the chip | ms per first-frame thumbnail with and without `-hwaccel videotoolbox` on 20 A7 V clips |

Sources: [1] Apple Support Communities, "PERMANENTLY Prevent Photos from Opening Automatically"
(discussions.apple.com/thread/7176882); [2] PetaPixel, "Stop Apple Photos from Auto Launching in OS X with One Command"
(2015); [3] Apple, `ICDeviceBrowser.requestContentsAuthorization(completion:)`
(developer.apple.com/documentation/imagecapturecore/icdevicebrowser/requestcontentsauthorization(completion:)); [4] Apple,
"Selecting a selfie based on capture quality" and `DetectFaceCaptureQualityRequest`
(developer.apple.com/documentation/vision); [5] Apple, `CalculateImageAestheticsScoresRequest` /
`VNImageAestheticsScoresObservation` (macOS 15+); [6] Adobe Premiere Pro beta forum, "Hardware acceleration decode for
4:2:2 10 bit H264/HEVC now available on Mac ARM"; [7] Apple, "Digital camera RAW formats supported by version 27 of iOS,
iPadOS, macOS, visionOS" (support.apple.com/127493: check for ILCE-7M5).

## 4. Already right

- Real Mac menu bar with the app menu (About, Check for Updates, Settings ⌘,, Services, Hide/Hide Others/Show All, Quit),
  Window and Help registered with NSApp (window list, Help search), ⇧⌘I import as in Lightroom/Photos, ⌘[ ⌘] Back/Forward.
- Traffic lights inset into the app's own bar; closing hides to the menu bar; Dock click (`Reopen`) brings the window back.
- Menu bar icon is a template image (tints for light/dark), opens its menu on left click, and stays short.
- Finder *Open With* and double-click arrive as `RunEvent::Opened` (file URLs only), links through the deep-link plugin;
  `LSHandlerRank` Alternate never steals the user's default viewer.
- Card detection from the kernel mount table with `MNT_NOWAIT`, local volumes only, so a sleeping NAS never stalls it;
  network libraries detected with `statfs`; Photos libraries never walked; dot-files (`._*`, `.Spotlight-V100`,
  `.fseventsd`) skipped in scans.
- Eject the way Finder does (`diskutil eject`), only after a clean import, with the card left alone while it ejects.
- Data in the right places: settings in Application Support, thumbnails/storyboards/cull cache in Caches; default
  library in `~/Pictures/Shotseer`, beside (never inside) the Photos library.
- `NSLocalNetworkUsageDescription` + `NSBonjourServices` for sync; `LSApplicationCategoryType` photography; stable
  signature so privacy grants survive updates (M1 makes it a Developer ID one).
- Install Command Line Tool done right: refuses to link from the DMG or App Translocation, path passed as an AppleScript
  argument, off the main thread.
- MLX on the Apple silicon GPU for AI (10× ONNX on the same Mac), VideoToolbox for the live video preview, arm64 ffmpeg
  with checksums, ImageCaptureCore for USB tethering without driver swaps.
- ⌘/⌥/⇧ glyphs in every hint and the shortcuts overlay from one table; light/dark follow the system.

## Proposed stream MAC: Mac parity and Apple Silicon

Owns: `app/src/platform/macos.rs` (non-menu parts; G keeps the menus), `app/Info.plist`, `app/tauri.macos.conf.json`,
the macOS branch of `xtask package`, `src/tether/usb/macos.rs` authorization (with C2), a new `src/faces/vision.rs`,
`src/components.rs` macOS branches, new `src/apple/` (ImageIO, Vision, DiskArbitration bindings through objc2).

1. **Ship-blockers**: M1 (Developer ID, hardened runtime, notarise + staple, signed DMG, "Apple silicon" naming M27);
   M16 (usage strings, denial detection); M13 + M19 (SMAppService, uninstall story); M14 (Dock policy); M18 (backup
   exclusion).
2. **Parity**: M7(a) faces on ONNX Runtime CPU (same models and numbers as Windows); M6 HEIF via ImageIO; M20 Finder
   service; M26 the Mac smoke test so the rest stays fixed; M29 Dock menu, M28 Settings window later.
3. **Better on Apple silicon** (each behind a measurement from §3, written up in `docs/research` and an ADR when it
   replaces a route): 4:2:2 HEVC native playback, Vision faces/capture quality as `Engine::Vision`, aesthetics and
   saliency as culling signals, VideoToolbox thumbnails, MLX tuning.

Items that belong to existing streams (merge them into those briefs): B1 M3, M5; B2 M10, M15; C2 M17; A2 M8 (keys),
M23, M24; G M2, M4, M8 (menu), M9, M11, M21, M22, M25, M30, M31; F M12, M32. Wave 5's Mac check list should add: ⌘Q
mid-import, Edit ▸ Undo by mouse, no in-window menus, menu labels with `&`, card label, the first Removable Volumes
prompt, and `spctl -a -vv` on the DMG's app.
