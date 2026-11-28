# Job 9: Tidy the library and reclaim space

Reviewer: job walk-through, first-time user, no docs. Code at `siftshot-wt/REVIEW` (main 92063b1); screenshots
`shots-1fbd264/10-tidy-plan.png`, `11-tidy-done.png` (no `shots-92063b1` existed at review time). Read-only; nothing run.
Existing items cited, not repeated: UI review R-numbers and "tidy summary contradictions" (ui-review-2026-11-26.md:69),
best-in-class G5 (thumb cache unbounded), G7 (verify reads page cache), G15 (no near-dup finder), mac-review M18/M19.

## 1. Steps as the user expects them

1. **Find the mess.** "Where are my old card dumps and stray folders?" Either the app finds them, or I point it at a
   folder or drive ("Add folder to tidy…", or drag one in).
2. **See the plan before anything moves.** Per folder: how many photos/clips, what moves where, what is a duplicate,
   what stays, how much space each choice frees, whether the move copies across drives.
3. **Run it, watch it, stop it.** Progress with a Cancel.
4. **Check the result.** "Your 1,240 photos are now in 38 day folders" with a link to those days *in the app*, and a
   plain list of what was left behind and why (clips, duplicates, errors).
5. **Undo, any time later.** From the same place, or a history of tidy-ups.
6. **Deal with what was left behind.** Exact duplicates: review and send to Trash/Recycle Bin. Clips in old dumps:
   bring them in too.
7. **Find near-duplicates across the library**, review each group side by side with a suggested keeper, send the
   rest to Trash.
8. **Delete rejects safely**: "Move 312 rejects to Trash (4.1 GB)" for a day or the whole library, Lightroom told.
9. **See what takes space**: photos vs clips vs exports vs Siftshot's own caches vs components/models, per drive.
10. **Clear caches / remove components** with sizes shown.
11. **Move the library to a bigger drive** with everything (flags, edits, AI index, ledger, Lightroom paths) following.
12. Throughout: never lose an original. Every delete goes to the OS Trash; every move is undoable; the app says
    which of delete / move / keep it is about to do, in those words.

## 2. Walkthrough (what actually happens)

**Entry.** On start `tidy.find()` (`state.svelte.ts:221`) runs `find_old_imports` (`app/src/tidy.rs:39`): it walks the
library's parent, `Photos`/`Pictures`/`DCIM` at each drive root and the OS Pictures folder, depth ≤ 4, for folders
named like `DCIM`/`100MSDCF` (`src/merge.rs:23`). Only if it finds one does a "Tidy up › Old imports (N)" section
appear in the sidebar (`Sidebar.svelte:61`, `hidden={!dumps.length}`) and the "Old imports…" menu item enable
(`Titlebar.svelte:14`). A messy folder named `Japan trip`, `Mum's phone` or `Desktop/sort later`, or any dump deeper
than 4 levels or on a drive without a `Photos`/`Pictures` folder, is invisible, and there is no way to add one: the
backend takes `named` folders (`plan_old_imports(… named …)`, `merge::plan_merge_named`) but the UI always passes `[]`
(`tidy.svelte.ts:41`). A user who doesn't already have a dump in a guessed place never learns Tidy exists.

**Plan screen** (10-tidy-plan.png). Lede: "These folders came straight off a camera card. Siftshot can merge them into
your library by shot date, put exports beside it, and leave exact duplicates where they are." Library/Exports paths,
Lightroom catalog picker, a checkbox list of dump paths, "Check what would move". After the check, three cards:
"3 originals → 1 day folder in the library · 18 MB · moved in place", "0 exports → Exports · 0 MB", "0 exact
duplicates stay where they are · 0 MB you can delete later", plus a collapsed "Examples of where files go" (8 samples).
Good: dry-run first, the per-dump breakdown, free-space check, Lightroom-open guard, catalog backed up first.
Gaps a first-timer hits:
- "moved in place" vs "X copied from other drives" (`TidyView.svelte:69`). Cross-drive items are **copied, then the
  original is deleted** (`plan.rs:948`, `merge.rs:286`): the word "copied" tells the user their old drive keeps a copy.
  It doesn't.
- The verify setting decides whether that delete follows a checksum or only a size check (`merge.rs:297`,
  `o.verify` from Settings); the Tidy screen never mentions it. And G7: even "verify" reads the page cache.
- Merged originals skip the backup drive (`merge.rs:224`, `backup: None`) though imports from a card go to it. A dump
  on drive B merged into library A leaves exactly one copy, silently.
- Clips: `videos: None` (`merge.rs:225`); per-dump line says "N videos stay" and nothing else: no reason, no next step.
  The dump folder then can't be removed (non-empty) and stays in a half-tidied state. Old Sony dumps are often
  half clips (`PRIVATE/M4ROOT`).
- "Duplicates" is never defined on the plan screen (it means same name, size, shot time and content, or already in
  the library by BLAKE3). "you can delete later": nothing in the app can.
- Wording: "originals", "files", "exports", "merge" vs D10 vocabulary (photos and clips; file counts only in details).
  "Merge" reads like "merge two photos"; Lightroom users say "move" or "import (move)".

**Confirm.** "Merge N files? Originals move into the library by shot date and exports move beside it. Duplicates stay
where they are. Every move is logged so you can undo it." Good, but it doesn't say the cross-drive originals are
deleted from the old drive after copying, and doesn't name the free space gained on that drive.

**Running.** Progress bar "Merging N / M originals" with the current file. No Cancel (the backend checks
`progress.cancel`, `merge.rs:346`; nothing in the UI sets it). Leaving the view is allowed; coming back works only
while the sidebar item still shows.

**Done** (11-tidy-done.png). "3 files merged" with "Open library" (opens the OS file manager, not the days in the app)
and a ghost "Undo merge". The header now reads "0 camera folders found" over a lede that still says "These folders
came straight off a camera card", an empty bordered list box, and nothing about where the photos went (which days),
what stayed (clips, duplicates) or how much space was freed. If some files failed: "N left in place (see log)", but
there's no button to the log, and the log (`<library>/.siftshot/merge-*.tsv`) records only moves, not errors
(`merge.rs:350-356`), so "see log" points at nothing useful.

**Undo.** The "Undo merge" button runs at once, no confirm (`tidy.svelte.ts:63`). It moves everything back and
**restores the Lightroom catalog from the pre-merge backup by overwriting it** (`merge.rs:438`): every Lightroom edit,
keyword, collection and import made since the merge is lost, and the UI promised "Undo restores it" without saying so.
Worse, after a successful merge the dumps are gone, so `old.dumps` is empty, the sidebar section hides and the menu
item disables; once the user clicks anywhere else **the Undo button is unreachable for good** (the job object survives
only in memory; a restart also loses it). The log tells CLI users `siftshot merge --undo "<log>"`; the GUI has no list
of past tidy-ups.

**Duplicates and near-duplicates.** Exact duplicates found by the merge are left in place with no review or delete
step. Library-wide near-duplicates exist in the backend (`app/src/find.rs:124` `near_duplicates`,
`src/ml/dupes.rs`: 2-minute window, cosine ≥ 0.95, best by cull score) and the CLI (`siftshot similar --duplicates`),
but no screen calls the command (LIB UI pending; plan row 303). Exact duplicates inside the library (renamed copies,
re-imports) aren't surfaced at all. The near-dup "best" is chosen by cull score only; a group whose members carry the
user's picks/stars/edits/keywords would need those merged or at least shown (Apple Photos merges metadata into the
kept copy).

**Deleting rejects.** Impossible. Rejects can be flagged, filtered, dimmed (`DayView.svelte`, `Tile.svelte:95`), and
written to XMP for Lightroom, but there is no "Delete rejects", no Trash route, and no `trash` crate in the workspace.
The no-shortcut-delete rule (ui-decisions D4, CLAUDE.md) is right; the absence of *any* explicit delete is not: the
"Rejects" filter is a dead end for reclaiming space, and a user who also doesn't use Lightroom has no way to finish
the cull. The only delete in the app is Sync's "free travel copies" which calls `std::fs::remove_file` (permanent,
`src/sync.rs:1634`), after a re-check on the main library: safe in intent, but not recoverable from the OS Trash.

**What takes space.** Nothing reports it. Library view shows "N shots · N days" (`LibraryView.svelte:25`), no bytes;
the Components sheet shows only download sizes for pending installs (`ComponentsSheet.svelte:12`), not installed size,
and has no Remove. Caches: thumbnails `<cache>/siftshot/thumbs` (unbounded, G5), storyboards
`<cache>/siftshot/storyboards` (`app/src/media.rs:304`), `cull-v4.json`; plus the per-library `.siftshot/vectors.f16`
and the catalog JSONs. None is shown or clearable in the UI; Settings has no Storage section. On Windows
`dirs::cache_dir()` is `%LOCALAPPDATA%`, so thumbs sit in `%LOCALAPPDATA%\siftshot\thumbs` beside components (the
folder the installer must never touch): fine, but a user hunting disk use in Explorer sees one big `siftshot` folder.

**Moving the library to a bigger drive.** Settings › Destination is a folder picker (`StreamPreset.svelte:14`). Picking
a new folder only repoints the setting: nothing is moved, the old days vanish from the sidebar, the new location shows
"Nothing in photos yet". A user who copies the folder first in Finder/Explorer gets everything that lives in
`.siftshot/` (ledger, flags, edits, vectors) *if* hidden folders copy (they do by default), but loses the thumbnail
cache (keyed by path, G5), and Lightroom still points at the old drive. Nothing in the UI says any of this. Tidy, by
contrast, already knows how to move files with verification, a log, undo and Lightroom relinking: the same engine
could do "Move library…".

### Comparison (from product knowledge; best-in-class doc refs where they exist)

- **Lightroom Classic**: Delete asks "Delete from Disk" vs "Remove" (catalog only); Delete from Disk goes to the OS
  Trash / Recycle Bin; "Delete Rejected Photos…" (Photo menu) does the same for all rejects in the current view.
  15.4 groups exact duplicates, renamed too, into stacks ([8] in best-in-class). Siftshot has neither delete route.
- **Apple Photos**: every delete goes to Recently Deleted for 30 days; the Duplicates album merges each set,
  keeping the highest quality and combining metadata ([23b]). Siftshot's near-dup backend has no review screen and
  no metadata merge.
- **Excire Foto / Photo Sweeper / Gemini**: a duplicate screen with a similarity slider, side-by-side compare, an
  auto-selected keeper with its reason, "select all but best", the total size to free, and Trash (never permanent
  delete) as the action.
- **Space**: macOS Storage and Gemini both lead with "how much you'll free"; Lightroom shows cache size and
  "Purge Cache" in Preferences › Performance. Siftshot shows neither.

## 3. Findings

| id | sev | problem | evidence | fix | stream |
|---|---|---|---|---|---|
| J9-01 | Critical | Undo is lost as soon as the user leaves the done screen: dumps are gone, so the Tidy item hides and the menu item disables; the job lives only in memory (restart loses it). The only GUI undo of a multi-thousand-file move becomes unreachable. | `Sidebar.svelte:61` `hidden={!dumps.length}`; `Titlebar.svelte:14`; `tidy.svelte.ts` job in memory; 11-tidy-done.png "0 camera folders found" | Keep "Tidy up" visible always (G is merging it into one item: make it unconditional). Add a "Past tidy-ups" list read from `<library>/.siftshot/merge-*.tsv` with date, count and Undo per log, newest first. | G (+ new command `list_merges`) |
| J9-02 | High | Undo overwrites the Lightroom catalog with the pre-merge backup: everything done in Lightroom since the merge is lost, and the plan card says "Undo restores it" as a promise. | `merge.rs:438` `fs::copy(&b, &c)`; `TidyView.svelte:72` | Undo relinks in reverse (the relink map is in the log) instead of restoring; if restore stays, confirm with "Lightroom changes since <time> will be lost" and keep a backup of the current catalog first. | new (merge) |
| J9-03 | High | Cross-drive "copied" is a move: the original on the old drive is deleted after the copy. The plan says "X copied from other drives". | `TidyView.svelte:69`; `plan.rs:948`, `merge.rs:303` | Say "X moved from <drive> (copied, checked, then removed there)". Put the same line in the confirm. Offer "Copy, keep the originals" for cross-drive dumps. | G (copy) + new (option) |
| J9-04 | High | Merged originals never go to the backup drive, and with Verify off the cross-drive delete follows only a size check. Merging from drive B can leave a single copy silently. | `merge.rs:224` `backup: None`; `merge.rs:297`; Settings `set-verify` | Use the photo preset's backup like import does; always checksum before deleting a source in Tidy regardless of the import Verify switch (and G7's true re-read). Show "Backed up to <drive>" on the done screen. | new (merge), B2 for G7 |
| J9-05 | High | No way to delete anything to reclaim space: no Delete rejects, no delete for the exact duplicates Tidy reports ("you can delete later"), no near-dup delete. The Rejects filter and the duplicate count are dead ends. | rg: no trash/delete in frontend; no `trash` crate; `TidyView.svelte:70` | Add explicit, menu/button-only "Move N rejects to Trash (X GB)…" (day, selection, whole library) and "Move duplicates to Trash" on the Tidy result, via the `trash` crate (Recycle Bin / Finder Trash: both OSes). Confirm lists counts, bytes, Lightroom effect; carry PER_PHOTO data and remove ledger entries; undo toast "Put back". Never a key (D4 stands). | new (DEL) |
| J9-06 | High | Near-duplicates have a backend and CLI but no screen; the keeper is cull score only and ignores the user's own picks/stars/edits. | `app/src/find.rs:124`; `ml/dupes.rs:100`; plan row 303 | LIB UI: groups side by side with keeper badge and reason, "keep this one" override, prefer a shot the user picked/rated/edited, space to free per group and total, action = Trash (J9-05) with marks merged into the keeper. Include exact library duplicates (BLAKE3 ledger) in the same screen. | LIB |
| J9-07 | High | Tidy only finds folders named like camera dumps in guessed places; no way to add a messy folder or drive. Users without such a dump never see Tidy at all. | `merge.rs:23,33` (depth 4, names); `tidy.rs:14`; `tidy.svelte.ts:41` passes `named: []` | "Add a folder to tidy…" button (and accept G's folder drop) that feeds `named` (the backend already supports it: day folders take the folder's name). Keep "Tidy up" in the sidebar even with 0 found, with an empty state that explains it. | G (entry) + tidy view |
| J9-08 | Medium | "N left in place (see log)": no link to a log, and the merge log doesn't record errors. | `TidyView.svelte:89`; `merge.rs:350-356` | List the failed files with reasons on the done screen (like B2's import failures: Copy list, Save log); write errors to the log as `# error` lines. | G + merge |
| J9-09 | Medium | Clips in dumps are left with "N videos stay" and no reason or next step; the dump folder can't be removed. | `merge.rs:225` `videos: None`; `TidyView.svelte:52` | Plan clips into the video library like import does (Videos preset); until then, "12 clips stay: Tidy doesn't move clips yet. Import them from the folder: [Import…]". | new (merge) |
| J9-10 | Medium | Done screen doesn't say where things went or what's left: header "0 camera folders found" over the "These folders came straight off a camera card" lede, an empty list box, "Open library" opens the OS file manager. | 11-tidy-done.png; `TidyView.svelte:33-35,85-90` | Result block: "1,240 photos now in 38 days (Jan 2019 – Mar 2021) [Show in library]", "Left where they were: 40 duplicates (1.1 GB) [Review…], 12 clips", "Freed on <drive>: X GB". Hide the empty list and lede after done. | G (tidy summary) |
| J9-11 | Medium | Undo has no confirmation although it moves every file back and restores the catalog. | `TidyView.svelte:90`, `tidy.svelte.ts:63` | Confirm: "Move 1,240 photos back to their old folders and restore Lightroom to <time>?" | G |
| J9-12 | Medium | No Cancel while merging (backend supports it). | `merge.rs:346`; `TidyView.svelte:80-82` | "Stop" button sets `progress.cancel`; result says "Stopped: 600 moved, Undo puts them back". | G + new command |
| J9-13 | Medium | No storage view: library bytes (photos vs clips vs exports), caches (thumbs, storyboards, cull, vectors) and installed components are never shown, and nothing can be cleared or removed. | `LibraryView.svelte:25`; `ComponentsSheet.svelte:12`; `thumbs.rs:134`, `media.rs:304`, `cull.rs:468` | Settings › Storage: per library photos/clips/exports with free space on the drive; "Siftshot's caches X GB [Clear]" (rebuilt on demand, ADR 0001); thumbnail cap setting (H); components with installed size and [Remove] (feature degrades per ADR 0001). | H (cap) + new (Storage) |
| J9-14 | Medium | Moving the library to a bigger drive is a bare folder picker: nothing moves, the library looks empty, thumbs orphan, Lightroom isn't told. | `StreamPreset.svelte:14-16`; G5 | When the destination changes on a library with days: ask "Move the library there / Use the new folder as it is / Cancel". "Move" reuses the merge engine (verify, log, undo, Lightroom relink) and carries `.siftshot/`. | new |
| J9-15 | Low | Vocabulary: "originals", "files", "exports", "Merge" vs D10 (photos and clips; file counts in details). "duplicates" undefined. | `TidyView.svelte:19-24,35,68-70` | "Move 1,240 photos into your library"; button "Move photos"; tooltip/line: "Duplicate = the same picture, byte for byte, already in your library or in another folder here." | G |
| J9-16 | Low | Sync's "Delete N files" deletes permanently (not via Trash). It re-checks the main library first, but a user's expectation of Recycle Bin/Trash isn't met. | `src/sync.rs:1634`; `SyncView.svelte:134` | Use the same Trash route as J9-05, or say "deleted permanently" in the button's confirm. | sync / DEL |

## 4. Top 3 changes

1. **Make Tidy's undo durable and honest** (J9-01, J9-02, J9-11): Tidy always in the sidebar, a "Past tidy-ups" list
   from the merge logs with Undo each, a confirm, and a reverse relink instead of overwriting the Lightroom catalog.
2. **One safe delete route, via the OS Trash** (J9-05, J9-06, J9-16): "Move rejects to Trash", "Move duplicates to
   Trash" (Tidy leftovers, exact library duplicates) and LIB's near-duplicate review screen, all explicit buttons with
   counts, bytes and an undo toast; never a shortcut.
3. **Say exactly what happens to each original, and protect the only copy** (J9-03, J9-04, J9-10): "moved from
   <drive> (copied, checked, removed there)", backup drive honoured, checksum always before removing a source, and a
   result screen that says where photos went, what stayed and how much space was freed. Pair with a Settings ›
   Storage view (J9-13) so "reclaim space" has a starting point.
