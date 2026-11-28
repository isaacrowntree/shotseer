# Job 6: hand off to Lightroom Classic (and back)

Reviewer J6. Code: `siftshot-wt/REVIEW` at main 92063b1. Evidence is the code, ADR 0005, `docs/research/lightroom-xmp.md`, ROADMAP, the plan and the Linux UI screenshots in `shots-1fbd264` (`shots-92063b1` had not appeared yet). I did not run the app. Findings already in other reviews are cited, not repeated: mac-review M9, M24, M25, M28, the exFAT AppleDouble note and the `.lrcat-wal` note; ui-review #6; best-in-class G15.

## 1. Steps as a Lightroom user expects them

**A. New shoot: cull in Siftshot, then edit in Lightroom**
1. Learn that Siftshot talks to Lightroom, and how (sidecars, catalog, plugin?), without reading docs.
2. Cull: P/X/U, stars, colour labels, a few crops or exposure tweaks, dust, keywords.
3. See at a glance that each photo's choices are saved where Lightroom will find them, or why they aren't (JPEG/HEIC, read-only drive, an error).
4. Import into Lightroom (Add, in place). The flags, stars, labels, crops and keywords show up.
5. Know which things don't carry over, or carry only approximately (tone maths, white balance without an as-shot value, suggested ★ picks, AI tags).

**B. A photo that is already in Lightroom**
6. Change a flag or star in Siftshot on a photo Lightroom already has.
7. Be told what to do in Lightroom: Metadata > Read Metadata from Files, or the "metadata changed on disk" badge.
8. Be warned before Siftshot does anything that could replace catalog-only Lightroom work. With "Automatically write changes into XMP" off, a new sidecar plus Read Metadata wipes catalog-only edits.
9. A button for "write sidecars for this day / selection / library now" (⌘S / Ctrl+S, as in Lightroom).

**C. Back from Lightroom**
10. Rate or flag in Lightroom, then reopen Siftshot. The grid shows Lightroom's values, or at least says it disagrees.
11. When both sides changed, know which one wins.

**D. Adopting Siftshot on a library Lightroom already manages**
12. Point Siftshot at the existing folders. Five years of stars, picks and labels appear.
13. File operations in Siftshot (Tidy merge, segment rename) keep Lightroom's catalog pointing at the files.
14. Pick the catalog once, in Settings, even when it isn't in `~/Pictures/Lightroom`.

## 2. Walkthrough (what Siftshot actually does and says)

**Discovering the feature.** The only sign in the UI is two checkboxes in Settings → General, between "Eject the card" and the tethering options: "Write flags and edits to Lightroom sidecars (.xmp)" (on by default) and "Include AI tags as Lightroom keywords (under "siftshot")" (`SettingsSheet.svelte:52-53`). Unlike their neighbours, they have no hint line. The label undersells what they do: stars, colour labels, keywords, IPTC, lens-profile flags and dust heal circles are written too (`src/xmp/mod.rs:4-12`, 706-800). Nothing says when a sidecar is written (on every key press, `library::set_flag` → `xmp::after_change`), where it goes (beside the RAW), which files get none, or that Lightroom needs 13.2 or later to read flags. The loupe and Develop panel (`07c-develop.png`) show "ARW + JPG" and "Show in folder", with no sign of a sidecar or a link to Lightroom. Neither the first-run screen (`01-first-run.png`) nor the import flow mentions Lightroom.

**Culling (A2–A3).** The write-through itself works well: atomic, byte-preserving, it keeps an existing `.XMP` spelling, and it uses the RAW of a RAW+JPEG pair (marks are keyed on `shot.thumb` = primary = RAW). But the user can't see any of this:
- **Failures go to stderr only:** `after_change` → `eprintln!("warning: Lightroom sidecar … not updated")` (`src/xmp/mod.rs:1223-1233`). A read-only drive, a sidecar Lightroom has locked on Windows, or an unparseable sidecar all fail silently in the app. The flag still shows as saved.
- **"Kept: Lightroom's" outcomes:** these are invisible in the app. The CLI prints them.
- **JPEG/HEIC/TIFF-only shots:** silently skipped (`target_in` → `Skip`). A phone or JPEG-only shooter flags 300 photos and nothing reaches Lightroom, with no word in the UI. The CLI dry run is the only place that explains it ("Lightroom reads JPEG/HEIC/TIFF metadata only from inside the file…").

**Import into Lightroom (A4).** This is correct for new shoots: Lightroom reads `<stem>.xmp` at import. The ROADMAP still lists the "XMP in Lightroom" check (ROADMAP:7) as not done: the mapping has never been checked in a real Lightroom. A user can't tell that "approximate" tone and white balance are expected. Lens profile (`LensDefaults`) and heal circles carry over with no mention anywhere.

**A photo Lightroom already has (B6–B9).** This is the risky path, and the app handles it silently:
- The sidecar write is on by default and fires for every photo, whether or not it is in the catalog. Siftshot already reads the catalog read-only for Tidy (`lightroom::Catalog::contains`), but never for this.
- If the owner's setting (auto-write off, per the research note) applies and the photo has no sidecar, Siftshot creates one with only its own fields. The next Read Metadata from Files can replace catalog-only Lightroom edits, keywords and ratings, and whether a flag-only sidecar resets develop settings is unverified (`lightroom-xmp.md` "Next"). The safe order ("Save Metadata to Files first") appears only in the CLI's `--dry-run` footer (`src/cli/xmp.rs:37-41`). The app never shows it.
- There is no in-app refresh. The toggle doesn't backfill either: turning it on later leaves every earlier pick without a sidecar until `siftshot xmp <dir>` is run in a terminal. Both are known (ROADMAP:45; M24 ⌘S in A2), but no UI entry point exists today.

**Back from Lightroom (C10–C11).** There is no reverse path at all. Siftshot never reads `xmpDM:pick`, `xmp:Rating` or `xmp:Label` from sidecars, and never reads `Adobe_images.pick`/`rating`/`colorLabels` from the catalog. `load_flags`/`load_ratings`/`load_labels` read only `.siftshot/*.json`, and `rg Rating src` outside `src/xmp` finds nothing. So:
- A photo rated ★★★★★ in Lightroom shows no stars in Siftshot. The Picks filter and smart collections ignore Lightroom's picks.
- **Conflicts:** pressing a key in Siftshot is `Force`, so Siftshot overwrites Lightroom's sidecar value, which it never showed the user. When Lightroom has since rewritten a value (auto-write on, or Save Metadata), the marker no longer matches. Siftshot then keeps Lightroom's value and never says so: Siftshot shows Pick, Lightroom shows unflagged, and the two stay apart. This is the trap Narrative documents for its own users ("If you save metadata from Lightroom after rating in Narrative, the ratings you did in Narrative will be overwritten" [N1]).
- The merge rules (which side wins) are only in ADR 0005 and the research note. The UI never states them.

**Adopting Siftshot on a Lightroom library (D12–D14).**
- The existing stars, picks and labels don't appear (see above). The new user's first impression is that Siftshot lost five years of culling.
- **Catalog location:** only `~/Pictures/Lightroom/*.lrcat` and `X:\Lightroom\` on each Windows drive are searched (`config::find_lightroom_catalogs`). Settings has no catalog field and no Browse button (`Settings.lightroom` exists in config but has no UI). Tidy shows a select with just the catalogs it found, or "No Lightroom catalog found" with no way to add one (`TidyView.svelte:39-45`).
- **Segment rename:** renaming a segment (tether bar, `segments::rename`) passes `s.lightroom` only. Unlike Tidy it has no "the one catalog found" fallback, and since nobody can set `s.lightroom` in the UI it is always `None`. A rename of photos Lightroom has imported therefore moves the folder without relinking, and Lightroom shows them as missing (`app/src/tether.rs:252`, `src/segments.rs:157-167`). Tidy gets this right: backup, the lock check and Undo restores the catalog.
- **Lock check:** Tidy's "Lightroom is open. Quit it before merging." is clear and well placed. The WAL caveat is mac-review's.

**Windows and macOS.** The behaviour is the same on both. Differences: ⌘S is unbound on the Mac (M24), and the Ctrl+S equivalent on Windows is unbound too. The Lightroom catalog default folder (`~/Pictures/Lightroom`) is right on both. Windows also checks drive-root `X:\Lightroom`, but neither OS lets you pick a catalog. On shared exFAT drives the AppleDouble risk applies to `.xmp` writes from the Mac (mac-review, lens 2).

**Comparison.**
- *Photo Mechanic* reads and writes XMP sidecars for RAWs by default, and says so in its IPTC/XMP preferences pane: what it reads, what it writes, sidecar case, and colour class ↔ label sync [P1]. It reads back ratings that Lightroom or Bridge wrote, so the round trip is symmetric.
- *Aftershoot* has an explicit **Rewrite Metadata** action for an already-culled album, plus step-by-step in-product/help guidance: turn on auto-write in Lightroom and Ctrl/⌘+S before handing over, then Read Metadata from File [A1]. On the way in, it keeps the stars and colours Lightroom or Capture One wrote [A2].
- *Narrative Select* "ships" to Lightroom: stars and colour labels transfer. Its help pages warn about the order problem above and document which marks Lightroom can't see [N1][N2].
- Siftshot's writer is technically stronger than all three: byte-preserving merge, ownership markers, crop geometry, heal circles. But it is the only one with no visible action, no read-back and no warning.

## 3. Findings

| id | sev | problem | evidence | fix | stream |
|---|---|---|---|---|---|
| J6-01 | **High** | No read-back: Lightroom's picks, stars and labels (sidecar or catalog) never appear in Siftshot. An existing Lightroom user's library looks unculled, and filters/collections ignore Lightroom's work. | `library::load_flags/ratings/labels` read only `.siftshot/*.json`; no reader of `xmpDM:pick`/`xmp:Rating`/`xmp:Label` outside the writer | On indexing a day, read the sidecar's pick/rating/label when Siftshot has none (Lightroom's value, not marked `siftshot:`), plus an optional one-time "Bring in ratings from Lightroom" that reads `Adobe_images` read-only. When both sides set a value and they differ, show a small "Lightroom: ★★★" badge in the inspector instead of guessing. | new (LIB) |
| J6-02 | **High** | Sidecars are created for photos already in the catalog with no warning. With auto-write off, Read Metadata from Files can then replace catalog-only Lightroom work. The safe order appears only in the CLI dry-run footer. | `xmp::after_change` (default on, no catalog check); `src/cli/xmp.rs:37-41`; `lightroom-xmp.md` "Trying it" / "Next" | Use the known catalog (`Catalog::contains`, read-only). The first time a write targets a photo Lightroom already has, show a one-time sheet: "Lightroom already has these photos. Before reading Siftshot's changes there, run Metadata > Save Metadata to Files in Lightroom." It has "Write anyway" and "Only for new photos" choices, and the choice is remembered. Also do ROADMAP:44 (CLI warning) and run the ROADMAP:7 real-Lightroom check before default-on ships. | new + ROADMAP:44 |
| J6-03 | **High** | Sidecar write failures and "kept: Lightroom's" outcomes are invisible in the app. The user believes Lightroom will see a pick it won't. | `src/xmp/mod.rs:1223-1233` (`eprintln!` only); `Merged.kept` never returned to the frontend | Have `set_flag/rating/label/save_edit` return a sidecar outcome (`written`, `kept_lightroom`, `skipped(reason)`, `failed(err)`). Show failures as a toast with the reason, and "Lightroom's value kept" in the inspector. Count it in a day-level status (J6-05). | new (A2 owns the mark commands) |
| J6-04 | **High** | No in-app way to write sidecars for a day, selection or library. Turning the toggle on later doesn't backfill. ⌘S / Ctrl+S (Lightroom's Save Metadata) does nothing. | ROADMAP:45; mac-review M24; `refresh` is used only by the CLI | Add "Save metadata to files" (⌘S / Ctrl+S) for the selection, and in the day header "Write Lightroom sidecars for this day". It shows the dry-run summary first ("12 create, 3 update, 2 kept Lightroom's, 40 JPEG-only skipped"), then writes. Offer the same over the whole library right after the toggle is switched on. | A2 (keys) + new (button), ROADMAP:45 |
| J6-05 | Med | Nothing in the grid, loupe or inspector shows whether a photo's choices reach Lightroom. JPEG/HEIC-only shots are skipped silently. | `target_in` Skip; screenshots `07-viewer`, `07c-develop`; no xmp wording in the frontend outside Settings | Add an inspector line "Lightroom: sidecar up to date · DSC0001.xmp" / "Lightroom can't read sidecars for JPEG/HEIC; flags stay in Siftshot" / "Not written: <error>". Add a quiet day-header chip "Lightroom: 120 written, 40 not possible". | new (G / inspector) |
| J6-06 | Med | The Settings label undersells the feature and explains nothing: it says "flags and edits", but stars, labels, keywords, IPTC, lens profile and dust are written too. There is no hint, no "when", no "LrC 13.2+ for flags", and the import side ("Read Metadata from Files") is never mentioned. | `SettingsSheet.svelte:52-53` (no `.hint`, unlike neighbours) | Make it a "Lightroom Classic" group (M28 suggests a tab): "Save picks, stars, labels, keywords and edits beside each RAW as a .xmp sidecar, as you make them. Lightroom reads them when you import; for photos it already has, use Metadata > Read Metadata from Files (Lightroom Classic 13.2+ for flags)." Add a "What carries over" disclosure: crop and lens profile exact, tone approximate, white balance needs Lightroom's as-shot value, suggested ★ not written. | new (G settings) |
| J6-07 | Med | There is no way to choose the Lightroom catalog. Detection covers only `~/Pictures/Lightroom` and `X:\Lightroom`, and `Settings.lightroom` has no UI. Tidy says "No Lightroom catalog found" with nothing to click. | `config::find_lightroom_catalogs`; `TidyView.svelte:39-45`; `config.rs:47` | Add a catalog row in Settings (Lightroom group): the detected catalogs, "Choose…" (.lrcat picker) and "None". Persist the choice in `Settings.lightroom`, and give Tidy a "Choose…" too. | new (G settings) |
| J6-08 | Med | A segment rename never relinks the Lightroom catalog unless the setting from J6-07 is set by hand. Lightroom then shows the photos as missing. Tidy has a single-catalog fallback, rename doesn't. | `app/src/tether.rs:252`, `src/tether.rs:308` pass `s.lightroom` only; `segments::rename_folder` | Use the same resolution as Tidy (setting, else the single detected catalog) in a shared helper. When a catalog holds these photos and Lightroom is open, show the existing bail message ("Quit Lightroom, then rename again") as a toast with Retry. | C2 (tether) / new helper |
| J6-09 | Med | Which side wins is never stated in the UI. A key press in Siftshot overwrites a Lightroom value it never displayed (`Force`). If Lightroom rewrites the sidecar later, Siftshot keeps Lightroom's silently, and the two apps disagree indefinitely. | `xmp::simple` (`force` vs `owned`); ADR 0005 §3 | Once J6-01 exists, show Lightroom's current value before overwriting, with a one-line toast "Lightroom had ★★★; now ★★★★★ (Undo)". In the J6-04 summary, list "kept Lightroom's" items with a "Use Siftshot's" action that forces the write. | new |
| J6-10 | Low | A flag or star change on a cropped or spotted photo decodes the photo at 1600 px on the writer thread (`frame_of`) just to rewrite the sidecar, so later marks queue behind it. | `Library::want` → `frame_of` when the edit has a crop or spots; `after_change` reloads every library JSON per key press | Cache the frame (aspect, orientation) in the catalog record, and load the library maps once per batch. | new (perf) |
| J6-11 | Low | The AI-keywords toggle says "under "siftshot"" but doesn't say they are suggestions that Siftshot replaces on refresh, or how to remove them in Lightroom (the `siftshot` keyword). | `SettingsSheet.svelte:53`; ADR 0005 §2 | Add a hint: "Suggestions from the local AI, kept under the keyword 'siftshot' so you can filter or delete them in Lightroom in one go." | G settings |
| J6-12 | Low | When Lightroom-facing work does go well (Tidy relink), it's reported, but sidecar activity never is. There is no log a user can open to see what was written. | Tidy summary vs no XMP log | Write each sidecar outcome to the app log, and link it from the J6-04 summary and the error toast. | new |

## 4. Top 3 changes

1. **Make the handoff visible and safe:** ⌘S / Ctrl+S "Save metadata to files" and a day-header "Write Lightroom sidecars" button (dry-run summary first), plus a per-photo Lightroom status line in the inspector that covers failures and JPEG/HEIC skips. Fold in the one-time "Lightroom already has these photos: Save Metadata to Files there first" warning, driven by a read-only catalog check (J6-02, J6-03, J6-04, J6-05).
2. **Read Lightroom's marks back:** pick, rating and label from existing sidecars, plus a one-time import from the catalog, and show the conflicts. This is what makes Siftshot usable on a library Lightroom already manages, and it gives "which wins" a visible answer (J6-01, J6-09).
3. **A "Lightroom Classic" group in Settings:** catalog chooser, an honest toggle label with "what carries over", and Read Metadata instructions. Segment rename should use the same catalog resolution as Tidy (J6-06, J6-07, J6-08).

## Sources
- [P1] Camerabits, IPTC/XMP Preferences: https://docs.camerabits.com/en/support/solutions/articles/48001146198 ; Photo Mechanic prefs PDF: https://home.camerabits.com/wp-content/uploads/2021/05/Photo_Mechanic_prefs.pdf
- [A1] Aftershoot, Edits can't be seen in Lightroom Classic (Rewrite Metadata; Read Metadata from File): https://support.aftershoot.com/en/articles/9357264-edits-can-t-be-seen-in-lightroom-classic
- [A2] Aftershoot, Keep stars/colours from Lightroom or Capture One: https://support.aftershoot.com/en/articles/9190048-how-do-i-keep-my-stars-colors-when-i-bring-my-images-from-lightroom-or-capture-one
- [N1] Narrative, Syncing metadata between Lightroom Classic and Narrative Select: https://help.narrative.so/en/articles/7337388-syncing-metadata-between-lightroom-classic-and-narrative-select
- [N2] Narrative, Lightroom can't see tags/reject labels: https://help.narrative.so/en/articles/7337393 ; ratings not appearing: https://help.narrative.so/en/articles/9333891-why-are-my-ratings-or-edit-styles-not-appearing-inside-of-lightroom
- Adobe, Metadata basics and actions (Read Metadata from File): https://helpx.adobe.com/lightroom-classic/help/metadata-basics-actions.html
