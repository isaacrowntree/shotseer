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

## Apple Vision engine (macOS, Nov 2026)

`src/faces/vision.rs`. Per photo, on the same 1/4-scale decode as the ONNX engine:
`VNDetectFaceRectanglesRequest` (box, roll/yaw/pitch) on the whole picture and, when small faces
could be main subjects, on a 3×3 grid of overlapping tiles at 40% of each side; then on all those faces
at once `VNDetectFaceLandmarksRequest` (76 points: eye contours, nose) and
`VNDetectFaceCaptureQualityRequest`. Eye closure is the contour's aspect ratio mapped onto the
blendshape scale; face sharpness is the shared eye + nose region; small main faces get the same
1/2-scale second look. Per photo it also runs `VNCalculateImageAestheticsScoresRequest` (macOS 15+:
`overallScore`, `isUtility`) and `VNGenerateImageFeaturePrintRequest` (stored as 768 signed bytes),
both stored in the cull cache as `Signals::scene`. The chain everywhere is Vision → ONNX models → off;
`SIFTSHOT_FACES=vision|onnx|off` forces a step (tested in `faces::tests::engine_chain_can_be_forced`).

### Datasets used here (downloaded to a scratch folder only, never committed)

- **Closed Eyes in the Wild** (CEW; Song, Tan, Liu, Chen, *Pattern Recognition* 2014;
  [page](https://parnec.nuaa.edu.cn/_upload/tpl/02/db/731/template731/pages/xtan/ClosedEyeDatabases.html)):
  1,192 faces with both eyes closed (from the internet) and 1,231 open (from LFW), the "warped
  100×100" set. No licence is stated; the page asks for a citation, so it's used for measurement only.
  Faces are upscaled 3× onto a grey canvas (eyes ~60 px apart, the size culling judges).
- **Princeton Photo Triage** (Chang et al., SIGGRAPH 2016: human best-of-series choices on 5,953
  series), the intended burst benchmark, is **not available**: `phototriage.cs.princeton.edu` no
  longer resolves (NXDOMAIN, 2026-11-27), the Wayback Machine timed out from here, and its known
  GitHub mirror (zhijian-liu/auto-triage) is gone. KonIQ-10k (crowd quality scores, CC BY 4.0) was the
  fallback for "does aesthetics rank quality", but its host timed out too (the Hugging Face copy is a
  5.6 GB zip). So burst agreement is still only measurable on a real library: `faceeval bursts` below.

### Vision vs ONNX on CEW (2026-11-27, M3 Pro)

`cargo run --release --example faceeval -- eyes <CEW>/dataset_B_FacialImages --engine vision|onnx`
(ONNX on the Mac: `SIFTSHOT_MODELS=<dir with libonnxruntime.dylib from PyPI's onnxruntime 1.32 macOS
arm64 wheel + the three .onnx files>`).

| | Vision | ONNX (YuNet + mesh + blendshapes) |
|---|---|---|
| Faces found, closed / open | 1,097 / 1,217 (92% / 99%) | 1,174 / 1,228 (98% / 100%) |
| Eyes judged (facing, not looking down), closed / open | 1,076 / 1,209 | 1,048 / 1,115 |
| "Eyes closed" at the shipped 0.5: precision / recall | **98.4% / 69.7%** | **99.1% / 74.1%** |
| Open eyes flagged closed (false rejects) | **1.0%** | **0.6%** |
| Closure score ROC AUC | 0.984 | 0.990 |
| Best F1 (threshold) | 0.943 (0.28) | 0.952 (0.31) |
| Eye aspect ratio, closed / open median | 0.089 / 0.282 | 0.050 / 0.290 |

- Vision's eye aspect ratio is mapped to closure piecewise: 0 at 0.28 (open median), 0.5 at 0.12,
  1 at 0.05. 0.12 puts Vision at ONNX's operating point (false rejects ~1%); a 0.17 split gives the
  best F1 (94.7%, recall 94%) but flags 5.3% of open eyes, and false rejects of keepers are what
  the blur rule was tuned against (9.8% → 0.5%). Both engines keep 0.5 as the shipped threshold.
- Both engines leave ~25–30% of closed-eye CEW faces unflagged at 0.5: half-closed lids and squints
  sit between. Lower thresholds trade that for false rejects; tune on real exports (`faceeval bursts`).
- Engines agree on 85.9% of eyes-closed verdicts over 2,081 faces judged by both (closure r = 0.91).
- **Head pitch**: Vision's pitch and the mesh's forehead–chin depth agree (r = 0.85 on 2,307 faces;
  slope 0.91) once the mesh's zero is moved by its median offset, 7.5°. Sign: positive is looking
  down for both (the mesh's depth leaves no doubt about its sign; Vision's raw value correlates
  positively with it). With "≥ 20° down isn't judged", 12 of 1,097 closed and 4 of 1,217 open CEW faces
  are skipped by Vision. CEW has few looking-down faces, so the 20° threshold still needs real frames
  (`faceeval agree` on a shoot with people reading or looking at a baby, and contact sheets).
- **Small faces**: Vision alone misses faces under ~10% of the picture's short side
  (`faceeval sizes`: tight CEW crops pasted into a 1752×1168 picture; found at 4/5/7/10% of the short
  side: Vision whole picture 0/0/0/38%; Vision with tiles 45/88/100/100%; ONNX 35/73/100/100%). Hence
  the tiles; they run only when the largest face found leaves room for smaller main subjects.
- On synthetic 7008×4672 frames with 1–3 pasted closed-eye faces each (`faceeval agree <speed dir>`),
  Vision and ONNX found 70 and 65 main faces, 63 the same; pitch r = 0.68; closure agreement there is
  poor (37 of 58 verdicts, r = 0.23): upscaled internet crops pasted onto landscapes are a hard,
  unnatural case.
  Real photos decide (`faceeval agree <shoot>`, command below).

### Speed on the M3 Pro (12 cores, 36 GB)

The whole cull as the app runs it, fresh cache, all cores:
`cargo run --release --example faceeval -- cull <dir> --engine vision|none`, on 1,000 synthetic
7008×4672 JPEGs (100 written by `faceeval speed <dir> 100 <CEW high-res faces>`, each hard-linked 10×),
every frame with 1–3 faces of 6–15% of the short side: the worst case, since every frame needs the
small-face tiles. Before/after run back to back; other streams were building, so load is given.

| 1,000 shots | before | after |
|---|---|---|
| with Vision faces + scene scores, load ~11–13 | 43.5 s | **33.2 s** |
| same, load 40–58 | 59.0 s | 41.2 s |
| same, load 100–120 | 76.7 s | 38–46 s |
| without faces (decode + classical measures), load ~57 | | 22.4 s |

What changed (profiled by summing each Vision stage's time over threads):
1. No full-size second decode for Vision: it finds and places small faces from the analysis
   decode already (tiles), and the 7008 px decode cost more than all of Vision's own work.
   (ONNX keeps its second look: its mesh needs the pixels.) Trade-off: on the Mac, faces under ~40 px
   between the eyes in the 1/4-scale decode (about 160 px at full size) get no face sharpness, so no
   "soft face" verdict; eyes are still judged.
2. One CGImage and one request handler per photo for every request; tiles are Vision
   regions of interest (no pixel copies) and all nine run in one `performRequests`.
3. Vision calls are capped at the performance cores (`SIFTSHOT_VISION_THREADS` overrides): measured
   no faster or slower than uncapped (Vision queues on the Neural Engine either way), kept to leave
   CPU cores for decoding.
After this, the nine tile passes are ~75% of Vision's time and the scene scores ~0 of the wall time
(13 ms per photo, overlapped). Small-face recall and CEW are unchanged within a face or two
(`faceeval sizes`: 4/5/7/10% → 42/87/100/100%, was 45/88/100/100%; CEW identical).

Still short of the 30 s target in this worst case by ~3 s at low load; on frames where the whole
picture already has a big face, tiles are skipped. Next: run tiles only around people
(`VNDetectHumanRectanglesRequest` finds bodies at sizes where faces are too small) once real frames
can check it doesn't lose faces; re-measure on real ARWs (their embedded previews decode differently).

| Older per-photo timings (faceeval speed, heavy load) | one thread | all cores |
|---|---|---|
| Vision scene scores (aesthetics + feature print) | 13 ms | |
| + faces, ONNX (CPU) on the Mac | 495–1,090 ms | 830–1,800 ms (one session set per worker contends) |
| dust (`dust::day`, half-size decode) | | 600–630 ms |

### Human quality scores (IQA datasets, Nov 2026)

No public best-of-burst set with human choices is reachable (Photo Triage's domain is gone; others
were never released), so the scoring terms were checked against datasets where people rated each
photo, from the pyiqa authors' mirror (`huggingface.co/datasets/chaofengc/IQA-PyTorch-Datasets`;
scratch folder only, never committed; each dataset's own terms apply: BID and LIVE Challenge are
research databases with citation requests, LIVE's notice permits use with acknowledgement; AADB
scores from the authors' `AADBinfo.mat`, its 1,000-image test set):

```sh
uv run --no-project --with scipy --with xlrd python -I docs/research/taste/iqa.py list bid <extracted BID> bid.tsv
cargo run --release --example faceeval -- signals bid.tsv bid_signals.tsv --engine vision
uv run --no-project python -I docs/research/taste/iqa.py stats bid.tsv bid_signals.tsv
```

Spearman correlation with the human score (pairwise: share of image pairs differing by more than
one standard deviation of the scores that the signal orders like people did):

| Signal | BID (586, real blur) | LIVE Challenge (1,162) | AADB test (1,000, aesthetics) |
|---|---|---|---|
| log sharpness | 0.50 (pairs 0.76) | 0.49 (0.77) | 0.14 (0.57) |
| burst rule's quality score | 0.54 (0.78) | 0.51 (0.79) | 0.16 (0.58) |
| **Vision aesthetics** | **0.67 (0.87)** | **0.69 (0.88)** | **0.62 (0.85)** |
| quality + 0.5 × aesthetics (ranks) | 0.72 (0.89) | 0.72 (0.90) | 0.51 (0.78) |
| face capture quality (photos with a face) | −0.50 (35 photos) | 0.42 (98) | 0.22 (374) |
| sharpness finds the worst-rated third (AUC) | 0.76 | 0.78 | 0.59 |

- Vision's aesthetics score is the best single predictor of how people rate a photo on all three,
  including BID, which is about blur: it sees motion and focus blur as well as sharpness does, plus
  more. Combined with the classical quality it beats either on BID and LIVE. So `w_aesthetic` is now
  **0.15** (as much as the later-frame preference: only a clear aesthetic gap changes a burst's
  pick); absent on Windows, where the term is off. Within-burst confirmation still needs real
  exports (`faceeval bursts`, which prints the rule with and without it).
- Face capture quality: too few faces in these sets and no consistent sign; `w_face_quality` stays
  0. GFIQA-20k (face-quality scores) and KonIQ-10k were still downloading in the mirror when this was
  written; run them with the same three commands (`iqa.py list gfiqa|koniq …`, both engines for
  GFIQA: `--engine onnx` with `SIFTSHOT_MODELS`).

## Culling: gaps and plan (Nov 2026)

What photographers get from automatic culling elsewhere, checked against siftshot. Sources: Lightroom
Classic Assisted Culling ([help](https://helpx.adobe.com/lightroom-classic/help/assisted-culling.html),
[feedback thread with Adobe's changelog](https://community.adobe.com/questions-675/p-assisted-culling-feedback-thread-lrc-1627467)),
Aftershoot ([culling](https://aftershoot.com/culling/), [preferences](https://support.aftershoot.com/en/articles/6508163-setting-your-culling-preferences-in-aftershoot),
[genres](https://support.aftershoot.com/en/articles/10570203-aftershoot-culling-genres)), Narrative Select
([face assessments](https://narrative.so/select/face-assessments), [scenes and ranking](https://help.narrative.so/en/articles/8119179-use-scenes-and-rank-ordering-in-narrative)),
[FilterPixel](https://filterpixel.com/), Excire Foto ([PetaPixel](https://petapixel.com/2024/12/06/excire-foto-2025-promises-to-dramatically-speed-up-photo-culling-and-organization),
[DCW review](https://www.digitalcameraworld.com/tech/software/excire-foto-2025-review)), Imagen Culling
([help](https://support.imagen-ai.com/hc/en-us/articles/29925174097821)), [Photo Mechanic](https://home.camerabits.com/whats-new-in-photo-mechanic/)
(no AI culling found), Apple Photos ([duplicates](https://support.apple.com/102260)) and Apple's public API
([aesthetics](https://developer.apple.com/documentation/vision/vncalculateimageaestheticsscoresrequest),
[face capture quality](https://developer.apple.com/documentation/vision/vndetectfacecapturequalityrequest)).
Vendor speed and accuracy claims are theirs, not measured here.

What users ask for most, from those threads and reviews: eye checks they can trust (soft eyes passing
and sharp ones rejected is the top Lightroom complaint), no false "eyes closed" on kisses, laughs and
looking down, a target number of keepers, duplicates across the whole shoot, per-face detail in group
shots, reasons for every verdict, and AI that suggests rather than writes ratings. siftshot's rule that
automatic verdicts never act as marks (ui-decisions D3) matches Lightroom and Narrative; Aftershoot,
FilterPixel and Imagen write stars/labels themselves.

| Need | Others | siftshot now | Gap → plan | Done when |
|---|---|---|---|---|
| Eyes closed | all of them; Imagen/FilterPixel claim to spare kisses | blendshapes (Win/Linux), **Vision eye contours (Mac, new)**; more-open eye decides; profiles not judged | looking down read as a blink → **head pitch, both engines (new)**; laughing squint / kiss still flagged | CEW precision/recall per engine (below); false-reject rate of exported frames on real shoots (`faceeval bursts`) |
| Focus on the eyes | Lightroom eye-sharpness score; Narrative per-face focus | face sharpness (brows to lip, same region on both engines) vs the same subject in the burst; single shots not judged (`face_vs_frame` off) | single-shot "soft face" needs calibration on real data; a per-face sharpness number for the UI | soft-face false rejects ≤ 1% of exports on 10+ real days |
| Motion vs intentional blur | nobody documents it | frame sharpness vs burst (40% rule), sharpest region decides | panning / slow shutter: subject sharp + background streaked should not be "soft" → needs real examples | contact sheet of flagged slow-shutter frames on real shoots |
| Exposure / clipping | Lightroom "Exposure issues", Excire, Aftershoot | misfires (black/white/blank); clipping costs rank | a moderate under/over "exposure" reason; keep stage/low light apart (concert users) | false rejects on exported low-light frames ≤ 1% |
| Duplicates across the shoot | Lightroom 15.5, Excire, Apple Photos; Narrative "scenes" | stacks of consecutive frames only (≤ 2.5 s, dHash) | group similar shots across the day: **Vision feature print stored per photo (new, Mac)**; SigLIP embeddings on both OSes for parity; threshold from real days | same-scene pairs vs different-scene pairs separated (AUC) on labelled days |
| Every person covered | partial: Narrative key people, Aftershoot key faces | none | face identity needs a face embedding (Vision has no public one; SigLIP on face crops or an ArcFace-class model with a usable licence) | each named guest has ≥ 1 suggested pick on a test wedding |
| Expressions / smiles | Aftershoot, Narrative, Excire, FilterPixel | blendshapes include smiles (unused); Vision has none | expose smile from blendshapes; Mac: mouth-corner geometry or a small model; then a rank term | burst agreement with/without on real exports |
| Horizon | none in culling | Straighten tool (research: auto-level failed on people photos) | none (Vision's horizon request has the same weakness; revisit for landscapes) | |
| Composition / crop | Imagen, Aftershoot edits | none | Vision saliency for a crop suggestion; low priority | |
| Quality sort | all | verdict score, taste model; **Vision aesthetics stored (new, Mac)**, off in ranking until measured | turn on per evidence (`faceeval bursts` variants) | ≥ +2 points burst agreement on real exports |
| Reasons | Lightroom, Narrative | reasons on every verdict | per-face reasons for the close-up panel (Stream E) | |
| Learns your style | Aftershoot, FilterPixel | taste model; **retrains itself when picks/flags/embeddings change (new)** | | held-out top-k precision reported by `siftshot index` |
| Target count | Aftershoot, Imagen "cull to target" | **learned share of a day you keep (new)** instead of 15% | a user-set target in the UI (Stream E) | |
| Speed at 3,000+ shots | Aftershoot "minutes", Narrative ~11k in 35 min | measured below (Mac) / ADR 0006 (Windows CPU) | faces on the GPU on Windows (DirectML/CUDA via the same runtime) | 1,000 shots < 30 s cold, both OSes |

UI-dependent items for Stream E/A1 (not in this stream's files): a face close-up panel (per-face box,
eye closure, pitch, sharpness, capture quality are in `Face`, cached per photo), a "Looking down" chip
if wanted (pitch ≥ 20° on a main face), a target-count control, and a scene (near-duplicate) view.

## Next

- **Burst evaluation not rerun.** Reuse `taste/evaluate.py`'s protocol on the current `exports.tsv`
  (paths have moved since `picks.json`): run `siftshot cull --json` per day with and without face
  models (`--no-faces`) and compare agreement with exported frames on mixed bursts (baseline 45.5%).
  Also measure how often *exported* frames get "eyes closed" / "soft face" (a false-reject rate, as the
  blur rule was tuned: 9.8% → 0.5%). Tune `eyes_closed`, `face_vs_stack`, `w_eyes`, `w_face` there.
- **Contact sheets for precision across many days** (scratch scripts used here: a per-section HTML sheet
  of face crops with the numbers, and a montage). Only one day was judged.
- **Commands for a real library** (read-only; caches in a scratch folder, never in the library):
  1. Export record: `siftshot picks <library> <exports dir>` (writes `<library>/.siftshot/exports.tsv`).
  2. Burst agreement + false rejects, Mac (Vision):
     `cargo run --release --example faceeval -- bursts <library> --cache ~/scratch/cull-eval.json`
     prints, per rule (shipped without faces, with faces, + aesthetics 0.15/0.3, + face quality, both,
     heavier face weights): mixed bursts, agreement with the exported frame, and the share of exported
     frames flagged blurry / eyes closed / soft face, plus the share of a day you keep. Add
     `--engine onnx` (with `SIFTSHOT_MODELS`) for the ONNX engine on the same Mac, or run the same
     example on Windows. Turn on `w_aesthetic` / `w_face_quality` only for a gain of ≥ 2 points with
     no rise in false rejects.
  3. Engine agreement on real faces: `SIFTSHOT_MODELS=<dir> cargo run --release --example faceeval -- agree <day folder> 300`.
  4. Speed idle: `faceeval speed` (synthetic) and `cargo run --release --example faces -- <day folder> 60`.
- Speed on Windows natively (the timings above are WSL/Linux, same CPU); faces on the GPU there
  (DirectML/CUDA through the same runtime) to reach < 15 ms per shot.
- A "soft face" rule for single shots (face vs the frame's own sharpness needs calibrating:
  `face_vs_frame`, off by default).
- Looking down: done (pitch from both engines, ≥ 20° down not judged); calibrate the threshold on
  real frames.
- Settings → components: after installing the face models, the app picks them up on the next cull
  (no restart) as long as the AI runtime is installed; without the runtime face checks stay off.
