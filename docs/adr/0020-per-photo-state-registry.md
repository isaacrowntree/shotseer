# 0020. Per-photo state: one registry of stores; outside moves re-attach by exact content identity; edits travel in sidecars

- Status: accepted
- Date: 2026-11-28

## Context

The owner: "Edits we've made should transfer." Whatever the user did to a photo in Siftshot (develop edit,
crop, straighten, dust spots, lens choice, flag, stars, label, keywords, caption, faces and names) must follow
it wherever it goes: renamed or moved in the library by Siftshot or by Finder/Explorer, the whole library on
another drive letter or mount point, copied into another library, synced travel → home.

State lives in `<library>/.siftshot/`, keyed by the library-relative path, so moving the whole library already
works. But every mover kept its own list of stores, and each list was missing something:

| Store (`.siftshot/…`) | Folder rename | Tidy day rename | Sync | Sync freeing | Copy into another library | Finder move |
|---|---|---|---|---|---|---|
| marks, keywords, IPTC, edit (`records`) | yes | yes | yes | yes | no | no |
| faces, names (`people.db`) | **no** | no | no | no | no | no (pruned!) |
| AI index (`index.db`) | yes | yes | no | no | no | no (pruned) |
| clip thumbnails (`thumbs/`) | yes | no | no | no | no | no |
| export record, ledger, hash cache | yes | partly | – | – | – | no |

The People and AI stores pruned rows whose file was gone, so a Finder rename lost names for good.

## Decision

1. **One registry** (`src/photo_state/`). Every store keyed by photo path implements the `PhotoStore` trait
   (`keys`, `rekey`, `forget`, `export`, `import`; whether it is the user's own work; where it may travel) and is
   listed in `photo_state::registry()`: records, people, AI index, clip thumbnails, export record, ledger, hash
   cache, identity. Everything else in `.siftshot` is declared in `NOT_PER_PHOTO` with its reason (rebuildable
   caches, history logs, staging folders, locks). A test runs the real writers and fails on any `.siftshot`
   entry that is neither, and scans the source for literal names joined onto the state folder.
2. **Every mover goes through it**: folder and day renames (`segments::rename_folder`), Tidy's day renames, sync
   freeing (`forget`), sync sending (`export` → `/v2/meta` `state` → `import`), imports and Tidy-ins from another
   library (`copy`), re-attach (`rekey`). Keys are `RelPath` (checked, `/`-separated, never absolute or `..`).
3. **Every store write is crash-safe**: `photo_state::save` (temp file, fsync, rename, fsync the folder); a test
   fails on a plain write or rename in the stores' code.
4. **Outside moves re-attach by exact content identity.** When a photo first gets state, its size and a quick
   hash (BLAKE3 of the first and last 64 KB: the thumbnail cache's content key) go into `identity.tsv`. A scan
   (the app before every index or People run, `siftshot catalog`, `siftshot reattach`) finds orphans (user state
   for a path that's gone) and files with none, matches them by size and quick hash, and by the full BLAKE3 in
   `hashes.tsv` when the library knows it, then re-keys every store. Only one-to-one matches move; an orphan
   whose content is in two files, two orphans with one file, or an orphan never noted are left alone and
   reported. Photos in the Trash (logged for Put back) aren't orphans. The app says it quietly ("Reattached
   edits for N photos moved outside Siftshot", a toast, never a modal); so does the CLI. Re-attach runs before
   any prune.
5. **Edits travel in sidecars.** Every sidecar Siftshot writes carries the whole edit as `siftshot:Edit` (JSON,
   lossless) beside the `crs:` mapping, in Siftshot's own namespace: it never touches a Lightroom field, is
   written even when Lightroom's develop settings won (ADR 0005), and follows J6-02 (no sidecar is created for a
   photo Lightroom's catalog has until the user chooses). A photo that arrives without state (import, Tidy, a
   file copied in by hand with its sidecar since the last scan) takes its marks, keywords, IPTC and
   `siftshot:Edit` from the sidecar; Lightroom's `crs:` settings stay Lightroom's.
6. **Across libraries.** Copying or tidying photos in from another Siftshot library carries every store that
   travels (faces too); never over state the destination has (records: newest change wins per kind). Sync
   carries records (as before) and the rest; faces and names only when both computers set
   `PeopleSettings::sync_names` (default off, Settings › People). The ledger, hash cache, identity and export
   record never travel (they describe this library or are recomputed).
7. **A moved library is found again**: when the photo or video library folder is gone, the app looks for a
   folder with the same `.siftshot/library-id` (known from the catalog) on the mounted volumes and the home
   folder (the old path's tail on each volume, or up to three levels deep). Exactly one: settings follow it,
   with a note. Several: a note, no switch.

## Consequences

- A new per-photo store is one `impl PhotoStore` and a line in `registry()`; forgetting fails a test.
- Re-attach walks the library (stat only) once per index run; quick hashes are read only for same-size files.
- Edits of JPEG/HEIC photos don't travel by sidecar (Lightroom reads none for them, so Siftshot writes none);
  they travel by sync, copies between libraries and re-attach.
- Sync's `/v2/meta` gained `state` (ADR 0001: both ends are the latest).
