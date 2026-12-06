# Architecture decisions

The product was called Siftshot until 2026-12-05 ([0031](0031-renamed-shotseer.md)); the decisions below were
rewritten to the new name with everything else, so their names match the code.

| # | Decision | Status |
|---|---|---|
| [0001](0001-always-latest-degrade-not-compat.md) | Always run the latest of everything; degrade instead of staying backwards compatible | Accepted, 2026-11-21 |
| [0002](0002-velopack-installer-and-self-update.md) | Velopack for the installer and self-update | Accepted, 2026-11-21 |
| [0003](0003-components-downloaded-at-latest.md) | Heavy dependencies are components, downloaded at their latest versions | Accepted, 2026-11-21 |
| [0004](0004-mlx-for-ai-on-apple-silicon.md) | MLX runs the AI on Apple Silicon | Accepted, 2026-11-21 |
| [0005](0005-lightroom-via-xmp-sidecars.md) | Lightroom Classic gets shotseer's flags and edits through XMP sidecars | Accepted, 2026-11-22 |
| [0006](0006-face-checks-in-culling.md) | Face checks in culling: YuNet + MediaPipe Face Mesh through ONNX Runtime; Apple Vision on macOS | Accepted, 2026-11-22; Vision 2026-11-27 |
| [0007](0007-sensor-dust-from-the-stack.md) | Sensor dust is found by stacking a body's photos, in sensor coordinates, over smooth areas only | Accepted, 2026-11-22 |
| [0008](0008-libunftp-for-tethering.md) | Tethering's FTP server is libunftp | Accepted, 2026-11-26 |
| [0009](0009-tauri-specta-for-commands-and-events.md) | The UI's commands, events and types are generated from Rust with tauri-specta (ts-rs removed) | Accepted, 2026-11-26 |
| [0010](0010-marks-and-selection-model.md) | Marks travel with shots; selection lives in state | Accepted, 2026-11-27 |
| [0011](0011-keyboard-map.md) | The keyboard map follows Lightroom Classic, with listed departures | Accepted, 2026-11-27 |
| [0012](0012-ui-test-on-every-platform.md) | The UI test runs on Windows, macOS and Linux with real input | Accepted, 2026-11-27 |
| [0013](0013-mac-distribution-developer-id.md) | macOS distribution: hardened runtime, notarised later, built by users until then; not sandboxed; Apple silicon only | Accepted, 2026-11-27 |
| [0014](0014-mac-native-video-and-imageio.md) | On the Mac, Apple's decoders come first: native 4:2:2 HEVC, AVFoundation clip frames, ImageIO for HEIF | Accepted, 2026-11-27 |
| [0015](0015-mlx-jit-kernels.md) | MLX builds with JIT kernels; nothing version-locked ships beside the app (amends 0004) | Accepted, 2026-11-27 |
| [0017](0017-dual-licence.md) | Shotseer is dual-licensed MIT OR Apache-2.0 | Accepted, 2026-11-27 |
| [0016](0016-lens-correction.md) | Lens correction: the file's own data first, lensfun as a downloaded component, never twice | Proposed, 2026-11-27 |
| [0018](0018-people.md) | People: ArcFace by default, SFace for commercial use and as the fallback; local, opt-in, incremental clustering | Accepted, 2026-11-27 |
| [0019](0019-scope-from-lightcraft-and-lightroom.md) | What Shotseer takes from LightCraft and Lightroom (basics, copy/paste settings, history, stacks, map, export extras, CLI catalog import) and leaves to them (colour science, curves, masks, heal, virtual copies, print) | Accepted, 2026-11-28 |
| [0020](0020-per-photo-state-registry.md) | Per-photo state: one registry of stores; moves outside Shotseer re-attach by exact content identity; edits travel in sidecars | Accepted, 2026-11-28 |
| [0021](0021-shotseer-as-a-front-end-for-tools.md) | Shotseer as the desktop front end for the owner's tools (CLI contract, tools as components) and publishing to Nexxara | Accepted, 2026-11-28 |
| [0022](0022-map-place-names-and-tiles.md) | The map: GeoNames place names as a downloaded component, OpenStreetMap tiles on by default (owner's choice) under the OSMF policy, a bundled offline outline; place tagging into Lightroom's IPTC fields, never over a place | Accepted, 2026-11-29 |
| [0023](0023-raw-develop-matched-to-the-camera.md) | Raw photos are developed from their sensor data (sensor data read by LightCraft's craft-raw, Core Image on a Mac for what it doesn't read), matched per photo to the camera's own JPEG; thumbnails keep the embedded previews | Accepted, 2026-11-30 |
| [0024](0024-face-keepouts-and-person-lift.md) | Face keep-outs live in the upright photo, are found on the developed render four ways and checked automatically; the subject lift can follow the people's outline (Vision's matte, adapting to the surroundings) | Accepted, 2026-11-30 |
| [0025](0025-phone-library.md) | The phone library: a web app served over HTTPS on the LAN, named `<install-id>.shotseer.<zone>` through a DNS broker Worker, Let's Encrypt by DNS-01, paired per phone, read-only | Accepted, 2026-11-30 |
| [0026](0026-the-check-fixes-what-it-finds-and-the-lift-follows-the-subjects.md) | The keep-out check measures Pop and Sheen alone and fixes what it finds (keep-outs added or grown); the people lift follows the subjects and their partners, not the crowd (focalcut's rule, `Mask::people`) | Accepted, 2026-11-30 |
| [0027](0027-the-people-lift-is-whole-and-adapts-to-exposure.md) | The people lift is whole and follows the photo's edges (edge-aware claims, crowd only past an edge or a change of hue, limbs, no holes; partners hand in hand) and adapts to how bright each person is (`matte::tame`) | Accepted, 2026-11-30 |
| [0028](0028-looks-profiles-and-the-lift-check.md) | Looks (built-in and yours, adaptive ones made per photo with both checks) and profiles in Edit, applied directly with Undo and an Amount; the lift check (`liftcheck`) in every people suggestion; brackets and replacing in the Publish sheet | Accepted, 2026-12-01 |
| [0029](0029-hdr-exports-and-preview.md) | HDR: the SDR picture stays, a gain map (`craft-gainmap`) adds what the raw held above white; geometry written once for every layer (`develop::frame`); a per-photo HDR amount; the Edit view's develop as WGSL in the library (WebGPU, WebGL2 by naga) | Accepted, 2026-12-03 |
| [0030](0030-messages-have-one-owner.md) | Messages have one owner: every failure is a `Problem` (kind, sentence, what to do, detail) classified in Rust, worded in one table and shown by `lib/messages` in four tones (note, done with Undo, offer, problem until dismissed) | Accepted, 2026-12-04 |
| [0031](0031-renamed-shotseer.md) | The product is Shotseer: every identifier renamed by one re-runnable script, no aliases; a library's state folder and sidecars, and this computer's settings, data and keychain entries, move once | Accepted, 2026-12-05 |
| [0032](0032-face-retouch.md) | Face retouch (process 6): wrinkles softened in the mid band between two normalised blurs over facial skin only, creases lifted, pores and features kept; the skin mask from a pluggable `SkinSource` (landmarks now, SAM 3 later) | Accepted, 2026-12-06 |
| [0033](0033-person-cutouts-birefnet-within-vision.md) | Person cut-outs: BiRefNet's outline kept to Vision's people along their limbs, an optional macOS component run by a kept-loaded uv worker, made in the background with Vision standing in; mask sources behind one seam (`masks`) | Accepted, 2026-12-06 |
