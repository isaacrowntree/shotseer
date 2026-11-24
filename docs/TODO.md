# TODO

What's next, most useful first. Each feature's detail is in the "Next" section of its research note.

## Check with the real tools first
- [ ] **XMP in Lightroom**: on one day: Save Metadata to Files in Lightroom → `siftshot xmp <day> --dry-run` → run it → Read Metadata from Files. Confirm flags, exposure, crop + angle on a portrait shot, and that a flag-only sidecar doesn't reset catalog edits. ([lightroom-xmp.md](research/lightroom-xmp.md))
- [ ] **Face checks on more days**: contact sheets of "Eyes closed" / "Soft face" across several shoots; how often exported frames get flagged. ([faces.md](research/faces.md))
- [ ] **Dust on more days**: HTML report with before/after crops at several apertures. ([dust/README.md](research/dust/README.md))
- [ ] **Sync round trip** Mac (travel) ⇄ PC (main) with the Windows app, pairing included, before trusting "free space" on a trip.

## Picks that match the owner's taste
- [ ] Retrain the taste model automatically (after imports and as flags change); today only `siftshot index --exports` trains it.
- [ ] Replace the fixed 15%-of-the-day pick share with one learned from how many he usually keeps per shoot.
- [ ] Rerun the burst evaluation with faces on vs `--no-faces` against current `exports.tsv` (baseline 45.5%); tune the face weights.
- [ ] Tell "looking down" from blinking (head pitch from the face mesh).

## Dust
- [ ] Removal in the edit: divide specks out in linear light, heal fallback; both `develop.rs` and `gldevelop.ts`; "Remove dust" per photo / per day.
- [ ] "Visualize spots" overlay and a Dust filter in the day view.
- [ ] Aperture model per speck (predict faint wide blobs at f/1.8–2.8 from narrow-aperture maps).
- [ ] Body map across days (specks appearing/disappearing; seed sparse days).
- [ ] Specks → `crs:RetouchAreas` in the XMP writer so Lightroom gets the dust fixes.

## Mac parity
- [ ] Face checks via Apple Vision (`Engine` has room for a second variant); compare with Windows on the same photos.
- [ ] Timings natively on Windows and on the M3 Pro for faces and dust.

## Lightroom
- [ ] `siftshot xmp` warns about photos with catalog-only metadata (read the catalog read-only).
- [ ] App button to refresh sidecars for a day / the library (CLI only now).
- [ ] Optional: write flags straight into the catalog while Lightroom is closed, with a backup.
- [ ] Sync: a sidecar changed on both machines lands as `DSC1_1.xmp`.

## Tethered shooting (A7 V)
- [x] Receive the camera's FTP transfer (2026-11-24): `src/tether.rs`, `siftshot tether`, Settings → "Receive shots from the camera"; the open day refreshes as shots are filed. Integration tests (`tests/tether.rs`) simulate the camera over Wi-Fi and USB, on Linux and natively on Windows; not yet tried with the camera.
- [ ] **Try it with the A7 V**: Wi-Fi to the PC, then USB/LAN; check what its FTP client sends (passive mode, folders, re-sends) and the Windows firewall prompt on first use.
- [ ] In the field: the laptop's hotspot (Windows Mobile Hotspot / Mac Internet Sharing); check the camera's Wi-Fi Direct can't be used for FTP.
- [ ] Files the import rules leave out (JPEG twins when RAW only, re-sent shots) collect in `.siftshot/tether/left-out`: set the camera to send RAW only, or add a cleanup.
- [ ] A port change applies after restarting siftshot; a live "receiving…" indicator in the sidebar.
- Decided 2026-11-24: no camera control from the computer (no Sony Camera Remote SDK, no libgphoto2); receiving shots is all that's needed.

## Bigger items, later
- [ ] True raw develop for Sony ARW (edits/exports now use the embedded JPEG).
- [ ] Search by any phrase (SigLIP 2 text encoder; ONNX on Windows, MLX on Mac).
- [ ] HLG/HDR video previews tone-mapped.
- [ ] Phone/GoPro clip times in DST.
- [ ] Notarise the Mac app.

## Housekeeping
- [ ] `tests/sync` crashed once (SIGSEGV) in a full `cargo xtask check` on 2026-11-22; 73 reruns alone and under load passed. Watch for it.
- [ ] Remove stale agent worktrees in `.claude/worktrees/` (and the dust clone under `~/focalcut/.claude/worktrees/`).
