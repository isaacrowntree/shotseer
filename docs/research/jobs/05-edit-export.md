# Job 5: quick edit and export to share

Reviewer: J5. Code: `shotseer-wt/REVIEW` at 92063b1 (read-only). Screenshots: `shots-1fbd264` (07c develop, 07d crop,
06 day, 07e video). `shots-92063b1` had not appeared when this was written. Comparisons with Lightroom Classic, Apple
Photos, Capture One and Photo Mechanic come from product knowledge. I did not re-check them on the web, so treat them
as a guide, not a citation.

In flight and not reported as missing: Stream D (export sheet with presets, quality, destination, export
picks/selection with progress; full-width typed sliders; one undo step per drag; redo; Auto straighten; ±45°; crop swap
and ratios; Reset with undo; copy dialog and paste to selection; ARW note with export pixel size); A2 keys; G (Share,
Open With, context menu, menus); F visual. Where a planned design won't meet the job, the finding says so.

## 1. Steps as a first-time user expects them

1. In the day grid, after culling: **Picks** filter, select them all, and see which ones I have already edited.
2. Open one and click **Edit**: Light and Colour sliders, white balance, an obvious **Auto** (tone or straighten).
3. **Crop**: pick a ratio (3:2, 4:5 for Instagram, 16:9), swap portrait/landscape, drag, Enter to accept, Esc to cancel.
4. **Straighten**: Auto button, or draw along the horizon, or drag an angle slider.
5. **Lens correction**: on by default, with a line saying what it did ("Sony FE 24-70 GM II, corrected" or
   "already corrected by the camera").
6. **Dust**: Remove dust automatically, plus click on a speck it missed (spot/heal).
7. **Before/after**: a button or press-and-hold, not only a key.
8. **Undo/redo** by key and by menu or button, labelled with what will be undone.
9. **Apply this look to the others**: copy, pick what to copy, paste or sync to the selected picks.
10. **Export**: one photo, the picks or the selection, with a size preset (Full, 2048 px for web/email, Instagram
    1080×1350, Print full at q95) that shows the pixel size and an estimated file size, a destination folder, file
    naming, and a choice for name clashes.
11. **Know where the files went**: a done summary ("12 photos exported to …\Exports\2026\2026-11-08 Fiesta del Sol")
    with Show in Explorer/Finder and **Share** (Mail, Messages/AirDrop, WhatsApp/Outlook on Windows) or Copy.
12. RAW+JPEG and ARW: understand that edits apply to the camera's JPEG rendering, and that Lightroom will see the edit.
    Clips: at least share or copy the clip, or save a frame.

## 2. Walkthrough (current main)

**Find what to edit.** The day toolbar (06-day) has All/Picks/Rejects/Unflagged/Rated, Dust, Size and Open folder. It
has no Export and no Edit entry. Tiles show an "Exported" chip (`Tile.svelte:54`) but no "Edited" mark, and grid
thumbnails are never re-rendered with the edit (`app/src/thumbs.rs` has no edit path). After editing 30 picks, the grid
still shows 30 unedited photos.

**Open the editor.** Enter/double-click opens the loupe. The **Edit D** button is in the top bar (07c). In the panel,
top to bottom: Lens correction (Auto/Off), Crop & straighten (Crop R, seven ratios, Angle ±15°, Straighten tool), then
Light and Colour (8 sliders). The footer has Reset and **Export JPEG**. Remove dust and Visualize spots sit in the loupe
top bar, not in the panel. The panel has no Auto tone, no white-balance picker and no presets. That is fine for "quick",
but nothing marks a "start here" step.

**Tone.** Sliders are short (a 84/1fr/48 grid in a 300 px panel; in 07c the track is about 120 px for −100…100, so about
1.7 units per pixel). Values are read-only `<output>`s. Double-click resets, and the only hint is a `title` tooltip.
Each 400 ms pause in a drag saves and pushes an undo step (`Loupe.svelte:183-190`, `flushSave`). D fixes all of these.

**Crop and straighten.** R or Crop enters crop mode with handles and thirds. Ratios: Free, Original, 1:1, 4:5, 3:2,
16:9, 9:16. You can't swap 3:2 to portrait (D adds X). Esc **commits** the crop (`leaveTools` → `toggleCrop` →
`commitCrop`). Lightroom and Photos use Esc to cancel. Angle is clamped to ±15° in the slider and in `level()`
(`Loupe.svelte:244`), although the model allows ±45° (D). `auto_straighten` exists in `app/src/develop.rs` with a
confidence and a "no horizon" result, but nothing calls it (D adds the button).

**Lens.** The Auto/Off segment has no status of its own. What it did appears only in the loupe footer ("Lens unknown ·
not corrected", 07c), far from the control. The pressed "Auto" button renders as a near-white pill with faint text that
looks disabled (07c, 07d).

**Dust.** "Remove dust" is in the top bar with a toast: "Removed N dust spots" or "No dust found on this photo".
`remove_dust` relies on the day's stack (`dust::fix::remove_photo`), so a speck the stack missed can't be removed. No
spot or heal tool exists, although the Edit model keeps hand-placed spots ("spots placed by hand stay",
`app/src/develop.rs`). Dust buttons are hidden when WebGL failed (`!glFailed`). Reset sets `{...NO_EDIT}`, and NO_EDIT
has no `spots` (`types.ts:17`), so Reset silently drops dust removal as well.

**Before/after.** Only the `\` key. A hint in the footer says "\ before" (07c), and a "Before" badge appears while it is
on. There is no button and no press-and-hold.

**Undo/redo.** Ctrl/⌘+Z only. The toast reads "Undone: edit (DSC09813.JPG)": it names the JPEG on a RAW+JPEG shot whose
title says DSC09813 (because `p.path` is `shot.view`), and it doesn't say which setting changed. There is no redo
(D adds it), no undo button in the panel, and no Edit menu on Windows (G adds one).

**Copy to others.** Ctrl/⌘+Shift+C copies and Ctrl/⌘+Shift+V pastes. Only the 8 tone values are copied: no
lens, angle, crop or dust (`Loupe.svelte:306-321`). Paste reaches one photo at a time. No button exists; the keys appear
only in the shortcuts sheet. D plans a copy dialog with checkboxes and paste to the selection.

**Export.** From the panel ("Export JPEG"), or Ctrl/⌘+Shift+E in the grid or loupe. With Edit closed, the loupe shows
no Export button at all, and KeyHints never show the export key. Output: always JPEG q92, full size, to
`<library>/../Exports/<year>/<day folder>/<stem>.jpg` (`app/src/develop.rs:70-91`). The toast says "Exported
DSC09813.jpg [Show]" (07d): a name with no folder, and it times out. The exports folder can't be changed in Settings
(`config.exports` exists, but `SettingsSheet.svelte` has no field for it). A second export of the same photo writes
`DSC09813_1.jpg` without asking (`src/develop.rs:287-292`). EXIF written: time, make, model, lens, ISO, aperture, shutter
and focal length. Not written: copyright/artist, IPTC title/caption/keywords (although shotseer stores
`iptc.json`/`keywords.json`), GPS, or an ICC profile. `export_photos` takes many paths and emits progress, but the UI
always sends one, and the first failure aborts the whole batch with `?` (`develop.rs:78`).

**Share.** No share action, no copy-image-to-clipboard, and tiles are `draggable="false"`. To email a photo today, the
user exports a 10–15 MB full-size q92 file, clicks Show before the toast goes, and drags it into mail by hand.

**RAW+JPEG / ARW.** `make_shot` makes the JPEG the `view` for a pair (`browse.rs:178`). Edits are saved under the JPEG's
path, while marks are keyed on `thumb`, the RAW (`marks.svelte.ts:4`). `xmp::after_change(JPEG)` → `target_in` skips JPEGs
"Lightroom files this shot under DSC….ARW" (`xmp/mod.rs:1042-1046`), and `Library::want(raw)` looks up `edits[raw]`,
which is empty. Reading the code, **a crop or straighten made on a RAW+JPEG pair never reaches Lightroom**. Flags do.
On an ARW without a JPEG, the edit is made on the full-size embedded JPEG (`preview.rs:3`), and the "In-camera colour"
chip's tooltip explains this (07c). Other raws can embed much smaller previews; Fuji RAF is the usual case. Export then
silently writes that size.

**Clips.** The video loupe (07e) has only Filmstrip and Show in folder: no Edit (correct), but also no export, share or
frame grab.

**Windows vs macOS.** The copy is the same on both. "Show in folder" is generic (G sweeps it). The Mac has no Photo ▸
Export menu item yet (M9, G). Ctrl-drag for the straighten tool becomes ⌘-drag on the Mac (`MOD`), which is correct.

## 3. Findings

| id | sev | problem | evidence | fix | owner |
|---|---|---|---|---|---|
| J5-01 | High | **Size presets would scale the photo before the crop.** `export(…, max_px)` → `render(path, e, max)` decodes the whole frame at `max` and then crops, so "2048 long edge" on a 50% crop gives about 1024 px. Instagram 1080 on a 4:5 crop of a 3:2 frame comes out small too. | `src/develop.rs:223-235, 284-285`; `preview::fit` before `geometry` | Render at full size (or at `max / crop scale`), crop, then resize the **output** to the preset's long edge (Lanczos3, not the Box used by `fit`). D's planned "sizes produce the right pixel dimensions" test must use a cropped and rotated edit. | D |
| J5-02 | High | **Edits on RAW+JPEG pairs don't reach Lightroom** (from code; needs a test). Edits are keyed on `view` (the JPEG) and marks on `thumb` (the RAW). The JPEG's XMP is skipped, and the RAW's sidecar reads the RAW's own (empty) edit. | `browse.rs:178`, `Loupe.svelte:84` (`saveEdit(p.path)`, `p.path = shot.view`), `xmp/mod.rs:1042, 1188-1190`, `marks.svelte.ts:4` | Key edits per shot like marks (on `thumb`, the RAW), keep rendering from the JPEG, and migrate existing JPEG-keyed entries once (library data, ADR 0001 exception). Add a Rust test: edit a pair → the RAW's `.xmp` has `crs:CropAngle`. | new (D + xmp owner) |
| J5-03 | High | **No path from "my picks" to "shared".** No Export button in the day toolbar or the non-edit loupe, no multi-photo export in the UI, no Share, no clipboard, no drag-out. D's sheet covers export; G's Share ▸ is only a tile context-menu item. Nothing joins them into one action. | `DayView.svelte:170-178` (single `target()`), `Loupe.svelte:355`, `Tile` `draggable=false`, plan D and G | Day toolbar: **Export picks (N)…** and **Export selection…** opening D's sheet. The sheet's last step is **Export** or **Export and share**: Mac `NSSharingServicePicker`, Windows `DataTransferManager` via `IDataTransferManagerInterop`. Share ▸ on a photo renders it with the "Sharing" preset first; it never shares the ARW. Add Ctrl/⌘+C to copy the rendered image and drag-out of the rendered file (the Mac review's drag-and-drop item, G). | D (sheet) + G (Share/drag), joined |
| J5-04 | High | **"Where did it go?"** The toast gives a file name with no folder and disappears. The exports folder isn't shown or changeable in Settings. The default is `<library>/../Exports/<year>/<day>`, a path the user never chose. | `develop.rs:80-82`, `Loupe.svelte:257`, 07d, `SettingsSheet.svelte` (no exports field) | The done state lists the count and the full folder, with **Show in Explorer/Finder**, **Share**, **Copy path**, and it persists until dismissed (F: action toasts persist). The sheet shows the destination with Change… and "Same folder as the photo / Exports / Choose…". Settings › Library shows the exports folder. | D (+F) |
| J5-05 | Med | **Re-export silently duplicates** (`_1`, `_2`), and there is no file naming. Social and client delivery want "Fiesta-del-Sol-001.jpg", or the original name plus a suffix. | `src/develop.rs:287-292`; plan D has no naming | Sheet: Name = Original / Original + suffix / Event + sequence (from the day's event name, `dayName`); "If the file exists: Replace / Keep both / Skip", remembered. | D (extend) |
| J5-06 | Med | **Batch export stops at the first error** and loses the list of what it already wrote; there is no cancel. | `app/src/develop.rs:78-89` (`?` inside the loop) | Return per-file results; finish the rest; summary "48 exported, 2 failed (reasons) [Copy list]"; a cancel token like `cull_cancel`. | D |
| J5-07 | Med | **Metadata on exports is a fixed, hidden choice.** GPS is always stripped (good for social, bad for a client archive). Copyright, creator and IPTC/keywords that shotseer itself stores are dropped. No ICC profile, so an AdobeRGB in-camera JPEG exports untagged and looks dull. | `src/develop.rs:296-330`; `library` `iptc.json`/`keywords.json` | Sheet: "Include: Camera info · Copyright & caption · Keywords · Location" with location off for the Sharing preset (LrC's "Remove Location Info"); write `dc:rights`/`dc:creator`/`dc:description`/keywords from the library; embed an sRGB ICC (or the source's, converted). | D (extend) |
| J5-08 | Med | **Presets in plan D are too thin for "share".** "Long-edge 2048/full + quality" doesn't name the jobs. Full-size q92 from a 33 MP Sony is about 10–15 MB per photo (Gmail's limit is 25 MB). There's no Instagram size and no file-size estimate. Output sharpening is deferred, so downsized web exports look softer than LrC or Photos. | plan D; deferred list "Output sharpening" | Named presets: **Sharing (email, messages) 2048 px, q80** · **Instagram 1080 × 1350 (4:5)** · **Web 2560 px** · **Full size, q92** · **Print, full, q95**, each showing pixel size and an estimated MB × N. Ship at least a fixed light unsharp mask after resize for presets under 50% scale; it runs only on the CPU export path, so the GPU-parity rule doesn't apply to it. | D (extend) |
| J5-09 | Med | **The grid can't show what's edited.** No "Edited" mark, and thumbnails ignore edits, so picking "the ones I've done" or checking a batch paste is guesswork. | `Tile.svelte` (Exported chip only), `app/src/thumbs.rs` | `Shot.edited` (from `edits.json`, like `exported`), shown as a small "Edited" badge; thumbnails keyed by the edit hash and rendered through `develop::render` at tile size (PIPE cache key). Filter "Edited". | new (A1 data + F badge + PIPE) |
| J5-10 | Med | **Copy/paste copies tone only and has no UI.** Crop, angle, lens and dust are never copied. Paste reaches one photo at a time and is key-only, discoverable only in the shortcuts sheet. | `Loupe.svelte:306-321`, `keys.ts:98-99` | D's dialog should list Light, Colour, Lens, Straighten, Crop (off by default), Dust spots (off: per-photo); **Copy settings / Paste to N selected** buttons in the panel footer; also "Sync to selected picks" in the grid's context menu. | D (confirm scope) |
| J5-11 | Med | **No manual dust/spot tool.** Auto removal relies on the day's stack; a speck it misses, or one on a day with few smooth frames, can't be fixed. "No dust found on this photo" gives no next step. | `app/src/develop.rs` `remove_dust`; Edit model supports hand spots | Click-to-heal on the photo while "Visualize spots" is on (adds `auto:false` spot), Alt/⌥-click removes; empty result text: "No dust found. Click a speck to remove it by hand." | new (DUST) |
| J5-12 | Med | **Esc commits a crop.** Lightroom, Photos and Capture One cancel on Esc and accept on Enter. Undo recovers it, but a first-time user who presses Esc to "get out" has cropped. | `Loupe.svelte:203-205` | Enter or Done = accept, Esc = revert to the crop before entering crop mode. Keep "stepping or closing keeps the crop" (Lightroom does the same). Note it in ADR 0011. | D (+A2 keys) |
| J5-13 | Med | **Lens status sits in the footer, not at the control, and the pressed "Auto" looks disabled.** | 07c/07d (white pill, faint text); `DevelopPanel.svelte:472-478`, `Loupe.svelte:373` | A status line under the segment: "Corrected from the file (Sony FE 24-70 GM II)" / "Already corrected by the camera" / "Lens not identified: not corrected"; fix the pressed-segment contrast on the dark stage. | D (line) + F (style) |
| J5-14 | Low | **Before/after is key-only.** | `Loupe.svelte:324`, 07c footer hint | A "Before" toggle button in the panel header (eye icon) plus press-and-hold on it; keep `\`. | D |
| J5-15 | Low | **Undo labels are vague and name the wrong file** ("edit (DSC09813.JPG)" on a shot titled DSC09813). | `Loupe.svelte:85` | Label by shot name and the change: "Undone: Exposure +0.70 (DSC09813)", "Undone: crop (DSC09813)"; Mac Edit menu text from the top of the stack (M8). | D (+G menu) |
| J5-16 | Low | **Reset also discards dust removal and the lens choice** without saying so. | `types.ts:17` NO_EDIT has no `spots`/`lens`; `DevelopPanel` Reset | Reset light, colour and geometry; keep dust spots unless "Reset all" is chosen; the undo toast says what was reset. | D |
| J5-17 | Low | **Embedded-preview resolution isn't checked for non-Sony raws.** Fuji RAF (and some older bodies) embed small previews, so edits and exports come out small without warning. D's "export pixel size" note covers ARW. | `preview.rs` `embedded`; plan D "ARW note" | Show "Exports at W × H (the camera's preview)" for every raw, and a warning when below 3000 px on the long edge. | D (extend) |
| J5-18 | Low | **Clips can't be shared or exported.** | 07e; `Loupe.svelte:52` `editable` | Share ▸ / Copy file / Show in folder on clips (the original); "Save frame as JPEG" from the player's current time (ffmpeg/AVFoundation frame already exists). | G (share) + new (frame) |
| J5-19 | Low | **Remove dust / Visualize spots disappear when WebGL fails.** The CPU path could still remove dust; the user sees the buttons vanish with no reason. | `Loupe.svelte:353` (`!glFailed`) | Keep "Remove dust" (it's a backend command); hide only Visualize, with a tooltip. | D |

## 4. Top 3 changes

1. **One "picks → shared" flow** (J5-03, J5-04, J5-08): "Export picks (N)…" in the day toolbar opens D's sheet with
   named presets (Sharing 2048/q80, Instagram 1080×1350, Full, Print), a visible destination and an "Export and share"
   button. It ends in a persistent summary with the folder, Show in Explorer/Finder and Share (NSSharingServicePicker /
   DataTransferManager). D and G must build this as one action, not as a sheet plus a context-menu item.
2. **Get the sizes and the Lightroom handoff right before shipping presets** (J5-01, J5-02): resize the cropped output,
   not the source, and key a RAW+JPEG shot's edit on its RAW so the crop and straighten appear in Lightroom. Add a
   Rust test for each.
3. **Make batch editing visible and complete** (J5-09, J5-10, J5-05/06): an Edited badge and edit-aware thumbnails,
   copy/paste with checkboxes for lens, straighten and crop, applied to the selection, plus naming, clash handling and
   per-file results so a 200-photo export reports what happened.
