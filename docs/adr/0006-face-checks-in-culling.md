# 0006. Face checks in culling: YuNet + MediaPipe Face Mesh through ONNX Runtime

- Status: accepted; macOS uses Apple Vision (added 2026-11-27, see the last section)
- Date: 2026-11-22

## Context

siftshot's first users shoot people (events, dance, church, festivals; stage light, night, motion). The rejects they
care about most are closed eyes and soft faces, which frame-level sharpness can't see. Models must be
small, fast, and licensed for an MIT project that may be used commercially, which rules out InsightFace
(SCRFD, buffalo, 2d106: non-commercial).

## Decision

1. **Models** (the `face-models` component, ADR 0003; Windows and Linux):
   - Detector: OpenCV Zoo **YuNet** (`opencv/face_detection_yunet`, newest float `face_detection_yunet_<yyyymon>.onnx`), **MIT**. Boxes + 5 points.
   - Landmarks: Google MediaPipe **Face Mesh V2** (Face Landmarker's `face_landmarks_detector`, 478 points), **Apache-2.0**, as ONNX from `fernandotonon/QtMeshEditor-models` `mocap/face/face_landmarks.onnx` (a direct conversion with a parity check against MediaPipe; the repo's NOTICE states Apache-2.0).
   - Eye state: MediaPipe's **blendshape** model from the same repo (`face_blendshapes.onnx`, Apache-2.0); `eyeBlinkLeft/Right` give eye closure 0..1. The eye aspect ratio from the mesh is kept alongside for comparing engines.
   - Each file is checked against its Hugging Face LFS sha256; the version is the three checksums.
2. **Pipeline** (`src/faces/`): the culling decode at 1/4 scale (1752 px for a Sony A7 V preview) is reused. YuNet runs on the whole picture at 640 px and on 640 px tiles of it at 960 px (YuNet's published graph has a fixed 640×640 input). Faces too small to be a main subject skip the mesh. The mesh runs twice per face (ROI from YuNet's eyes, then from the mesh, as MediaPipe tracks) and also rejects non-faces (presence < 0.5: backs of heads). Main-subject faces with an inter-ocular distance under 60 px are looked at again in a crop of the 1/2-scale decode.
3. **Main subjects**: faces at least 2.5% of the short side tall and at least 60% of the largest face's height. A crowd shot (largest face under 2.5%) has none, so it isn't judged. Eyes are judged only on faces with inter-ocular ≥ 22 px and facing the camera (nose within ±0.25 of the eyes' midpoint along the eye line), so profiles and turned heads are never "eyes closed". The more open eye decides (winks, hair over one eye).
4. **Verdicts** (`cull::analyse`): *Eyes closed* when a main face's closure ≥ 0.5. *Soft face* when the frame isn't already soft and the largest main face's sharpness (Laplacian energy of the brows-to-lip square built from the eye and nose points, downsampled to 80 px) is under 0.33 of the same subject's best in its stack (matched by place and size). In a stack, the pick loses 0.3 × the share of closed main faces and 0.3 × (1 − √(face / best face)). Flagged frames aren't suggested picks and count as "Skip".
5. **Speed and caching**: faces live in the cull cache entry with the engine id (`onnx:<models version>:f1`); another engine or version re-measures (ADR 0001; cache file `cull-v4.json`). The app culls without waiting for faces, measures them in the background and emits `cull-faces`; the day view re-culls.
6. **Degrade**: no models or no ONNX Runtime → `Engine::load` is None → no face fields, culling as before.

## Consequences

- One more ~6 MB download; the CPU does the work (no GPU needed; a GPU round trip costs more than these models).
- Cost on the Core Ultra 9 285K (CPU only): ~100 ms of one core per photo (YuNet 33 ms, mesh 24 ms, blendshapes 1 ms, 1/2-scale re-decode 27 ms averaged over photos), ~19–21 ms per photo across all cores, so a 300-photo day's faces fill in within ~6–7 s after the first pass.
- The landmark/blendshape ONNX files come from a third-party conversion rather than Google; if that repo disappears, the component reports an error and face checks stay off (or keep the installed copy).
- macOS: see below.

## Addendum 2026-11-27: Apple Vision on macOS

The macOS engine is Apple's Vision framework (`src/faces/vision.rs`): face rectangles with roll/yaw/pitch,
76-point landmarks on those faces, and face capture quality. Vision has no blink output, so eye closure is
the eye contour's aspect ratio mapped onto the blendshape scale (calibrated on CEW, docs/research/faces.md);
face sharpness uses the same eye + nose region as the ONNX engine. Nothing is downloaded, so face checks
are on by default on a Mac. The chain on every OS is: Vision (macOS) → the ONNX models if installed →
off with a sentence (`Engine::why_off`); `SIFTSHOT_FACES=vision|onnx|off` forces a step. Both engines now
report head pitch (Vision directly, ONNX from the mesh's depth): a head pitched 20° or more down isn't
judged for closed eyes. Vision also scores the whole picture (aesthetics, macOS 15+; a feature print), stored
with the faces. The burst rule weighs aesthetics at 0.15 (it predicts human quality scores better than
sharpness on BID, LIVE Challenge and AADB; docs/research/faces.md) and face capture quality at 0; both
terms are off where an engine has no scores (Windows), per ADR 0001. On the Mac, Vision skips the full-size
second look (speed), so small faces get no face-sharpness verdict there.

Each engine keeps detections from its own confidence cutoff (2026-11-27): YuNet 0.7 as before, Vision
0.6. Vision scores clear faces lower than YuNet, close-ups filling the frame in the 0.6s; the shared
0.7 dropped 29% of GFIQA-20k's faces. At 0.6 Vision finds 98% of them, CEW's closed-eye precision and
false rejects are unchanged, and small-face recall rises (docs/research/faces.md, "Detector confidence"). A Vision request that
fails is retried (transient failures twice, with a short pause), then run on the CPU only; if it still
fails, the photo's faces are recorded as not measured (measured again later), never as "no faces".
