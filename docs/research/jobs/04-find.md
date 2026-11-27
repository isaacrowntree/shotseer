# Job 4: Find a photo later

Reviewer J4. Code at `siftshot-wt/REVIEW` (main 92063b1), screenshots `shots-1fbd264` (shots-92063b1 had not appeared when this was written).
Builds and the app were not run. Known findings are cited by id (R*, M*, G*) rather than repeated. In-flight work (LIB UI wiring, PEOPLE, G navigation, A2) is not reported as missing. Where its planned design won't meet the job, that's stated.

## 1. What a user expects (first time, no docs)

Months later the user wants one of these:

1. **"The beach baptism shots from November."** They type *beach baptism* in the search box, or open 2025 ▸ November in the tree and see the day named "Beach baptism".
2. **"The photo of the red car."** They type *red car* and get the car near the top, with its date, and can jump to the rest of that shoot.
3. **"Everything with Maria."** They type *Maria* or click her face under People.
4. **"My 5-star picks from last year."** They use a filter bar (Lightroom's Library Filter: Attribute ▸ flag + ★★★★★, then a date). Optionally they save it as a smart collection.
5. **"Shot on the 85 mm" / "on the A7 IV".** A Camera or Lens filter.
6. **"The photo from the drive that's in the drawer."** They still see that library dimmed, browse or search it, and are told which drive to plug in.
7. **Act on it.** Open it big, Show in Finder / File Explorer (the RAW), export it (or a selection), open or find it in Lightroom Classic, or select a batch and do any of these.

Users carry these expectations from the other apps. Google Photos and Apple Photos have one search box that takes things, people, places, dates ("November 2024") and file names, and combines them ("Maria beach") [1][2]. Lightroom Classic has a Library Filter bar over any source: Text, Attribute and Metadata columns for camera, lens, date and keyword, opened with Ctrl/⌘+F, plus Smart Collections built from the same rules [3]. Excire adds prompt search and face search inside LrC [4].

## 2. Walkthrough (as the code behaves at 92063b1)

**Entry point.** There is one search field in the sidebar, under Library (`Sidebar.svelte`). No key reaches it: `keys.ts` has no find binding (no Ctrl/⌘+F). When the side panels are hidden (F7) there is no search at all. Without the AI component the field is **disabled**, and its placeholder is cut off ("Search (local AI not installed", screenshot `05-library.png`). G will make it open Components.

**A. "Beach baptism" by search.** The search box only queries image content: `search_tag`, and after LIB wiring `search_any` (SigLIP). It never looks at day or segment names, keywords, IPTC captions or file names, which the user typed themselves at import (SegmentName) or in Lightroom. SigLIP may surface beach photos from any year, ranked by look, with no dates on the tiles. The folder literally named "2025-11-16 Beach baptism" is not matched. With the tag fallback (no text encoder), `shown_name_for` does a substring match of the whole query against one tag name. "beach baptism", "red car" and "Maria" all return "No tag matches that word yet".

**A'. "Beach baptism" by browsing.** Photos ▸ 2025 ▸ November ▸ day rows labelled "Sun · Beach baptism" (`DateTree.svelte`; G adds the day number). This works if the user remembers the year. The library home is a flat wall of day cards, one per day, for every year (`LibraryView.svelte`; G adds month headings). A year can't be opened as a view; clicking it only folds the tree. The month view exists (click the month *name*, not the row; G fixes the keyboard).

**B. "Red car."** After LIB wiring the phrase search ranks it well. `search_text` keeps anything above a 0.1 % SigLIP match (`ml/search.rs:326`), so nearly every query returns the cap of **600** results. "Nothing found" never shows, and "600 photos" says nothing about how many really match. Tiles show the file name and nothing else; the date is only in the hover title. The loupe from a result shows the date as plain text. There is no "Show this day" or "Go to shoot" to see the photo in context. "Show in folder" reveals `shot.thumb`, the JPEG twin (M11).

Partial index: SearchView says "still analysing" only when `app.ai.indexed` is 0. At 30 % indexed, a miss says "Try another word…", and results come from 30 % of the library with no notice.

**C. "Maria."** PEOPLE is in flight. `collections::Query.people` exists, but the planned phrase search has no way to name a person, so "Maria at the beach" can't be expressed in the one box the user will try.

**D. "5-star picks from last year."** The only way is Collections. LIB backend is done, and the Sidebar entry is pending (G/A1). Steps: Collections ▸ "New collection…" ▸ tick Picked, choose At least ★★★★★, type From 2025-01-01 and To 2025-12-31 ▸ Show.

- The verb implies saving, but a one-off filter is the common case. Show is the secondary button, Save the primary.
- There are no date presets ("Last year", "This month").
- Each Show calls `Catalog::refresh_in`, which walks and stats the whole library. On first use it also reads EXIF from every photo. The only feedback is "Looking through your library…" with no progress.
- Opening the view also runs `library_lenses`, a second full EXIF walk, just to fill the Lens list.
- Result tiles are rendered **without `marks`** (`CollectionsView.svelte` Tile call), so the Pick and star badges the user filtered on don't show. With no `bind(markKeys…)` they can't be changed either, unlike Day, Month and Search (R18).
- Copy says "shot" (D10 says photo).
- Day and month views have only All/Picks/Rejects/Unflagged/Rated: no "≥ N stars", and no filters at all in the month view.

**E. Camera / lens.** These are only in the Collections editor, one value each. Choosing "Unknown lens (N)" matches nothing: the catalog stores `None`, and the filter compares names.

**F. Unplugged drive.** If the unplugged drive is the configured library, Photos shows only the raw error ("Can't reach the photos folder…") after a restart. It doesn't point to the catalog. Offline browsing is a sub-list at the bottom of Collections. In that sub-list:

- Only the **first 60 days** of each offline library are shown (`lib.days.slice(0, 60)`), so older shoots can't be reached.
- Day names are raw folder names.
- The library is identified by its path ("E:\Photos", "/Volumes/T7/Photos"). That path doesn't say which physical drive to fetch, because Windows letters change and Mac volumes are often "Untitled".
- Tiles are `<figure>`s that can't be opened, selected, searched or filtered.
- Saved collections, flags, ratings and the search vectors all live in `.siftshot/` on the drive, so an unplugged library can't be searched or filtered by rating.
- **The thumbnails probably won't appear.** The cache key includes the width (`thumbs.rs` `cache_file_seen`). Grid tiles and the prewarm cache at `w=400` (`Tile.svelte`, `thumbs.rs:189`), but `offlineThumb` asks for `w=480`, so every offline tile misses the cache and returns 404. No test covers offline tiles: `rg offline e2e` finds nothing.
- A catalog exists only for a library that was the configured one while it was indexed or queried. Without the AI component, `spawn_indexer` stops before `refresh_catalog`. An old archive drive that was never the configured library has no catalog at all.

**G. Acting on a result.** In the loupe the actions are "Show in folder" (JPEG, M11) and Export (single photo). G adds the context menus and M25 adds Open With. There is no multi-select export from search or collection results. There is no Lightroom action: LrC has no "reveal this file" API, and opening a file with LrC starts an import. The honest option is "Show in Finder / File Explorer" plus "Copy path", and saying so. Keywords set in Siftshot (`edit_keywords`, LIB) can't be searched or filtered: neither `search_any` nor `collections::Query` reads `keywords.json`.

## 3. Findings

| id | sev | problem | evidence | fix | owner |
|---|---|---|---|---|---|
| J4-01 | High | The search box ignores everything the user wrote: day/segment names ("Beach baptism"), keywords, IPTC captions, file names (DSC09813). The most reliable cue months later is the event name they typed at import. | `ai.rs` `search_tag_now`, `find.rs` `search_any` only use vectors/tags; `collections::Query` has `folder` but no keywords | One search: match day/segment names, keywords, captions and file names first (instant, no AI, works offline from the catalog), then add SigLIP results under "Looks like…". Add `keywords` to `Query`. | LIB (new scope) |
| J4-02 | High | Search is disabled without AI, and the placeholder is cut off. G's plan (open Components) still leaves name, date and keyword search unavailable to users who skip a 1 GB download. | `Sidebar.svelte` `disabled={!app.ai.available}`; `05-library.png` | Always enabled. Text and metadata search per J4-01; on a miss, offer "Install AI search to find what's *in* photos". | G + LIB |
| J4-03 | High | Offline thumbnails ask for w=480; the cache holds w=400, so the offline grid is likely blank. No test covers it. | `CollectionsView.svelte` `offlineThumb` (480) vs `Tile.svelte` / `thumbs.rs:189` (400); width in `cache_file_seen` key | Request 400 (or fall back to any cached width); add a UI test that unplugs the library and checks the thumbnails load. | LIB |
| J4-04 | High | The unplugged library isn't findable where the user looks. Library shows a raw error after a restart. Offline is a sub-list in Collections, capped at 60 days. Tiles can't be opened or searched. Ratings and collections stay on the drive. | `LibraryView.svelte` unreachable branch; `CollectionsView.svelte` `slice(0, 60)`, `<figure class="off">`; `collections.rs` `path()` on the drive; vectors in `.siftshot` | Show offline libraries in the sidebar as dimmed sources with the full date tree from the catalog. Copy marks (flags, stars, labels) into the catalog. Open offline tiles in a read-only loupe (cached 2560 if present). Name the volume ("T7 Shield, last seen 3 Oct"). | LIB + A1 |
| J4-05 | High | "5-star picks from last year" lives only in a "New collection…" editor. There is no filter bar over Library, Month or Search, and the day view's "Rated" has no star threshold. | `CollectionsView.svelte` editor; `DayView` filters (D10) | A Lightroom-style filter bar (flag, ≥ stars, label, camera, lens, date range with presets, keyword) on every grid source. "Save as smart collection…" from there. The Collections editor reuses it. | new (LIB + A1) |
| J4-06 | Med | Phrase search returns about 600 results for almost any query (min match 0.1 %). The count is meaningless and "Nothing found" never appears. | `ml/search.rs:326` `cos_for_p(0.001)`, k=600 in `find.rs` | Split at a relevance knee: "24 strong matches", then "More that might match". Show the count of strong matches. | LIB |
| J4-07 | Med | A result has no context. Tiles show no date. The loupe's date is plain text. There's no way to open that day/shoot. | `Tile.svelte` (date in title only); `Loupe.svelte` info footer | Group results by day, or add a date caption in search/collection grids. "Show in library (Sat 16 Nov 2025 · Beach baptism)" in the loupe and the context menu; the date in the loupe links to the day. | G (context menu) + LIB |
| J4-08 | Med | Collection results can't be seen or changed by mark: Tiles lack `marks`, and no mark keys are bound (a regression of R18 for the new view). | `CollectionsView.svelte` `<Tile shot={s} onopen=…>` | Pass `marks={marks.of(s)}`, `marks.settle`, `bind(markKeys(targetIn(...)))` as SearchView does. | LIB (UI wiring) / A1 |
| J4-09 | Med | Collections feel slow at scale. Every Show walks and stats the whole library (`refresh_in`). Opening the view runs a second full EXIF walk for lenses. The spinner shows no progress. | `find.rs` `collection_shots`; `CollectionsView.svelte` `reload` → `libraryLenses` | Query the saved catalog (refresh in the background after imports and at startup, without the AI component too). Take lenses and cameras from the catalog. Show "Reading 3,200 of 48,000 photos…" on the first build. | LIB |
| J4-10 | Med | Partial index is hidden. Results and misses at 30 % analysed read as final. | `SearchView.svelte` uses `app.ai.indexed` (0 vs non-0) | "Searched 14,000 of 48,000 photos; the rest are still being analysed" banner, live while `ai.progress` runs. | LIB |
| J4-11 | Med | No keyboard route to search: no Ctrl/⌘+F, and nothing when the sidebar is hidden (F7). | `keys.ts` (no find); `Sidebar.svelte` | Ctrl/⌘+F focuses search (shows the sidebar if hidden), as Lightroom's Text filter, Finder and Explorer do. Add it to the key table (D5) and the Edit/Go menu. | A2 + G |
| J4-12 | Med | People can't be put in the search box. The planned design has a people filter, but "Maria at the beach" or "Maria 2025" won't parse. | `collections::Query.people` only; `search_any(query)` | Suggestions under the box as you type (people, days, keywords, years/months), as tokens; text left over goes to SigLIP. Dates in the query ("November", "2025") become a date range. | PEOPLE + LIB |
| J4-13 | Med | No year view; the library home is one card per day for every year. Finding "November, some year" means scrolling or opening the tree. | `LibraryView.svelte`; `DateTree.svelte` (year is only a toggle) | G's month headings help. Also: year rows open a year view (month sections with covers), and year jump links on the home page. | G |
| J4-14 | Med | Acting on results is single-photo only. There's no multi-select export or "Show in Finder" for a selection from search or collections, and no Lightroom hand-off. | `Loupe.svelte` `exportThis`; no selection export | After A2 selection: Export N photos… / Show in Finder / Copy paths from the context menu. For LrC: "Copy file path" plus help text. Don't fake an "Open in Lightroom" that imports a duplicate. | A2 + G (M25) |
| J4-15 | Low | Tag-fallback copy: "No tag matches that word yet" for multi-word queries. "yet" suggests waiting. The placeholder "surfing, sunset, salsa…" teaches single words. | `SearchView.svelte`; `tags.rs` `shown_name_for` | After LIB: placeholder "Search: red car, beach baptism, Maria…". With the old component: "Phrase search needs the updated AI component: Update". | LIB |
| J4-16 | Low | "Unknown lens (N)" in the lens filter matches nothing. Camera and Lens are single-select. | `lens.rs` "Unknown lens" vs `Record.lens: None` | Map "Unknown lens" to `None`; allow multi-select. | LIB |
| J4-17 | Low | Collections delete (×) has no confirmation or undo, and the view uses its own colours and `cursor: pointer` (not tokens, D7) and "shot" (D10). | `CollectionsView.svelte` | Undo toast; tokens; "photo". | LIB / G sweep |
| J4-18 | Low | Searches cover only the photo library. Clips (and old libraries that aren't the configured one) are silently out of scope. | `photo_library()` in `ai.rs`/`find.rs` | Say the scope under the results ("Searched Photos on T7"). Later: catalog and index every library ever configured. | LIB |

## 4. Top 3 changes

1. **One search that knows what the user wrote (J4-01, J4-02, J4-12).** Day/segment names, keywords, captions, file names and dates, instantly and without AI, offline too. Add people and SigLIP content as suggestions and a second band of results. This is the single biggest gap against Google/Apple Photos and Lightroom's Text filter, and LIB's current wiring plan (phrase search in SearchView) doesn't cover it.
2. **A filter bar on every grid, saved as smart collections (J4-05, J4-08, J4-09).** Flag, ≥ stars, label, camera, lens, date presets and keyword over Library, Month, Search and Collections. It should be fast from the stored catalog and show the marks it filtered on. "New collection…" as the only way in is a power-user path, not discoverable.
3. **Offline libraries as first-class sources (J4-03, J4-04).** Fix the 400/480 thumbnail key first, because it likely blanks the whole feature. Then show the unplugged drive in the sidebar with its full tree, marks copied into the catalog, a read-only loupe and the drive named, instead of a 60-day list inside Collections.

### Sources
[1] Google Photos Help, "Search for photos": support.google.com/photos/answer/6128838 (people, places, things, dates, file names).
[2] Apple, Photos User Guide for Mac, "Search for photos": support.apple.com/guide/photos/pht37b5ba2e1 (combined people/place/date/text search).
[3] Adobe, Lightroom Classic "Filter and search photos" (Library Filter bar Text/Attribute/Metadata, Ctrl/⌘+F) and "Smart collections": helpx.adobe.com/lightroom-classic/help/filter-search-photos.html.
[4] best-in-class-2026-11-27.md refs [19], [22c] (Excire text prompt and face search).
These were cited from product knowledge; the pages were not fetched in this review.
