# What Lightroom Classic reads from XMP (2026-11-22)

How siftshot's flags, edits and AI tags reach Lightroom Classic. Decision: ADR 0005. Code: `src/xmp/`.

## Evidence

- **The owner's own files.** Three sidecars Lightroom wrote in `D:\Photos\Library` (LrC 14.5.1, 15.3, 15.4.1, Windows) were read (copies only). All three carry `xmpDM:pick="0"`, `crs:ProcessVersion="15.4"`, `crs:WhiteBalance="As Shot"` with the computed `crs:Temperature`/`crs:Tint`, the full `crs:` set with `crs:HasSettings="True"`, and nested `rdf:Description`s inside `crs:MaskGroupBasedCorrections` and `crs:Look`. Their attributes sit one per line, three spaces in. Each round-trips byte for byte through `xmp::doc` (the ignored test `real_sidecars_round_trip`).
- **The owner's catalog** (a copy of `I:\Lightroom\Lightroom Catalog-v13-3.lrcat`): 331 picks and 1 reject in `Adobe_images.pick`, and 288 five-star ratings. `AgMetadata_autoWriteXmp = 0`, so "Automatically write changes into XMP" is **off**. Most catalog metadata is in no file at all.
- **Flags in XMP.** Lightroom Classic 13.2 (Feb 2024) release notes: "Support to read and write flag states to XMP"; Lightroom Queen: "When reading metadata from and writing metadata to the files, Lightroom now includes flags" (made for Lightroom Desktop; Bridge ignores them). The field is `xmpDM:pick` (ExifTool lists `XMP-xmpDM:Pick`, integer): `1` pick, `0` none, `-1` reject. Lightroom Desktop also writes `xmpDM:good`, but LrC doesn't (absent from the owner's sidecars). The older belief that flags are catalog-only is out of date.
- **Rating -1.** Bridge writes `xmp:Rating=-1` for reject. Old forum reports say Lightroom ignores it (the photo shows unrated). It isn't used.
- **Which files Lightroom reads sidecars for.** Raw files: `<stem>.xmp` (the extension is replaced; darktable-style `DSC1.ARW.xmp` is never read). JPEG/TIFF/PNG/HEIC: the embedded XMP only. DNG: per Thomas Knoll (Adobe), a sidecar is read when it is newer than the DNG, and ignored if its `photoshop:SidecarForExtension` names another extension. Lightroom itself always embeds into DNGs.
- **Crop geometry.** Measured against crops in the catalog. `CropLeft/Top/Right/Bottom` are where the crop's own corners fall on the unrotated photo. They are in the **sensor's** orientation: for portrait (DA/BC) photos `croppedWidth = (R-L)·7008` and `croppedHeight = (B-T)·4672` exactly. The rotation is `source = R(CropAngle)·frame` about the centre, with y pointing down. Two straighten-only crops (CropAngle -4.309 and -0.875691 on 3:2) reproduce to 6 decimals in the tests. darktable's `src/develop/lightroom.c` agrees on the sensor orientation. So siftshot angle = −CropAngle, which is what `develop.rs` already said.

Sources: [LrC 13.2 flags thread](https://community.adobe.com/t5/lightroom-classic-discussions/lrc-v13-2-and-flags-in-xmp/m-p/14440118), [flag-not-saved bug](https://community.adobe.com/t5/lightroom-classic-bugs/flag-not-saved-to-xmp-if-xmp-pick-missing-from-file-metadata/idi-p/14479660), [Lightroom Queen 2024-02](https://www.lightroomqueen.com/whats-new-in-lightroom-2024-02/), [ExifTool XMP tags](https://exiftool.org/TagNames/XMP.html), [digiKam xmpDM:pick request](https://mail.kde.org/pipermail/digikam-users/2024-September/036504.html), [DNG sidecar thread (Thomas Knoll)](https://community.adobe.com/t5/lightroom-classic-discussions/p-lrc-reads-metadata-for-a-dng-from-an-associated-sidecar/m-p/13229135), [FastRawViewer on Lr reject](https://www.fastrawviewer.com/node/359), [darktable lightroom.c](https://github.com/darktable-org/darktable/blob/master/src/develop/lightroom.c).

## Mapping

| siftshot | XMP | Notes |
|---|---|---|
| pick / reject / none | `xmpDM:pick` 1 / -1 / 0 | Read at import and by Read Metadata from Files (LrC ≥ 13.2) |
| exposure (EV) | `crs:Exposure2012` | Same unit; Lightroom rolls off highlights, siftshot is a plain gain |
| contrast, highlights, shadows | `crs:Contrast2012`, `Highlights2012`, `Shadows2012` | 1:1 on ±100. Approximate: siftshot's are simple curves, Lightroom's are local tone mapping |
| vibrance, saturation | `crs:Vibrance`, `crs:Saturation` | 1:1; +100 roughly doubles saturation in both |
| temp, tint | `crs:WhiteBalance=Custom`, `crs:Temperature` (K), `crs:Tint` | Raw WB is absolute, so it is converted from Lightroom's as-shot values: ln(R/B) moves about 0.00736 per mired; tint is 1:1. Needs the as-shot values that Lightroom writes into the sidecar; without them, WB isn't carried and the run says so |
| angle + crop | `crs:HasCrop`, `CropTop/Left/Bottom/Right`, `CropAngle` | Exact geometry (see above), converted into the sensor's orientation |
| AI tags (opt-in) | `lr:hierarchicalSubject` `siftshot\|tag` + `dc:subject` tag | All of them can be filtered or deleted as the `siftshot` keyword |
| — | `crs:ProcessVersion` 15.4, `crs:HasSettings` True, `xmp:MetadataDate` | Written when siftshot writes develop settings / changes anything |

Lost or approximate: tone and colour only look alike, they don't match (different maths). Raw white balance needs Lightroom's as-shot temperature. JPEG/HEIC-only shots get nothing, because siftshot never writes into originals. Suggested ★ picks aren't flags until the user accepts one.

## Merge rules

Bookkeeping lives under `siftshot:` (`http://siftshot.github.io/ns/1.0/`): `Pick`, `Develop` (the values it wrote), `AsShot`, `Tags`, `Subjects`. A property group siftshot owns (flag, develop, AI keywords) is replaced only when one of these holds:

- Lightroom's value is still neutral.
- It is still exactly what siftshot last wrote.
- The user has just changed it in siftshot (write-through: `Force`).

Otherwise Lightroom's value stays, and `siftshot xmp` reports "kept". Everything else in the file, and every byte of it, is untouched. Writes go to a temp file in the same folder, are fsynced, then renamed over the sidecar. A sidecar that changed since it was read is not overwritten. If Lightroom drops the `siftshot:` namespace when it rewrites a sidecar, siftshot simply treats the values as Lightroom's (the safe side).

## For the owner

Auto-write is off in his catalog, so catalog-only ratings, edits and keywords would be lost by "Read Metadata from Files" on a photo whose sidecar lacks them. The safe order is:

1. In Lightroom, select the photos and run Metadata > Save Metadata to Files.
2. Preview the changes: `siftshot xmp "D:\Photos\Library\2026\<day>" --dry-run`.
3. Run the same command without `--dry-run`.
4. In Lightroom, run Metadata > Read Metadata from Files.

For new shoots, cull in siftshot before Lightroom import: the sidecars are read at import.

## Next

- Not verified in Lightroom itself (it can't run here). Manual check: import a test folder with a siftshot-written ARW sidecar (pick, reject, exposure, crop + angle on a portrait photo) and confirm the flags, values and crop.
- Whether "Read Metadata from Files" resets catalog develop settings when a sidecar has no `crs:` at all (flag-only sidecar). Until checked, follow the safe order above.
- `siftshot xmp` could read the catalog (read-only) and warn about photos that have catalog-only metadata and no sidecar.
- Optional: writing flags straight into the catalog (`Adobe_images.pick`), like `merge` relinks. This would only run while Lightroom is closed, with a backup first (see `lightroom.rs`). Not implemented.
- Sync: a sidecar changed on the travel machine and on the main library lands as `DSC1_1.xmp` (name clash). Flags and edits themselves sync fine and regenerate the main library's sidecar.
- App: the Settings toggles exist. A UI action to run the refresh for a day or library (now CLI only) is still to do.
- DNG sidecars depend on the sidecar being newer than the DNG. If Lightroom later embeds into the DNG, re-run the refresh.
