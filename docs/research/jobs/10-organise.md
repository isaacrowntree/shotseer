# J10: Organise the library for the long term

Reviewer 10 of 14. Snapshot: `siftshot-wt/REVIEW` at main 92063b1. Screenshots: `shots-1fbd264` (`shots-92063b1` didn't
exist when this was written). Read-only review. File references are repo-relative.

In flight, so not reported as missing: LIB UI wiring (Collections in the sidebar, keywords/IPTC editor in the
Inspector, phrase search, Find similar), PEOPLE, and G navigation (day number in the tree, breadcrumb, context menus).
Where those designs, as written, still won't satisfy the job, the finding says so.

## 1. Steps as a first-time user expects them

A photographer coming from Lightroom Classic, Apple Photos or Photo Mechanic expects to:

1. **Name the shoot at import**: "Fiesta del Sol", plus creator and copyright applied to every photo (LrC Import ›
   Apply During Import › Metadata preset; Photo Mechanic's IPTC Stationery Pad at ingest).
2. **Rename a day later**, from the day's title, the date tree or the day card (LrC Folders panel › right-click ›
   Rename; Finder/Explorer habits), and trust that flags, stars, edits, search and Lightroom keep up.
3. **Split a day into parts** ("01 Ceremony", "02 Portraits", "03 Reception") after a card import, not only while
   tethering.
4. **Add keywords and captions** to a selection, with autocomplete from the keywords already used and a keyword list
   with counts to filter by (LrC Keywording and Keyword List panels).
5. **Tag people** by name and find them.
6. **Make collections**:
   - a hand-picked album for a client (LrC collection, Apple Photos album; add with B or by dragging);
   - a "Portfolio" set;
   - smart collections such as "5★ portraits 2026" (LrC smart collection: rating ≥ 5 AND keyword contains "portrait"
     AND capture date in 2026; Apple Photos smart album).
7. **Find it all again** by keyword, caption or person in the search box, with or without AI.
8. **Know it's safe in files**: sidecars, folder names and `.siftshot/` travel with the drive, survive sync to the
   main machine, and show up in Lightroom without re-keywording.

## 2. Walkthrough

**Naming at import: works for new days.** Each new day gets a "Name (optional)" field, and a chip shows the folder it
will make (`ImportView.svelte:80-82`; screenshot `02-import.png`: "→ 2026/2026-11-08 Fiesta del Sol"). The name
becomes the folder, so it lives in the filesystem, the best place for it. The library home and the tree show it
(`05-library.png`, `06-day.png`). Gaps:

- A day that already has a folder shows a read-only chip. "Existing folders are kept as they are"
  (`plan.rs:525`, `ImportView.svelte:77-79`).
- One name per date: a two-day festival needs the name typed twice.
- No creator, copyright or caption can be set at import (J10-14).

**Renaming a day afterwards: not possible in the app.** The DayView title is static text (`DayView.svelte`, toolbar
`<h1>`). There's no rename command: `main.rs` registers only `segment_rename`. The tidy CLI's `--name-days` renames only
unnamed days, from export shoot names.

So the user goes to Finder or Explorer ("Open folder" is right there) and renames the folder by hand. Every per-photo
record lives in `.siftshot/{flags,ratings,labels,keywords,iptc}.json` and `edits.json`, keyed by library-relative path
(`library.rs:369`), and nothing reconciles by hash. After a Finder rename the flags, stars, labels, keywords, captions
and edits silently vanish in Siftshot. The AI index and thumbnails are orphaned, and Lightroom shows the folder as
missing. Raw sidecars keep the XMP copy, but Siftshot never reads it back (J10-07).

The engine that would do this properly already exists. `segments::rename_folder` (`segments.rs:144-232`) carries
flags, edits, the AI index, ledger, hashes, thumbnails, the export record and the Lightroom catalog. Only segments use
it.

**Segments.** A day's segments show as headed sections with inline Name and Place fields (`DayView.svelte:188-193`,
`SegmentName.svelte`). The design is good: a segment is found by number, so `02` renamed to `02 Portraits` still
receives segment 2's shots, and "Name it later" works. But:

- Segments can only be created while tethering (Space, or `tether_new_segment` via `state.svelte.ts:173`). A wedding
  shot to cards can't be split afterwards, and shots can't be moved between segments (J10-08).
- The rename runs on blur (`SegmentName.svelte:38-39`), so clicking elsewhere moves a folder and copies the whole
  Lightroom catalog as a backup (`lightroom.rs:115-121`). There's no undo, no "Renaming…" state, and on failure the
  field keeps the typed text and looks saved (J10-10).
- A case-only fix ("fiesta" → "Fiesta") fails on macOS and Windows with "… already exists" (J10-09).
- Lightroom isn't relinked at all from the app, because nothing ever sets `settings.lightroom` (J10-02).

**Keywords and IPTC.** The backend is solid:

- hierarchical keywords become `lr:hierarchicalSubject` plus a `dc:subject` leaf, exactly as LrC writes them;
- the nine IPTC fields map correctly;
- a byte-preserving merge lets Lightroom's own changes win (`xmp/mod.rs:1-20`, 919+);
- `edit_keywords` takes many paths, so selection-wide add/remove works (`find.rs:198`).

The editor is in flight (LIB into Inspector; today `Inspector.svelte` is only the import panel). Problems the design
must still cover:

- `set_iptc` takes one path and replaces the whole record (`find.rs:213-216`), so "apply caption/creator to these 300"
  needs a merge-by-field batch call (J10-14).
- There's no command that lists the library's keywords, so there's no autocomplete, keyword list or keyword filter
  (J10-15).
- `clean_keyword` only understands `|` (`xmp/mod.rs:910`). LrC users type "Places > Sydney".

**Where it's kept: the hidden truth.** Sidecars are written only for raws (and DNGs). "Lightroom reads JPEG/HEIC/TIFF
metadata only from inside the file, which siftshot never modifies" (`xmp/mod.rs:18-20`, `target_in`). For a JPEG-only
or phone shooter, every keyword and caption lives only in `.siftshot/*.json`. The single Settings line says "Write
flags and edits to Lightroom sidecars (.xmp)" (`SettingsSheet.svelte:52`). It names neither stars, labels, keywords nor
captions, nor the JPEG exception (J10-06). Exports write EXIF only, with no caption, keywords or copyright
(`develop.rs:298-318`), so a client album delivered from Siftshot carries no credit line.

**Collections.** `CollectionsView.svelte` (not yet reachable; LIB/G will wire it) is a smart-collection editor with
these fields: Name, Words (AI phrase), Flag, ≥ stars, Label, From/To, Lens, Camera, Folder (text). Saved to
`.siftshot/collections.json`, so collections travel with the drive. Good. Against the job:

- No hand-picked albums: a query is the only kind, so "album for a client" and "Portfolio" can't be made except by
  abusing a colour label or folder text (J10-05).
- No keyword, caption or people criterion. `Query` has `people`, but the editor shows no field and the app passes
  `NoPeople` (`find.rs:168`). So "5★ portraits 2026" can only be "5★ + 2026 + Words: portraits", an AI match capped at
  2000 results (`find.rs:163-166`) that shifts as the index changes (J10-04, J10-13).
- The Folder filter is a substring of the folder name (`collections.rs:200-205`). Renaming the day silently changes
  what's in the collection (J10-12).
- Delete (×) has no confirm or undo. Counts say "shots" (D10 says photos/clips). Offline libraries are listed in this
  view, where nobody will look for an unplugged drive.
- Photo library only (`photo_library()`, `find.rs:137`): clips can't be in an album.

**Search.** The sidebar search is AI-only and disabled without the model ("Search (local AI not installed)",
`Sidebar.svelte:33`, every screenshot). Keywords and captions the user typed by hand aren't searchable at all (J10-04).

**Surviving moves, sync and Lightroom.**

| Event | Survives? |
|---|---|
| Moving the whole library drive | Yes: `.siftshot/` is inside it, relative keys, catalog by library id. |
| Moving one day to an archive drive, or renaming in Finder | No (above). |
| Sync, travel → main | No for keywords and captions. `Meta` carries flags, ratings, labels and edits only (`sync.rs:158-166`, `1479-1505`), and freeing travel copies then drops the records there (`forget`, `sync.rs:1539`). Data loss (J10-03). CLAUDE.md says sync carries them all. |
| Lightroom | One-way: raws get keywords and IPTC in sidecars, but keywords added in Lightroom never show in Siftshot (J10-07). In-app renames don't relink the catalog (J10-02). |

**Comparison (product behaviour as documented):**

- LrC: static and smart collections, collection sets, a target collection (B), Keyword List with counts and filter
  arrows, metadata presets at import, Folders-panel rename that keeps the catalog. helpx.adobe.com/lightroom-classic/help/photo-collections.html,
  …/help/keywords.html. LrC 15.4 syncs keywords everywhere (best-in-class review [8]).
- Apple Photos: Albums, Smart Albums, People.
- Photo Mechanic: IPTC Stationery Pad and variables at ingest (docs.camerabits.com).
- Google Photos: albums and face groups.

Siftshot's distinct strength is that organisation lives in folder names and standard XMP, with no catalog lock-in.
Today that promise holds only for day names typed at import and for raws. Prior reviews already flagged that
organisation was thin (best-in-class G15) and that renames orphan the thumbnail cache (G5). Neither is repeated here.

## 3. Findings

Severity H blocks the job or loses data. M is a real obstacle with a workaround. L is polish.

| id | sev | problem | evidence | fix | stream |
|---|---|---|---|---|---|
| J10-01 | H | **A day can't be renamed in the app.** The only route is Finder or Explorer, which silently orphans flags, stars, labels, keywords, captions, edits, the AI index and thumbnails (records keyed by path, no hash reconcile) and breaks Lightroom. | `main.rs` command list (only `segment_rename`); DayView `<h1>` static; `ImportView.svelte:77-79` read-only chip for existing days; `plan.rs:525`; `library.rs:369` | `day_rename(path, name)` on `segments::rename_folder` (already carries everything). Entry points: click-to-edit day title, "Rename…" in the day card, tree and context menus, F2 on Windows and Return on Mac in the tree. Offer the same date's video day too ("Also rename the video folder?"). Later: on load, re-attach orphaned records by BLAKE3 hash (ledger has them) so Finder renames are recoverable. | new (+G for menu entries) |
| J10-02 | H | **The app never relinks Lightroom on rename.** `settings.lightroom` has no UI and nothing writes it, so `segment_rename` passes `None` and LrC shows the folder as missing. Tidy's catalog choice isn't saved either. | `config.rs:47`; read only at `tether.rs:252`, `tidy.rs:63`; no writer anywhere; `TidyView.svelte:41` local only | Settings › Lightroom Classic: catalog picker pre-filled from `find_lightroom_catalogs()` (Mac `~/Pictures/Lightroom`, Windows drives), saved. Tidy's choice saves it too. Rename UI says "Lightroom will follow" or "Quit Lightroom first". | new (Settings) |
| J10-03 | H | **Sync loses keywords and IPTC.** Travel → main sends flags, ratings, labels and edits only; freeing travel copies then deletes the travel records. Captions typed in the field are gone. | `sync.rs:158-166` `Meta`; `1479-1505`; `forget` `1539-1550`; CLAUDE.md "sync carry them all" | Add `keywords` and `iptc` (and people later) to `Meta` and `apply_meta`; test in `tests/sync.rs` that a captioned travel photo arrives captioned on main and in its sidecar. | new (sync) / LIB |
| J10-04 | H | **Typed keywords and captions can't be found.** Search is AI-only and disabled without AI. Smart collections have no keyword, caption or title criterion, so "Portfolio" or "portraits" by keyword is impossible. | `Sidebar.svelte:33`; `collections.rs:36-57` (`Query`) | `Query.keywords` (any/all, includes children: `Places` matches `Places\|Sydney`), `Query.caption` contains. The search box matches keywords, captions, titles and day/segment names first, without AI, then AI results under "Looks like". | LIB |
| J10-05 | H | **No hand-picked albums.** "Album for a client" and "Portfolio" need a static collection; today only queries exist. | `collections.rs` (`Collection { query }` only); `CollectionsView.svelte:92` "New collection…" = query | `Collection.kind = album` with ordered members (library-relative paths, rekeyed by `rename_folder`, ids in `collections.json`). "Add to collection" for the selection (context menu, B to a target collection as in LrC, drag onto the sidebar entry). "Export collection…" for delivery. | LIB + G |
| J10-06 | M | **Where metadata lives is hidden.** JPEG, HEIC and video keywords and captions exist only in `.siftshot/` (no sidecar Lightroom would read). Settings says only "flags and edits". Exports carry no caption, keywords or copyright. | `xmp/mod.rs:18-20`, `target_in`; `SettingsSheet.svelte:52`; `develop.rs:298-318` | Inspector footer per photo: "Saved to DSC0001.xmp (Lightroom reads it)" or "Saved in Siftshot (Lightroom reads JPEG metadata from inside the file)". Settings line: "Write flags, stars, labels, keywords, captions and edits to Lightroom sidecars (raw files)". Exports embed XMP/IPTC (title, caption, keywords, creator, copyright). | LIB |
| J10-07 | M | **Lightroom → Siftshot is one-way.** Keywords, captions and people added in LrC (or Photo Mechanic) never show in Siftshot, search or collections; the merge only leaves them alone. | `xmp/mod.rs` `user_keywords` (keeps "every keyword it didn't write"); `photo_info` reads only `.siftshot` (`find.rs:186-193`) | Read raw sidecars into `photo_info`, search and collections (labelled "from Lightroom"); index sidecar keywords in the catalog refresh. | LIB |
| J10-08 | M | **Segments exist only while tethering.** A card-imported wedding can't be split into "01 Ceremony / 02 Portraits", and shots can't move between segments. | `state.svelte.ts:173` and `TetherBar` are the only creators; DayView has no action | DayView: "New segment from selection" and "Move to segment ▸" (context menu, a key from `keys.ts`), using a move that carries records like `rename_folder`. An empty-state hint in a day without segments. | new |
| J10-09 | M | **Case-only renames fail on macOS and Windows** ("fiesta" → "Fiesta"): `to.exists()` is true on case-insensitive APFS and NTFS. | `segments.rs:133` (case-sensitive `to == from`), `146` | Treat same-file targets (case-insensitive equal, or same file id) as a rename through a temporary name. Unit test on both OSes. | new (small) |
| J10-10 | M | **Segment rename runs on blur, with no feedback or undo.** Each blur moves a folder and copies the whole `.lrcat`. A failure leaves the typed name in the field, looking saved. | `SegmentName.svelte:38-39`; `DayView.svelte:138-145` (toast only); `lightroom.rs:115-121` | Commit on Enter or a ✓ button (Esc cancels, already there). Inline "Renaming…", then "Renamed. Undo" (rename back), or "Not renamed: reason. Try again", with the field reverted. Keep the last N catalog backups. | C1 (owns SegmentName) |
| J10-11 | M | **Partial-rename errors are raw and offer no next step.** | `segments.rs:229` "renamed, but some of siftshot's records didn't follow: …" via `String(e)` | Per D10: "Renamed. Flags for 12 photos didn't follow." then a [Repair] action (re-run the rekey), then the raw detail. | G (copy) + new |
| J10-12 | M | **A smart collection's Folder filter is substring text.** Renaming a day or segment silently empties or changes collections, and `rename_folder` doesn't update `collections.json`. | `collections.rs:200-205`; `CollectionsView.svelte:140` | Choose a folder from the tree, stored as day date + segment number (stable across renames, like segments), or rewrite on rename. Warn "2 collections use this folder". | LIB |
| J10-13 | M | **"Words" is an AI match capped at 2000 without saying so.** "5★ portraits 2026" can silently miss photos and changes as indexing proceeds. | `find.rs:163-166` (k = 2000); label "Words" `CollectionsView.svelte:118` | Label it "Looks like (AI)". Apply the cheap filters first, then rank. Show "best 2000 matches" when capped. Prefer keyword or person criteria for saved albums. | LIB |
| J10-14 | M | **No IPTC stationery.** `set_iptc` is one path and replaces the whole record, so applying creator/copyright to a selection either loops or overwrites per-photo captions. Nothing applies at import; there's no default creator or copyright. | `find.rs:213-216`; `library.rs:506`; `config.rs` (no creator) | `set_iptc(paths, changes)` with per-field merge; the Inspector shows "Mixed" for differing values. Settings › "Your name and copyright" applied at import, with an optional per-import caption and location beside the day name (Photo Mechanic stationery, LrC metadata preset). | LIB |
| J10-15 | M | **No keyword vocabulary.** No command lists the library's keywords, so there's no autocomplete, Keyword List with counts or click-to-filter. Hierarchy needs `\|`, but LrC users type `>`. | `find.rs` commands (`photo_info`, `edit_keywords`, `set_iptc` only); `xmp/mod.rs:910` | `library_keywords()` → `{keyword, count}`. Autocomplete in the editor. Keyword list in the sidebar under Collections. Accept `Places > Sydney`. | LIB |
| J10-16 | M | **People in the PEOPLE design need two things.** As designed, people can't be used in the collections editor (no field; the app passes `NoPeople`), and names written to XMP must use shapes LrC and Photo Mechanic read. | `CollectionsView.svelte:116-141` vs `collections.rs:56`; `find.rs:168` | Add a People field and a person filter. For the names-to-XMP opt-in, write `People\|Name` keywords (LrC treats person keywords as keywords), `Iptc4xmpExt:PersonInImage` and MWG face regions. Carry them in sync (J10-03). | PEOPLE |
| J10-17 | L | **Collections and keywords exclude clips.** Videos can't be in a client album; video XMP is skipped ("not a photo"). | `find.rs:137` `photo_library()`; `xmp` `target_in` | Include the video library in albums. For metadata, say "Kept in Siftshot" for clips. | LIB |
| J10-18 | L | **Deleting a collection is instant, with no confirm or undo.** | `CollectionsView.svelte:65-69, 96` | Undo toast ("Deleted Fiesta picks. Undo"). | LIB |
| J10-19 | L | **Vocabulary drift.** "15 shots" on the library home vs "15 photos" in the day (`05-library.png` vs `06-day.png`). Collections count "shots". "Smart collections" vs "Collections". Lens and camera selects allow only one, though the query takes many. | `LibraryView.svelte:13`; `CollectionsView.svelte:85-86, 134-139` | D10: photos/clips. Multi-select chips. | G (sweep) / LIB |
| J10-20 | L | **Offline libraries are hidden inside Collections.** Nobody looks for an unplugged drive there. | `CollectionsView.svelte:101-111` | List them under Library in the sidebar with "Not plugged in". | G |
| J10-21 | L | **Two implementations of "carry records on rename".** The tidy CLI's day renames write non-atomically and skip thumbnails. | `cli/tidy.rs:240-276` vs `segments.rs:144` | Make tidy call `rename_folder`. | new |
| J10-22 | L | **One import name per date.** A multi-day event is retyped per day, and two shoots on one date have no split (see J10-08). | `ImportView.svelte:80` | "Same name for all new days" checkbox when more than one day is new. | B/import |

## 4. Top 3 changes

1. **One "Rename" that works everywhere and that Lightroom follows** (J10-01, 02, 09, 10, 11, 12): an editable day
   title, Rename… in the tree, day card and context menu, and segment names, all through `rename_folder`. Add a
   Lightroom catalog setting that is actually saved, a case-only rename fix, inline status with Undo, and collections
   that survive the rename. Organising after the fact is the core of this job, and today it can only be done in a way
   that silently loses work.
2. **Make what users type findable and collectable** (J10-03, 04, 05, 15): keywords, captions and day/segment names in
   the search box without AI; keyword (and later people) criteria in smart collections; static albums with "Add to
   collection"; a keyword list with autocomplete; and sync carrying keywords and IPTC so nothing typed on the travel
   laptop is lost.
3. **Say where each photo's organisation is kept, and put it in files wherever possible** (J10-06, 07, 14): an
   Inspector line ("Saved to DSC0001.xmp" / "Saved in Siftshot only"), an honest Settings label, metadata embedded in
   exports, Lightroom's keywords read back, and creator/copyright applied at import like Photo Mechanic's stationery
   pad.
