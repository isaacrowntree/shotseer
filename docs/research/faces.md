# Faces in culling (Nov 2026)

Decision: [ADR 0006](../adr/0006-face-checks-in-culling.md). Code: `src/faces/`, rules in `src/cull.rs`.

## Models considered

| Model | Job | Licence | Verdict |
|---|---|---|---|
| OpenCV Zoo YuNet 2023mar (`opencv/face_detection_yunet` on HF) | detector + 5 points | MIT (LICENSE in the repo, © Shiqi Yu) | **used**; 232 KB, fixed 640×640 input, so tiled for small faces |
| MediaPipe Face Mesh V2 (`face_landmarks_detector`), ONNX by `fernandotonon/QtMeshEditor-models` `mocap/face/` | 478 landmarks + face presence | Apache-2.0 (Google's code and weights; the repo's NOTICE) | **used**; 4.9 MB |
| MediaPipe face blendshapes, same repo | 52 blendshapes incl. eyeBlinkLeft/Right | Apache-2.0 | **used** for eye closure; 1.1 MB |
| Google's own `face_landmarker.task` | the same models | Apache-2.0 | TFLite only; ONNX Runtime can't run it |
| MediaPipe BlazeFace short-range | detector | Apache-2.0 | selfie distances only; YuNet finds far smaller faces |
| InsightFace SCRFD / buffalo / 2d106 | detector, landmarks | non-commercial | excluded |
| OpenCV Zoo eDifFIQA | face image quality | not checked | not needed for a first version |
| SigLIP 2 text prompts on face crops (earlier experiment, `taste/faces.py`) | eyes open / face sharp | Apache-2.0 | weak in the burst evaluation (39.5–41.4%) |

## Measurements (2026-11-22, Core Ultra 9 285K, CPU, ONNX Runtime 1.32)

60 photos of `2026/2026-11-22` (Sony A7 V, 1752×1168 analysis decode), per photo on one core:
YuNet (whole + 2 tiles at 960 px) 33 ms, mesh (2 passes per judged face) 24 ms, blendshapes 1 ms,
the 1/2-scale re-decode for small main faces 27 ms (averaged over all photos), decode 54 ms (already
paid by culling). All cores: ~19–21 ms per photo with faces vs ~6–10 ms without. The first version
tiled at 1280 px (6 tiles) and ran the mesh on every face: 142 ms per photo on one core.

Whole day (295 shots, 54 bursts) from WSL: 6.7 s cold with faces; 10 frames flagged "eyes closed",
1 "soft face" at the final thresholds.

## What was seen by eye (the test day, 295 shots)

- Eyes closed (blink ≥ 0.5 on a main face): of the 10 flagged frames, about 7 are clear blinks or eyes
  shut while looking down; the rest are looking down with lids mostly covering the eyes, or a laughing
  squint. No flags on profiles or the backs of heads after the mesh-presence filter. Eye aspect ratio
  agrees: shut eyes 0.03–0.10, open 0.25–0.35, looking down / squinting 0.15–0.20.
- Soft face: comparing the largest face against the stack's sharpest face regardless of who it was
  flagged 23 frames at 0.4, roughly half of them visibly sharp (different subject, profile, pose).
  With same-subject matching, sharpness only on faces facing the camera, and 0.33, it flags 1 on this
  day (a slightly soft face). Conservative on purpose; not validated beyond this day.
- YuNet mistakes backs of heads and patterned shirts for faces; the mesh's presence score removes them.

## Next

- **Burst evaluation not rerun.** Reuse `taste/evaluate.py`'s protocol on the current `exports.tsv`
  (paths have moved since `picks.json`): run `siftshot cull --json` per day with and without face
  models (`--no-faces`) and compare agreement with exported frames on mixed bursts (baseline 45.5%).
  Also measure how often *exported* frames get "eyes closed" / "soft face" (a false-reject rate, as the
  blur rule was tuned: 9.8% → 0.5%). Tune `eyes_closed`, `face_vs_stack`, `w_eyes`, `w_face` there.
- **Contact sheets for precision across many days** (scratch scripts used here: a per-section HTML sheet
  of face crops with the numbers, and a montage). Only one day was judged.
- **macOS Vision engine** (`VNDetectFaceLandmarksRequest` eye contours → eye aspect ratio mapped to the
  blendshape closure scale; check `VNDetectFaceCaptureQualityRequest`); `Engine` is an enum ready for
  a second variant, and `face_sharpness` uses only eye and nose points so both engines measure the same
  region. Then compare engines on the same photos and report agreement. Until then macOS has no face
  checks (the component isn't offered there; ONNX Runtime isn't installed on Macs).
- Speed on Windows natively (the timings above are WSL/Linux, same CPU) and on the M3 Pro.
- A "soft face" rule for single shots (face vs the frame's own sharpness needs calibrating:
  `face_vs_frame`, off by default).
- Looking down reads as closed eyes to the blendshape model; consider head pitch from the mesh to
  separate "looking down" from blinking if the owner doesn't want those flagged.
- Settings → components: after installing the face models, the app picks them up on the next cull
  (no restart) as long as the AI runtime is installed; without the runtime face checks stay off.
- Renumber if needed: main has since added ADR 0005 (XMP sidecars), so this is ADR 0006; rebase onto main before merging.
