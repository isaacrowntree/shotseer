# Roadmap

What's next, most useful first. Each feature's detail is in the "Next" section of its research note
under [docs/research](docs/research/README.md). Ideas and help are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md).

## Check against the real tools
- [ ] **XMP in Lightroom**: on one day: Save Metadata to Files in Lightroom → `shotseer xmp <day> --dry-run` → run it → Read Metadata from Files. Confirm flags, exposure, crop + angle on a portrait shot, and that a flag-only sidecar doesn't reset catalog edits. ([lightroom-xmp.md](docs/research/lightroom-xmp.md))
- [ ] **Face checks on more days**: contact sheets of "Eyes closed" / "Soft face" across several shoots; how often exported frames get flagged. ([faces.md](docs/research/faces.md))
- [ ] **Dust on more days**: HTML report with before/after crops at several apertures. ([dust/README.md](docs/research/dust/README.md))
- [ ] **Sync round trip** Mac (travel) ⇄ Windows (main) with the installed apps, pairing included.

## Picks that match your taste
- [x] Retrain the taste model automatically when picks, flags or embeddings change (`ml::retrain_if_stale`: the app after each cull, `shotseer index` without `--exports`).
- [x] The share of a day that gets suggested is learned from how many you usually keep per shoot (median over culled days; 15% until 3 days say otherwise).
- [ ] Rerun the burst evaluation with faces on vs `--no-faces` against real exports (baseline 45.5%); tune the face weights.
- [x] Tell "looking down" from blinking: head pitch from Vision (Mac) and the mesh's depth (Windows); pitched ≥ 20° down isn't judged for closed eyes.
- [ ] Calibrate the mesh pitch's zero against Vision on real photos (`faceeval agree`), and the 20° threshold on real "looking down" frames.
- [x] Vision aesthetics in the burst rule at 0.15 (best predictor of human quality on BID / LIVE Challenge / AADB); confirm within bursts on real exports (`faceeval bursts`). Face capture quality stays 0 (GFIQA run pending).
- [ ] Culling gaps (see [faces.md](docs/research/faces.md#culling-gaps-and-plan-nov-2026)): near-duplicates across the whole shoot, per-person coverage, smiles, exposure reasons, panning vs blur.

## Dust
- [x] Removal in the edit: specks divided out in linear light (heal for opaque ones on smooth areas), in both `develop.rs` (`dust::remove`) and `gldevelop.ts` (`gldust.ts`), parity-checked; "Remove dust" per photo / per day (library, Tauri commands, `shotseer dust --remove`).
- [x] "Visualize spots" view (WebGL) and a Dust filter in the day view (minimal; Streams D/E style them).
- [x] Aperture model per speck (predicts faint wide blobs at f/1.8–2.8; skips those too faint to matter).
- [x] Body map across days (seeds sparse days; specks appearing/gone).
- [x] Specks → `crs:RetouchAreas` in the XMP writer.
- [ ] **Try it on real days** at several apertures: `shotseer dust <day> --sheet <dir>`, then tune ([dust/README.md](docs/research/dust/README.md)).
- [ ] Windows: WIC scaled JPEG decode for the dust pass (macOS uses ImageIO's hardware decode).
- [x] Hairs: found as lines and taken out as chains of dabs (EVAL #17; #16 still missed).
- [ ] Texture false positives that pass the 3-scene vote (EVAL day A 78.5 %, 89.5 %): removal no longer harms (the in-photo check), detection still reports them.
- [ ] Days of wide apertures (EVAL day B, 4 / 17): seed from narrow-aperture days of the body.
- [ ] UI e2e: "Remove dust" on a fixture photo + GPU-vs-export parity with spots (Stream T).

## Straighten
- [ ] "Auto" button in the develop panel: `autoStraighten` returns `{ angle, confidence, source }`; set the edit's angle to `angle` (it is measured on the photo as shot, so it replaces the angle, it doesn't add), "Already level" at 0, "No horizon found" when `angle` is null. ([README.md#horizon](docs/research/README.md))
- [ ] Optional: GeoCalib as an ONNX component (both platforms) to confirm the line-based answer (90% → 96% within 1° on MegaDepth).

## Mac parity
- [x] Face checks via Apple Vision (`faces::vision`): built in, on by default; Vision → ONNX models → off, each forceable with `SHOTSEER_FACES`.
- [ ] Compare Vision with ONNX on the same real photos (`faceeval agree`; CEW done, see faces.md).
- [ ] Timings natively on Windows and Apple Silicon for faces and dust (M3 Pro measured under heavy load, upper bounds in faces.md / dust README: rerun idle; Windows native still to do). Target: 1,000 shots culled with faces < 30 s.

## Lightroom
- [ ] `shotseer xmp` warns about photos with catalog-only metadata (read the catalog read-only).
- [ ] App button to refresh sidecars for a day / the library (CLI only now).
- [ ] Optional: write flags straight into the catalog while Lightroom is closed, with a backup.
- [ ] Sync: a sidecar changed on both machines lands as `DSC1_1.xmp`.

## Tethered shooting
- [x] Receive the camera's FTP transfer: `shotseer tether`, Settings → "Receive shots from the camera"; the open day refreshes as shots are filed. `tests/tether.rs` simulates the camera over Wi-Fi and USB.
- [ ] **Try it with a real camera** (Sony A7 V first): Wi-Fi to the PC, then USB/LAN; check what its FTP client sends (passive mode, folders, re-sends) and the Windows firewall prompt on first use.
- [ ] In the field: the laptop's hotspot (Windows Mobile Hotspot / Mac Internet Sharing); check the camera's Wi-Fi Direct can't be used for FTP.
- [ ] Files the import rules leave out (JPEG twins when RAW only, re-sent shots) collect in `.shotseer/tether/left-out`: set the camera to send RAW only, or add a cleanup.
- [ ] A port change applies after restarting shotseer; a live "receiving…" indicator in the sidebar.
- [x] **USB, receive-only** (`tether::usb`): Windows Portable Devices (`WPD_EVENT_OBJECT_ADDED`) and macOS ImageCaptureCore (`didAddItems`), into the same staging and importer as FTP. Built and run without a camera on both; fake-camera tests.
- [ ] **Try USB with real bodies** (manual plan in [tethering.md](docs/research/tethering.md)): Nikon Z (MTP/PTP) first. If Sony/Canon/Fujifilm send no standard ObjectAdded, decide whether listening to their vendor events (or polling the newest folder) is still "no camera control".
- [ ] Test FTP with a Nikon (Z8/Z9/Z6III) and a Canon (R5/R6 II/R3) body: passive mode, folder commands, FTPS off.
- [ ] Sync and dust don't look inside segments yet (sync flattens a travel machine's segments into the day).
- Not planned: controlling the camera from the computer (Sony Camera Remote SDK, libgphoto2). shotseer receives shots; the camera stays in charge.

## Other makes (Sony is complete)
- [ ] **Canon and Fujifilm JPEG/HEIF: check for a double lens correction.** Their in-camera correction settings aren't read (Fujifilm corrects distortion in JPEGs for XF lenses; Canon when switched on), so the lens step may lay lensfun on a picture the camera already corrected. Check on a sample; if it does, read the settings (Canon's maker-note lens correction block, Fujifilm's RAF/JPEG maker notes) into `lens::exif::InCamera`. Raw develops are covered: the fit tries with and without the warp (ADR 0023 addendum, 2026-12-04).
- [ ] Panasonic RW2 ISO (its own tag 0x0017; the TIFF walk reads only EXIF's).
- [ ] Panasonic G9 RW2 sample: craft-raw's frame lands 0.95 px of 1024 off the camera's, so it gets the camera's picture.

## Bigger items, later
- [x] True raw develop for Sony ARW (ADR 0023: every Sony mode read by craft-raw, matched to the camera's picture).
- [x] **HDR and NR sets merged** (the A7 V's Shooting for HDR and NR Shooting, `rawdev::merge`): one photo, merged on the sensor data, Edit's Merge sliders.
- [ ] **HDR merge of hand-shot brackets**: a bracket stack (`stacks`, kind bracket) merged into one photo from the frames' raw mosaics: aligned, weighted by exposure in linear light, ghosts taken from one frame; stacked with its originals as a tool output, edited and exported like any raw (HDR export with gain map included).
- [ ] **Publish HDR** (ADR 0029): needs Nexxara to serve a display-size HDR rendition untouched to HDR browsers (Cloudflare Image Resizing drops gain maps; contract v1.4: Shotseer uploads it beside the original, watermarks drawn in); then `publish … --hdr` and a tick in the Publish sheet. Test with `examples/hdrchart.rs`.
- [x] Search by any phrase (SigLIP 2 text encoder; ONNX on Windows, MLX on Mac). Stream LIB, with find similar, near-duplicates, smart collections, keywords/IPTC and offline browsing.
- [ ] HLG/HDR video previews tone-mapped.
- [ ] Phone/GoPro clip times in DST.
- [ ] Notarise the Mac app (Developer ID; the signing and notarise path is ready, ADR 0013). Until then Mac users build their own with `./build-mac.sh`.

## Known issues
- [ ] `tests/sync` crashed once (SIGSEGV) in a full `cargo xtask check`; dozens of reruns alone and under load passed. Watch for it.
