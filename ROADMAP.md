# Roadmap

What's next, most useful first. Each feature's detail is in the "Next" section of its research note
under [docs/research](docs/research/README.md). Ideas and help are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md).

## Check against the real tools
- [ ] **XMP in Lightroom**: on one day: Save Metadata to Files in Lightroom → `siftshot xmp <day> --dry-run` → run it → Read Metadata from Files. Confirm flags, exposure, crop + angle on a portrait shot, and that a flag-only sidecar doesn't reset catalog edits. ([lightroom-xmp.md](docs/research/lightroom-xmp.md))
- [ ] **Face checks on more days**: contact sheets of "Eyes closed" / "Soft face" across several shoots; how often exported frames get flagged. ([faces.md](docs/research/faces.md))
- [ ] **Dust on more days**: HTML report with before/after crops at several apertures. ([dust/README.md](docs/research/dust/README.md))
- [ ] **Sync round trip** Mac (travel) ⇄ Windows (main) with the installed apps, pairing included.

## Picks that match your taste
- [ ] Retrain the taste model automatically (after imports and as flags change); today only `siftshot index --exports` trains it.
- [ ] Replace the fixed 15%-of-the-day pick share with one learned from how many you usually keep per shoot.
- [ ] Rerun the burst evaluation with faces on vs `--no-faces` against real exports (baseline 45.5%); tune the face weights.
- [ ] Tell "looking down" from blinking (head pitch from the face mesh).

## Dust
- [x] Removal in the edit: specks divided out in linear light (heal for opaque ones on smooth areas), in both `develop.rs` (`dust::remove`) and `gldevelop.ts` (`gldust.ts`), parity-checked; "Remove dust" per photo / per day (library, Tauri commands, `siftshot dust --remove`).
- [x] "Visualize spots" view (WebGL) and a Dust filter in the day view (minimal; Streams D/E style them).
- [x] Aperture model per speck (predicts faint wide blobs at f/1.8–2.8; skips those too faint to matter).
- [x] Body map across days (seeds sparse days; specks appearing/gone).
- [x] Specks → `crs:RetouchAreas` in the XMP writer.
- [ ] **Try it on real days** at several apertures: `siftshot dust <day> --sheet <dir>`, then tune ([dust/README.md](docs/research/dust/README.md)).
- [ ] Windows: WIC scaled JPEG decode for the dust pass (macOS uses ImageIO's hardware decode).
- [x] Hairs: found as lines and taken out as chains of dabs (EVAL #17; #16 still missed).
- [ ] Texture false positives that pass the 3-scene vote (EVAL day A 78.5 %, 89.5 %): removal no longer harms (the in-photo check), detection still reports them.
- [ ] Days of wide apertures (EVAL day B, 4 / 17): seed from narrow-aperture days of the body.
- [ ] UI e2e: "Remove dust" on a fixture photo + GPU-vs-export parity with spots (Stream T).

## Mac parity
- [ ] Face checks via Apple Vision (`Engine` has room for a second variant); compare with Windows on the same photos.
- [ ] Timings natively on Windows and Apple Silicon for faces and dust.

## Lightroom
- [ ] `siftshot xmp` warns about photos with catalog-only metadata (read the catalog read-only).
- [ ] App button to refresh sidecars for a day / the library (CLI only now).
- [ ] Optional: write flags straight into the catalog while Lightroom is closed, with a backup.
- [ ] Sync: a sidecar changed on both machines lands as `DSC1_1.xmp`.

## Tethered shooting
- [x] Receive the camera's FTP transfer: `siftshot tether`, Settings → "Receive shots from the camera"; the open day refreshes as shots are filed. `tests/tether.rs` simulates the camera over Wi-Fi and USB.
- [ ] **Try it with a real camera** (Sony A7 V first): Wi-Fi to the PC, then USB/LAN; check what its FTP client sends (passive mode, folders, re-sends) and the Windows firewall prompt on first use.
- [ ] In the field: the laptop's hotspot (Windows Mobile Hotspot / Mac Internet Sharing); check the camera's Wi-Fi Direct can't be used for FTP.
- [ ] Files the import rules leave out (JPEG twins when RAW only, re-sent shots) collect in `.siftshot/tether/left-out`: set the camera to send RAW only, or add a cleanup.
- [ ] A port change applies after restarting siftshot; a live "receiving…" indicator in the sidebar.
- [x] **USB, receive-only** (`tether::usb`): Windows Portable Devices (`WPD_EVENT_OBJECT_ADDED`) and macOS ImageCaptureCore (`didAddItems`), into the same staging and importer as FTP. Built and run without a camera on both; fake-camera tests.
- [ ] **Try USB with real bodies** (manual plan in [tethering.md](docs/research/tethering.md)): Nikon Z (MTP/PTP) first. If Sony/Canon/Fujifilm send no standard ObjectAdded, decide whether listening to their vendor events (or polling the newest folder) is still "no camera control".
- [ ] Test FTP with a Nikon (Z8/Z9/Z6III) and a Canon (R5/R6 II/R3) body: passive mode, folder commands, FTPS off.
- [ ] Sync and dust don't look inside segments yet (sync flattens a travel machine's segments into the day).
- Not planned: controlling the camera from the computer (Sony Camera Remote SDK, libgphoto2). siftshot receives shots; the camera stays in charge.

## Bigger items, later
- [ ] True raw develop for Sony ARW (edits/exports now use the embedded JPEG).
- [ ] Search by any phrase (SigLIP 2 text encoder; ONNX on Windows, MLX on Mac).
- [ ] HLG/HDR video previews tone-mapped.
- [ ] Phone/GoPro clip times in DST.
- [ ] Notarise the Mac app.

## Known issues
- [ ] `tests/sync` crashed once (SIGSEGV) in a full `cargo xtask check`; dozens of reruns alone and under load passed. Watch for it.
