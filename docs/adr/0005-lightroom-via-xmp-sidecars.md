# 0005. Lightroom Classic gets siftshot's flags and edits through XMP sidecars

- Status: accepted
- Date: 2026-11-22

## Context

The typical workflow culls in siftshot and edits in Lightroom Classic (15.x; often with "Automatically write changes into XMP" off). Flags and edits live in `<library>/.siftshot/{flags,edits}.json`, and Lightroom can't see them. The research is in `docs/research/lightroom-xmp.md`.

## Decision

1. **Sidecars, not the catalog.** siftshot writes the raw photo's `<stem>.xmp` (Lightroom's name, never `<name>.ARW.xmp`). It does the same for a lone DNG, with `photoshop:SidecarForExtension`. JPEG/HEIC/TIFF are skipped, because Lightroom reads only their embedded XMP and siftshot never modifies originals (content hashes, ADR 0001 rule 4).
2. **Mapping.**
   - Flags go to `xmpDM:pick` (1 / -1), which LrC reads since 13.2. `xmp:Rating` and `xmp:Label` stay the user's.
   - Edits go to `crs:` 2012 settings plus the exact crop geometry. Raw white balance is converted from Lightroom's as-shot Kelvin, or not carried.
   - AI tags are opt-in and go under `siftshot|…` in `lr:hierarchicalSubject` and `dc:subject`.
3. **Merge, never clobber.** The XML tree keeps each node's source text, so untouched content survives byte for byte. siftshot replaces a group it owns only when Lightroom's value is neutral, or still what siftshot wrote (recorded under `siftshot:`), or the user just changed it in siftshot. Otherwise Lightroom wins. Writes go to a temp file, are fsynced, then renamed. A sidecar changed underneath is not overwritten.
4. **When.** Writes happen as flags or edits change (`library::set_flag`, `develop::save_edit`, so CLI, app and sync alike), while Settings → "Write flags and edits to Lightroom sidecars" is on (default on; AI tags off). `siftshot xmp <dir> [--dry-run]` fills or refreshes a library or folder. Suggested ★ picks are not flags and are never written.
5. **Catalog writes are not done.** Setting `Adobe_images.pick` directly (Lightroom closed, backup first, as `lightroom::relink` does) would skip "Read Metadata from Files". It stays an option for later.

## Consequences

- Lightroom picks up flags and edits at import, or via Metadata > Read Metadata from Files for photos it already has. With auto-write off, the user must Save Metadata to Files first, or catalog-only metadata is replaced (documented in the research note and in the dry run).
- Fallbacks (ADR 0001): an unparseable sidecar is left alone and reported. Missing as-shot WB or an unreadable photo size skips only that value. No AI model means AI keywords are left as they are.
- Tone and colour values are approximate equivalents, not identical renders.
