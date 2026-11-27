# Job 01: Get started (first launch to first useful screen)

Reviewer lens: a photographer who shoots to cards (often uses Lightroom Classic) installs Siftshot and opens it for
the first time, with no docs. Code at main `92063b1` (`siftshot-wt/REVIEW`), screenshots `shots-1fbd264` (Linux UI
test, synthetic Sony card; `shots-92063b1` had not appeared when this was written). Nothing was run. Known items are
cited by id (R# = ui-review-2026-11-26, M# = mac-review-2026-11-27, G#/T# = best-in-class-2026-11-27) and not
re-argued.

## 1. The job as a user expects it

1. Install and open the app without fighting the OS (SmartScreen / Gatekeeper).
2. Learn in one screen what Siftshot does and how it fits next to what I already use (Lightroom, my folders).
3. Say where my photos and clips live: a new folder, **or the folder/drive I already keep my photos in**, or the
   folder my Lightroom catalog points at.
4. Say where the backup copy goes (or skip it knowingly).
5. Decide on the optional downloads (video previews, AI search, faces, lens profiles): what each gives me, how big,
   what works without it, and keep working while they download.
6. Answer the Mac privacy prompts knowing why they appear (cards, network, folders).
7. Know what happens next: "insert a card" (where will it show? does Siftshot need to stay open? will it start at
   login?), and how to find it again after closing the window.
8. Reach a first useful screen: either my existing photos, browsable, or an import of the card I just inserted.

## 2. Walkthrough

### Step 1: install and open
- Windows: Velopack Setup, unsigned (ADR 0002 line 30): SmartScreen "Windows protected your PC" on first run. Mac:
  build from source or Gatekeeper's Open Anyway (M1, ADR 0013). Both known, outside the UI; they are the real first
  blocker for anyone who isn't technical. Not repeated in the table.
- The window opens (Mac: `RunEvent::Ready` shows it). Good: nothing happens silently before the window shows on the
  Mac (`platform/macos.rs:285` `may_read_cards` waits for the window before peeking at volumes).

### Step 2: "what is this app?"
- The first thing seen is a modal **settings form** titled "Set up Siftshot" (`SettingsSheet.svelte:34-35`). One
  sentence explains the app: "Siftshot waits in the tray for a camera card and files every shot by the day it was
  taken." That is the whole introduction. Nothing about culling, Lightroom sidecars, AI search, that it **copies and
  never deletes from the card**, or that it can work with photos already on disk. "tray" is wrong on the Mac (M11).
- Below it: both stream presets side by side (destination, RAW+JPEG/RAW only, **Sony XML sidecars** with a
  Catalyst/Resolve/Premiere hint, folder layout, backup), then General: day start hour, ask before importing, verify,
  eject, Lightroom sidecars, AI tags as keywords, **FTP/USB tethering**, login item, "Updates & components…", the raw
  settings-file path in monospace, and licence text (`SettingsSheet.svelte:40-79`). It's a good settings screen; it is
  not a first-run. A newcomer has to judge ~15 controls before "Start using Siftshot".
- Esc is swallowed and there is no Cancel (`:31`, `:82`): fine (defaults are sane), but nothing says "you can change
  all this later in Settings" in a place that reads as reassurance; the sentence is buried in the intro.
- The UI test's "01-first-run.png" doesn't actually show this sheet: it shows the import view behind it with no sheet
  and no backdrop (the sheet animates in from opacity 0, `:91`), so the very first screen has no visual coverage.

### Step 3: where the library lives / adopting existing photos
- Defaults (`app/src/settings.rs:7-15`): Mac `~/Pictures/Siftshot` and `~/Movies/Siftshot` (good). **Windows: the
  whole `Pictures` and `Videos` folders.** No backup.
- Adopting an existing folder: the only way is to press "Change" on Destination and pick it. Then nothing tells you
  what Siftshot found or will do:
  - `browse::days` (`src/browse.rs:418-475`) lists every folder up to 3 levels deep that holds any photo, raw, video
    **or PNG/TIFF/PSD** (`src/media.rs:48`). Non-dated folders go into a year called "Other", and the list is sorted by
    name descending, so on Windows the default library shows **"Other: Screenshots, Saved Pictures, Camera Roll"
    above** the day the user just imported (`LibraryView.svelte:44-53`).
  - Deeper layouts (e.g. `2025/06/14/Wedding`, LrC's `2025/2025-06-14` is fine) drop days below depth 3 silently.
  - The default Folders layout `{year}/{date}` (`config.rs:26`) is applied even if the chosen folder uses another
    scheme, so new imports land in a second structure beside the old one. Nothing detects the existing layout.
  - Once the AI is installed, the indexer (`app/src/ai.rs:83-107`, started at launch `main.rs:285` and after
    components install `updates.rs:63`) analyses the whole folder (including those screenshots) and creates
    `.siftshot/` inside the user's existing folder, announced only by a small "Analysing photos N / M" line at the
    sidebar's foot (`Sidebar.svelte:73-78`).
  - Camera dumps (`100MSDCF`, `DCIM`) are found and offered through "Tidy up › Old imports", but only as a sidebar
    item that appears if any exist; the setup never mentions it.
  - Lightroom Classic: `find_lightroom_catalogs` (`src/config.rs:187`) exists and Tidy uses it, but setup never asks
    "do you use Lightroom Classic?" nor suggests the catalog's photo folder as the library. XMP sidecars are on by
    default (`config.rs:95`) with no word on how they reach Lightroom (Job 06 covers the details).
- Good: duplicates are found by content (`library.rs:186-210`), so importing a card into an adopted folder that already
  holds those photos won't duplicate them; folders inside Apple Photos / `.lrdata` are never walked (`library.rs:56-69`).
- No free space is shown for the destination at setup (the import inspector has a meter; the setup sheet passes
  `sum = null`), and the default is the system drive.

### Step 4: backup
- "Backup copy: Add a backup drive…" sits as the last row of each stream (`StreamPreset.svelte:51-62`), off by default,
  with no reason given. For a photographer the card is often the only other copy until it's formatted. B2 plans a
  "backup-per-stream hint on first run"; a hint inside this dense sheet won't be read (see J1-08).

### Step 5: optional components
- After "Start using Siftshot", if ffmpeg or the AI is missing, the components sheet opens (`SettingsSheet.svelte:27`)
  (screenshot `01b-components-offer.png`). Its title is **"Updates"** (`ComponentsSheet.svelte:19`) and its text is
  about keeping versions current; it reads like an updater, not "optional extras for this computer".
- Rows have a title, one purpose line and a size; there is **one button for everything** ("Install (N GB)",
  `:75-77`). No per-row checkbox: a user who wants only video previews must also download the AI runtime (on an NVIDIA
  PC, CUDA/cuDNN wheels, gigabytes) and the model. Nothing says what still works without each part (import, culling,
  stars, export all work; search, tags, taste, faces don't; on Windows 10-bit Sony clips won't preview without ffmpeg).
- While installing, the sheet is modal and its Close button is disabled (`:71`, `close()` `:15`): the user can't look
  at or import the card they just inserted until a multi-hundred-MB/GB download finishes.
- "Later" closes it, and it **opens again on every launch** while ffmpeg or the AI is missing (`state.svelte.ts:113`),
  with no "don't ask again". Finding it later: Settings › "Updates & components…", tray "Check for Updates…", and the
  disabled search box "Search (local AI not installed)" that can't be clicked (`Sidebar.svelte:38`; G already plans
  "search box opens Components", and "one name for Updates & components").
- After installing, the AI starts analysing the library without saying what it is doing, for how long, or that you
  can keep working (only the sidebar footer line).
- Mac: faces are "built in" (Apple Vision) and the AI engine is compiled in; only ffmpeg, the model and lens profiles
  download. Good, but the sheet still lists "AI engine (MLX)" as a row the user can't act on.

### Step 6: Mac privacy prompts
- Usage strings exist now (`app/Info.plist:6-22`, M16 partly done), and a refusal shows a banner with "Open Privacy
  Settings" (`PrivacyNote.svelte`). Two gaps for first run:
  - The card watcher may read volumes as soon as the window has shown (`macos.rs:290`), so with a card already in,
    the Removable Volumes prompt lands **on top of the setup sheet** before the user has read what Siftshot is.
  - The refusal banner is a fixed `div` (z-index 55) but the setup and components sheets are modal `<dialog>`s in the
    top layer: while either is open the banner is hidden behind/inert under the backdrop, so a "Don't Allow" during
    setup leaves no visible trace until the sheets close.
- "Photos opens too" on the first card (M15) and Local Network on first Sync click are known.

### Step 7: what happens next
- With no card: the photos page shows "Nothing in photos yet. Insert a **Sony** card and Siftshot will offer to import
  it into <path>" (`LibraryView.svelte:38-39`). Every DCF camera (Canon, Nikon, Fujifilm, DJI, GoPro, phones) is
  detected (`card.rs:20-23`), so "Sony" turns away most photographers. No other way in is offered: no "Import a
  folder…", no mention of Old imports, nothing for a camera on USB that doesn't mount as a drive. Sidebar "Insert a
  camera card to import" is better worded.
- "waits in the tray" is only true until the next reboot: the login item checkbox reflects the current OS state
  (off on a fresh install) and setup doesn't recommend it. On Windows 11 a new tray icon goes into the hidden overflow,
  so users won't see it. Closing the window hides it silently (`main.rs:323-325`); the in-window File menu says
  "Close window Alt+F4" (`Titlebar.svelte:18`) and has no Exit (G plans Exit), so a user believes they quit, or can't
  find the app when they want it.
- Sidebar from minute one shows "Sync › Main library & travel" (jargon with no explanation) and Help has only
  shortcuts and the version (M21).

### Step 8: first useful screen
- With a card in: the import view is already open behind the setup sheet (`state.svelte.ts:110`) and re-reads with
  the saved settings (`:440-441`). The import preview itself is clear (`02-import.png`); after import the done panel
  offers only "Open folder" (B2 plans "Show in library") and counts files (D10, B2). Good path overall.
- Without a card and with an adopted folder: the library home shows day cards, but on Windows defaults it shows
  "Other" folders first (above). There is no hint that clicking a day leads to culling (P/X, stars) or that those
  marks travel to Lightroom.

## 3. Findings

| id | sev | problem | evidence | fix | owner |
|---|---|---|---|---|---|
| J1-01 | major | Windows default library is the whole `Pictures` / `Videos` folder: the first library screen lists Screenshots, Camera Roll, Saved Pictures under "Other" above real shoot days; the AI later indexes them and `.siftshot/` is created in the user's Pictures. The Mac already uses `~/Pictures/Siftshot`. | `app/src/settings.rs:11`; `src/browse.rs:418-475`; `src/media.rs:48`; `LibraryView.svelte:44-53`; `ai.rs:83` | Default to `Pictures\Siftshot` / `Videos\Siftshot` on Windows too. Separately, sort "Other" after dated years and don't count PNG-only folders as days. | new (ONBOARD) + LIB for the sort |
| J1-02 | major | No way to say "I already have a photo library": picking an existing folder gives no feedback (count, layout, depth limit), keeps the default `{year}/{date}` layout even if the folder uses another one, starts AI analysis of it silently, and never mentions Old imports or the Lightroom catalog's folder. | `SettingsSheet.svelte:40-44`; `StreamPreset.svelte:14-18`; `browse.rs:424`; `config.rs:26,187`; `Sidebar.svelte:60-64` | A setup step "Where are your photos?" with three choices: **Start a new library** (default folder, free space shown); **Use a folder I already have** (scan → "Found 12,340 photos in 412 day folders, 2019–2026, organised Year / Date; new imports will follow that layout", detected layout pre-selected, "3 camera folders can be tidied later" linking Old imports); **I use Lightroom Classic** (list `find_lightroom_catalogs`, suggest the catalog's top photo folder, explain sidecars in one line). | new (ONBOARD) |
| J1-03 | major | The first screen is the full Settings form (15+ controls incl. FTP tethering, Sony XML, AI keywords, settings path, licences) with a one-line intro; nothing says what Siftshot is for, that it only copies (never deletes from the card), or what happens next. | `SettingsSheet.svelte:33-83` | A short first-run flow in the same sheet: (1) Welcome: 3 lines (copies cards into day folders, verified; cull with P/X/stars; marks reach Lightroom), (2) Library (J1-02), (3) Backup (J1-08), (4) Stay ready: login item + where the icon lives (J1-07), (5) Optional downloads (J1-05). Everything else stays in Settings; "You can change all of this later in Settings (Ctrl+, / ⌘,)" on the last step. | new (ONBOARD) |
| J1-04 | major | Installing components is modal and can't be closed: the user can't look at or import the card they just inserted until a download of hundreds of MB to several GB finishes. | `ComponentsSheet.svelte:15,71`; `updates.svelte.ts` | Let the sheet close while installing (progress continues); show progress in the sidebar foot or title bar ("Downloading AI model 38%") with a click to reopen; finish with a toast. | new (ONBOARD) or G |
| J1-05 | major | The components offer is titled "Updates", installs all-or-nothing, and doesn't say what works without each part, so a photographer can't make a reasoned choice (e.g. only ffmpeg, no 2 GB CUDA download). | `ComponentsSheet.svelte:19-20,75-77`; `src/components.rs:905,1004-1052,1189-1202` | On first run title it "Optional downloads"; a checkbox per row (faces greyed until the runtime is ticked); per row "Without it: …" ("search by words and tags are off; import, culling and Lightroom sidecars work"); show total size and an estimate of the library analysis it will start. Keep "Updates" for the later check. | new (ONBOARD); naming with G |
| J1-06 | minor | "Later" means "every launch": the sheet reopens at each start while ffmpeg or the AI is missing, with no "don't ask again". | `state.svelte.ts:112-113` | Offer once at first run; afterwards a quiet sidebar/Settings entry ("AI search: not installed · Install…") and G's clickable search box. Remember per component that the user declined. | new (ONBOARD) / G |
| J1-07 | major | "Siftshot waits in the tray" is false after a reboot (login item off by default, not suggested), Windows 11 hides new tray icons in the overflow, and the first window close hides the app silently (in-window menu says "Close window", no Exit). Users either think it quit or can't find it. | `SettingsSheet.svelte:35,72`; `main.rs:323-325`; `Titlebar.svelte:18` | In setup: "Open at login so cards are noticed" ticked by default with the reason; on Windows show where the icon is ("in the ^ overflow; drag it to the taskbar to keep it visible"). On the first close only, a toast/OS notification "Siftshot is still running in the tray/menu bar to notice cards. Quit from its icon." G's Exit/Quit item. | new (ONBOARD); G for menus |
| J1-08 | minor | Backup is an unlabelled last row, off by default, with no reason; B2's planned "hint" inside the dense form won't be seen. | `StreamPreset.svelte:51-62`; plan B2 | A setup step: "Keep a second copy? Your card is often the only other copy until you format it." [Choose backup drive] / [Not now]. Show free space for both. | B2 (content) + ONBOARD (step) |
| J1-09 | minor | Empty library says "Insert a **Sony** card", though any DCF camera, DJI, GoPro and phones are detected; it offers no other way in (folder import, Old imports, camera on USB). | `LibraryView.svelte:38-39`; `card.rs:20-23` | "Insert a camera card (or plug in a card reader). It will appear under Devices on the left." plus secondary buttons "Import a folder…" (G's drop-a-folder) and, when found, "Tidy N old camera folders". | G (copy sweep) |
| J1-10 | minor | Mac: the first Removable Volumes prompt can arrive on top of the setup sheet, and a refusal's banner is hidden behind modal sheets (top layer), so "Don't Allow" during setup leaves no visible trace. | `platform/macos.rs:285-300`; `PrivacyNote.svelte:14-19` vs `SettingsSheet.svelte:12` | Gate `may_read_cards` on first-run finished too; in the setup's "Stay ready" step say "macOS will ask to let Siftshot read camera cards: choose Allow"; render the privacy notice inside an open sheet (or re-show it when sheets close). | MAC |
| J1-11 | minor | No free space or drive shown for the destination at setup; default is the system drive, where a photographer's library rarely fits. | `SettingsSheet.svelte:41-42` (`sum` null), `settings.rs:76` `free_space` exists | Show "C: 82 GB free" under each destination and warn when < 50 GB; suggest external drives that are mounted. | ONBOARD |
| J1-12 | minor | AI analysis starts after install with only a small sidebar line; no estimate, no "you can keep working", nothing about what it writes into the library. | `Sidebar.svelte:73-78`; `updates.svelte.ts:39-48`; `ai.rs:83` | Toast on start: "Analysing 12,340 photos on this computer for search and suggestions (about 25 min). Keep working." Tooltip → click opens a status line with pause. | H or LIB |
| J1-13 | minor | Sidebar shows "Sync › Main library & travel" and Help has nothing but shortcuts from minute one; nothing explains either. | `Sidebar.svelte:55-58`; M21 | Hide Sync under a "More" or give it a subtitle ("Send shots from a laptop to your main computer"); Help › "Getting started" reopens the welcome steps. | G |
| J1-14 | minor | The UI test's first-run screenshot doesn't show the setup sheet (it is captured while the sheet animates in from opacity 0), so the first screen a user sees has no visual coverage. | `01-first-run.png`; `SettingsSheet.svelte:91`; `e2e/tests/ui.rs:159` | Wait for `animationend` (or run the test with reduced motion) before the shot; add a shot per first-run step once J1-03 lands. | Wave 0 test infra (T) |

Known and out of UI scope, but the first blocker for this job: unsigned Windows installer (SmartScreen, ADR 0002) and
the Mac's build-from-source / Gatekeeper path (M1). Also on this job's path, already planned: M11 ("tray" on the Mac),
M15 (Photos opens with the first card), M21 (empty Help), B2 ("Show in library", photo/clip counts), G (search box
opens Components, one name for Updates & components, Exit item).

### Will the in-flight plans satisfy this job?
Partly. B2's "backup-per-stream hint", G's copy sweep ("first-run text") and MAC's privacy strings each touch a
piece, but **no stream owns the first-run flow** (`SettingsSheet.svelte` first-run branch and `ComponentsSheet.svelte`
first-run mode have no owner in docs/plans/2026-11-ui-fixes.md), and none covers adopting an existing library. A
copy sweep of the current sheet won't fix J1-02/03/04/05/07. Proposed: a small **ONBOARD** stream (Wave 2, after B2
and G's copy decisions) that owns the first-run branch of the settings sheet, the components sheet's first-run mode
and the default paths in `app/src/settings.rs`.

### Comparison (from product knowledge, not re-verified this session)
- **Lightroom Classic** creates a catalog in Pictures on first launch and its empty grid says "Click the Import button
  to begin"; Import has an explicit Add (adopt in place) vs Copy choice: adopting existing folders is a first-class path.
- **Capture One** starts with a welcome window (new catalog / open existing / import), and short tips.
- **Aftershoot** runs an onboarding wizard (profile, connect Lightroom) before the first cull.
- **Apple Photos** / **Google Photos** (desktop backup) ask which library or folders to use and show what was found.
- **Photo Mechanic** has no onboarding; its Ingest dialog is dense like Siftshot's sheet; Siftshot should aim higher.

## 4. The three changes that would most improve this job

1. **A short first-run flow instead of the Settings form** (J1-03): Welcome → Library (new / existing folder /
   Lightroom catalog, with what was found and its layout, J1-02) → Backup (J1-08) → Stay ready (login item, where the
   icon lives, Mac card permission, J1-07/J1-10) → Optional downloads. Everything else stays in Settings.
2. **Optional downloads you can choose and walk away from** (J1-04/05/06): per-component checkboxes with "without
   it…" lines, a first-run title that isn't "Updates", installing in the background with progress in the window, and
   no nag on every launch.
3. **Sane, honest defaults for the library** (J1-01/09/11): `Pictures\Siftshot` on Windows like the Mac, free space
   shown, non-dated folders not shown first, and an empty state that names any camera and offers "Import a folder…" /
   "Tidy old camera folders".
