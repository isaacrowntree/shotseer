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
`SHOTSEER_FACES=vision|onnx|off` forces a step (tested in `faces::tests::engine_chain_can_be_forced`).
A failed Vision request (the Neural Engine can refuse work while other apps use it: "no ANE resources
(transient; retry)", seen during these measurements) is retried twice after 50 and 200 ms, then run on
the CPU only (`usesCPUOnly`; tested to find faces); if that fails too the photo's faces and scene scores
are left unmeasured with a log line, and measured again on the next cull, never stored as "no faces"
(`vision::tests::failed_requests_are_retried_then_tried_on_the_cpu`).

### Datasets used here (downloaded to a scratch folder only, never committed)

- **Closed Eyes in the Wild** (CEW; Song, Tan, Liu, Chen, *Pattern Recognition* 2014;
  [page](https://parnec.nuaa.edu.cn/_upload/tpl/02/db/731/template731/pages/xtan/ClosedEyeDatabases.html)):
  1,192 faces with both eyes closed (from the internet) and 1,231 open (from LFW), the "warped
  100×100" set. No licence is stated; the page asks for a citation, so it's used for measurement only.
  Faces are upscaled 3× onto a grey canvas (eyes ~60 px apart, the size culling judges).
- **Princeton Photo Triage** (Chang et al., SIGGRAPH 2016: human best-of-series choices on 5,953
  series), the intended burst benchmark, is **not available**: `phototriage.cs.princeton.edu` no
  longer resolves (NXDOMAIN, 2026-11-27), the Wayback Machine timed out from here, and its known
  GitHub mirror (zhijian-liu/auto-triage) is gone. So burst agreement is still only measurable on a
  real library (`faceeval bursts` below); per-photo human scores (BID, LIVE Challenge, AADB, KonIQ-10k,
  GFIQA-20k) are the stand-in, under "Human quality scores".

### Vision vs ONNX on CEW (2026-11-27, M3 Pro)

`cargo run --release --example faceeval -- eyes <CEW>/dataset_B_FacialImages --engine vision|onnx`
(ONNX on the Mac: `SHOTSEER_MODELS=<dir with libonnxruntime.dylib from PyPI's onnxruntime 1.32 macOS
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

- Vision's columns here are at the old shared confidence cutoff 0.7; at Vision's own 0.6 it finds
  1,183 / 1,231 CEW faces with the same false-reject rate ("Detector confidence" below).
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
3. Vision calls are capped at the performance cores (`SHOTSEER_VISION_THREADS` overrides): measured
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
scratch folder only, never committed; each dataset's own terms apply, all used here for local
measurement only: BID and LIVE Challenge are research databases with citation requests, LIVE's notice
permits use with acknowledgement; AADB scores from the authors' `AADBinfo.mat`, its 1,000-image test
set; KonIQ-10k (Hosu, Lin, Sziranyi, Saupe, *IEEE TIP* 2020: 10,073 in-the-wild YFCC100M photos,
1024×768, crowd MOS from `koniq10k_scores_and_distributions.csv`) is CC BY 4.0; GFIQA-20k (Su et al.,
*IEEE TMM* 2023: 19,998 YFCC100M face photos aligned to 512×512, face-quality MOS 0..1 from
`mos_val_rating.csv`) is "freely available to the research community" with a citation request,
[page](http://database.mmsp-kn.de/gfiqa-20k-database.html)):

```sh
uv run --no-project --with scipy --with xlrd python -I docs/research/taste/iqa.py list koniq <extracted koniq10k.tgz> koniq.tsv
cargo run --release --example faceeval -- signals koniq.tsv koniq_vision.tsv --engine vision
uv run --no-project python -I docs/research/taste/iqa.py stats koniq.tsv koniq_vision.tsv
# likewise bid | livec | aadb | gfiqa; GFIQA with ONNX too (models in a scratch folder, not the
# user's components): SHOTSEER_COMPONENTS=<empty dir> SHOTSEER_MODELS=<runtime + face models> … --engine onnx
```

Spearman correlation with the human score (pairwise: share of image pairs differing by more than
one standard deviation of the scores that the signal orders like people did). The *burst score* is
the burst rule's own ranking (`cull::analyse`, without the later-frame term): quality relative to the
best frame (here the dataset's 99th percentile, capped at 1) + `w_aesthetic` × aesthetics
+ `w_face_quality` × the main face's capture quality.

| Signal (Vision engine, M3 Pro) | BID (586, real blur) | LIVE Challenge (1,162) | AADB test (1,000, aesthetics) | KonIQ-10k (10,073) | GFIQA-20k (19,998 faces) |
|---|---|---|---|---|---|
| log sharpness | 0.50 (pairs 0.76) | 0.49 (0.77) | 0.14 (0.57) | 0.62 (0.85) | 0.62 (0.84) |
| quality (classical score) | 0.54 (0.78) | 0.51 (0.79) | 0.16 (0.58) | 0.63 (0.85) | 0.63 (0.84) |
| **Vision aesthetics** | **0.67 (0.87)** | **0.69 (0.88)** | **0.62 (0.85)** | 0.60 (0.85) | **0.79 (0.93)** |
| burst score, no extra terms | 0.54 (0.78) | 0.51 (0.79) | 0.16 (0.58) | 0.63 (0.85) | 0.63 (0.84) |
| **burst score, `w_aesthetic` 0.15 (shipped)** | **0.67 (0.86)** | **0.62 (0.86)** | **0.24 (0.62)** | **0.71 (0.91)** | **0.73 (0.90)** |
| burst score, `w_aesthetic` 0.3 | 0.71 (0.89) | 0.66 (0.88) | 0.30 (0.66) | 0.73 (0.92) | 0.77 (0.92) |
| burst score, `w_aesthetic` 0.5 | 0.73 (0.90) | 0.69 (0.89) | 0.38 (0.70) | 0.74 (0.92) | 0.79 (0.93) |
| burst score, aesthetics 0.15 + face quality 0.15 | 0.67 (0.86) | 0.62 (0.85) | 0.24 (0.62) | 0.71 (0.91) | 0.74 (0.90) |
| face capture quality (photos with a face) | −0.50 (35 photos) | 0.42 (98) | 0.22 (374) | 0.36 (1,619) | 0.41 (19,587) |
| face sharpness, log (faces measured) | | 0.53 (22) | 0.18 (69) | 0.63 (452) | 0.56 (18,325) |
| sharpness finds the worst-rated third (AUC) | 0.76 | 0.78 | 0.59 | 0.85 | 0.79 |
| Pearson: aesthetics / quality | 0.70 / 0.47 | 0.75 / 0.48 | 0.57 / 0.16 | 0.73 / 0.47 | 0.77 / 0.52 |

The GFIQA face rows are at Vision's own confidence cutoff, 0.6 (below); the other columns' face rows
were measured at the old shared 0.7, which only drops faces, mostly close-ups.

GFIQA-20k by face engine (`faceeval signals … --engine vision|onnx`):

| | Vision, cutoff 0.7 (old) | Vision, 0.6 (shipped) | ONNX (YuNet + mesh) |
|---|---|---|---|
| faces found | 14,214 (71%) | 19,587 (98%) | 19,396 (97%) |
| face sharpness measured | 13,829 | 18,325 | 14,578 |
| face sharpness vs MOS, Spearman / Pearson | 0.57 / 0.59 | 0.56 / 0.58 | 0.56 / 0.59 |
| same, on the 12,030 photos both engines measured at 0.7 | 0.571 / 0.595 | | 0.570 / 0.596 |
| face capture quality vs MOS | 0.39 / 0.42 | 0.41 / 0.43 | none |

The engines' face sharpness agrees almost exactly (Spearman 0.985 between them on the same faces).
At 0.6, on the 18,325 GFIQA photos with Vision face quality and face sharpness, adding face quality to
the shipped burst score moves Spearman 0.729 → 0.740 (0.15) → 0.743 (0.3), pairs 0.898 → 0.905 →
0.907; over all 19,998 photos 0.731 → 0.742 → 0.744 (pairs 0.897 → 0.903 → 0.904). In a rank
regression of MOS on quality + aesthetics + face quality its coefficient is 0.05 against aesthetics'
0.61 (R 0.813 → 0.814). (At the old 0.7 cutoff: 0.727 → 0.738 on photos with a face, and nothing over
the whole set, 0.731 → 0.729, as missed faces lost the term.)

- **`w_aesthetic` stays 0.15.** KonIQ-10k confirms the term: there sharpness and aesthetics rank
  photos about equally well alone (0.62 vs 0.60, the first set where sharpness keeps up), and the
  shipped 0.15 lifts the burst score from 0.63 to 0.71 (pairs 0.85 → 0.91); GFIQA-20k likewise
  (0.63 → 0.73). Heavier weights do better again on every set, but these are rankings across
  different photos, where an aesthetic gap is large and the quality spread is the whole dataset's;
  inside a burst the frames are near copies, the aesthetic differences small and noisy, and the
  quality term is what keeps a soft frame from being picked. So the sets show the term helps and
  its sign, not how far it may override sharpness within a burst; a heavier weight waits for
  burst agreement on real exports (`faceeval bursts`, which prints 0.15 and 0.3).
- **`w_face_quality` stays 0.** On a dataset built for face quality, Vision's capture quality is the
  weakest face signal (Spearman 0.41, vs 0.56 for shotseer's face sharpness and 0.79 for whole-picture
  aesthetics); added to the shipped score it gains about one point (0.731 → 0.742 over the set,
  pairs +0.6), under the ≥ 2-point bar, with a regression weight a twelfth of aesthetics'. A photo
  whose face isn't found also loses the term, which inside a burst costs that frame as much as the
  later-frame preference.
- KonIQ ships the same photos at 512×384 too; the list uses the 1024×768 originals the MOS was given
  on. Time: Vision signals 33 ms per KonIQ photo and 8 ms per GFIQA face (all cores); ONNX 10 ms
  per GFIQA face.

### Detector confidence: a cutoff per engine (Nov 2026)

Detections below a confidence cutoff are dropped before anything else. It was one shared 0.7, set for
YuNet, which scores a clear face 0.9+. Vision's face rectangles are on another scale: clear faces
0.6–0.8, and the more a face fills the frame the lower (the fixture portrait cropped ever tighter:
0.87 with the face at 24% of the height, 0.80 at 58%, 0.65 at 94%); Vision reports nothing under
~0.58. At 0.7 it dropped 29% of GFIQA-20k's photos, all clear frontal faces (confidence p10–p90
0.62–0.69 on 300 sampled, against 0.71–0.78 on faces it kept). Now each engine has its own:
`onnx::MIN_SCORE` 0.7 (unchanged), `vision::MIN_SCORE` **0.6** (in Vision's engine id, so cached
faces are measured again).

Sweep: `faceeval scores <list> <out.tsv> --engine vision` writes every detection at any confidence;
GFIQA-20k (every photo one face) gives recall, KonIQ-10k (in-the-wild, most photos without faces)
false detections.

| Vision cutoff | GFIQA photos with a face | KonIQ detections | KonIQ photos with a face | KonIQ faces with eyes judged | KonIQ "eyes closed" (closure ≥ 0.5) |
|---|---|---|---|---|---|
| 0.70 (old) | 14,234 (71.2%) | 3,654 | 1,619 | 1,210 | 55 |
| 0.65 | 18,343 (91.7%) | 4,280 | 1,789 | 1,297 | 58 |
| 0.62 | 19,275 (96.4%) | 4,621 | 1,867 | 1,329 | 59 |
| **0.60** | **19,587 (97.9%)** | 4,864 | 1,930 | 1,354 | 60 |
| 0.58 | 19,766 (98.8%) | 5,094 | 1,981 | 1,369 | 62 |

By eye (contact sheets of random detections per band, 128 px crops with confidence and closure):
- GFIQA, 60 detections under 0.62: all real faces, many looking down or turned; their "eyes closed"
  rate is no higher than confident faces' (3.4% at 0.58–0.62, 2.7% at 0.62–0.64, 2.8% at ≥ 0.70).
- KonIQ, 0.65–0.70: 1–2 of 40 aren't faces (a watch face, a dark patch); 0.60–0.65: 8–11 of 60
  (an arm tattoo, a ball, candles, instruments, dark textures); under 0.60: 6–9 of 60. Most of those
  are small, beside a real face, and get no eye or face-sharpness verdict (eyes are judged only on
  faces facing the camera with landmarks).
- The 7 KonIQ detections under 0.70 judged "eyes closed": at 0.60–0.70, 3 real (a trumpeter with eyes
  shut, a face behind a visor, eyes lowered), 1 looking down, 1 blurred face, 2 false (a smudge,
  hands over a face); 2 more under 0.60. So 0.60 adds at most ~2 false "eyes closed" in 10,073
  photos (0.02%), and finds 27% more of GFIQA's faces.

Re-checked at 0.6 (`faceeval eyes <CEW> --engine vision --min-score 0.7|0.6`, `faceeval sizes
<CEW>/OpenFace 60 --min-score …`):

| | cutoff 0.7 (old) | **0.6** |
|---|---|---|
| CEW faces found, closed / open | 1,097 / 1,217 (92% / 99%) | 1,183 / 1,231 (99% / 100%) |
| CEW eyes judged, closed / open | 1,076 / 1,209 | 1,155 / 1,223 |
| "Eyes closed" at 0.5: precision / recall | 98.4% / 69.7% | 98.5% / 68.1% |
| Open eyes flagged closed (false rejects) | 1.0% | 1.0% |
| Closure ROC AUC | 0.984 | 0.980 |
| Small faces found at 3 / 4 / 5 / 7% of the short side | 0 / 42 / 87 / 100% | 2 / 63 / 98 / 100% |

The extra CEW faces are the harder ones (recall dips 1.6 points as 79 more closed-eye faces are
judged), with no rise in false rejects. Noise and gradients still give no faces (unit test). Pinned
in `faces::tests::each_engine_has_its_own_confidence_cutoff`; `vision_keeps_a_close_up_it_scores_in_the_sixties`
crops the fixture portrait to the face (Vision: 0.642) and fails at the old cutoff.

## Culling: gaps and plan (Nov 2026)

What photographers get from automatic culling elsewhere, checked against shotseer. Sources: Lightroom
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
shots, reasons for every verdict, and AI that suggests rather than writes ratings. shotseer's rule that
automatic verdicts never act as marks (ui-decisions D3) matches Lightroom and Narrative; Aftershoot,
FilterPixel and Imagen write stars/labels themselves.

| Need | Others | shotseer now | Gap → plan | Done when |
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
| Learns your style | Aftershoot, FilterPixel | taste model; **retrains itself when picks/flags/embeddings change (new)** | | held-out top-k precision reported by `shotseer index` |
| Target count | Aftershoot, Imagen "cull to target" | **learned share of a day you keep (new)** instead of 15% | a user-set target in the UI (Stream E) | |
| Speed at 3,000+ shots | Aftershoot "minutes", Narrative ~11k in 35 min | measured below (Mac) / ADR 0006 (Windows CPU) | faces on the GPU on Windows (DirectML/CUDA via the same runtime) | 1,000 shots < 30 s cold, both OSes |

UI-dependent items for Stream E/A1 (not in this stream's files): a face close-up panel (per-face box,
eye closure, pitch, sharpness, capture quality are in `Face`, cached per photo), a "Looking down" chip
if wanted (pitch ≥ 20° on a main face), a target-count control, and a scene (near-duplicate) view.

## Eye focus and sunglasses (2026-12-06, a day at the beach)

The owner's report: "Focus missed the eyes" on many sharp photos, most of them behind sunglasses. On
that day (272 shots, Sony A7 V, sun, sunset and much against the light; Vision engine) the old rule
(`f4`: Laplacian energy of the eye boxes under 35% of the head's sharpest box) called 71 shots. Looked
at by eye: 32 had the main subject in sunglasses (a flat lens has no detail, so its energy is tiny), and
the other 39 were eyes in focus beside a backlit hairline against the sky or an earring's chain:
energy grows with contrast squared and favours thin lines, so those out-measured crisp eyelashes up to
a hundredfold (eyes at 0–5% of the head).

What changed (`f5`, cache `cull-v6.json`):
- **Sharpness by re-blurring** (`faces::Blurred::reblur`, Crété-Roffet et al. 2007): the share of a
  box's neighbour-to-neighbour steps that a 5-tap blur takes away. Contrast-free, and an edge and a thin
  line both lose about as much when sharp. Boxes count only with detail above 3× the face's own noise
  (its flattest box) and 2 grey levels per step; eyes below that aren't judged. Its range is narrower,
  so `eyes_vs_head` is 0.45: of 129 faces judged that day no open eye in focus measured under 0.56; the
  two under 0.45 are eyes shut and looking down into the flare (soft lashes), one of them already
  "eyes closed".
- **Sunglasses** (`faces::eyewear`, `Face::eyewear`): both eye boxes dark (≤ 0.5 of the skin's luma),
  flat (spread ≤ 0.12 of it) and colourless (≤ 0.7 of the skin's chroma) against the brightest of nose
  and cheeks; or, against the light, flatter than any eye (≤ 0.9 luma, ≤ 0.04 spread, ≤ 0.6 chroma, eyes
  ≥ 30 px apart). 237 faces labelled by eye from eye-band crops: 53 of 84 sunglasses found, none of the
  153 eyes taken for sunglasses. Missed: lenses glazed white by flare, and close-ups where Vision put
  the eye points on the nose. Behind sunglasses neither "eyes closed" nor the eyes' focus is judged; the
  face's own sharpness still is.

After: 2 shots called for the eyes' focus (the soft-lashed shut eyes above, and DSC01923, a man under
a cap whose eyes really are soft), "eyes closed" 9 → 6 (the three dropped were blinks read off
sunglasses; the six left are shut eyes). `cargo run --release --example eyefocus -- <day> <copy of the
old cull-vN.json> [crops dir]` lists the eye verdicts before and after, `SHOTSEER_LOG=debug` adds each
face's sunglasses and eye-focus numbers.

## Next

- **Burst evaluation not rerun.** Reuse `taste/evaluate.py`'s protocol on the current `exports.tsv`
  (paths have moved since `picks.json`): run `shotseer cull --json` per day with and without face
  models (`--no-faces`) and compare agreement with exported frames on mixed bursts (baseline 45.5%).
  Also measure how often *exported* frames get "eyes closed" / "soft face" (a false-reject rate, as the
  blur rule was tuned: 9.8% → 0.5%). Tune `eyes_closed`, `face_vs_stack`, `w_eyes`, `w_face` there.
- **Contact sheets for precision across many days** (scratch scripts used here: a per-section HTML sheet
  of face crops with the numbers, and a montage). Only one day was judged.
- **Commands for a real library** (read-only; caches in a scratch folder, never in the library):
  1. Export record: `shotseer picks <library> <exports dir>` (writes `<library>/.shotseer/exports.tsv`).
  2. Burst agreement + false rejects, Mac (Vision):
     `cargo run --release --example faceeval -- bursts <library> --cache ~/scratch/cull-eval.json`
     prints, per rule (shipped without faces, with faces, + aesthetics 0.15/0.3, + face quality, both,
     heavier face weights): mixed bursts, agreement with the exported frame, and the share of exported
     frames flagged blurry / eyes closed / soft face, plus the share of a day you keep. Add
     `--engine onnx` (with `SHOTSEER_MODELS`) for the ONNX engine on the same Mac, or run the same
     example on Windows. Turn on `w_aesthetic` / `w_face_quality` only for a gain of ≥ 2 points with
     no rise in false rejects.
  3. Engine agreement on real faces: `SHOTSEER_MODELS=<dir> cargo run --release --example faceeval -- agree <day folder> 300`.
  4. Speed idle: `faceeval speed` (synthetic) and `cargo run --release --example faces -- <day folder> 60`.
- Speed on Windows natively (the timings above are WSL/Linux, same CPU); faces on the GPU there
  (DirectML/CUDA through the same runtime) to reach < 15 ms per shot.
- A "soft face" rule for single shots (face vs the frame's own sharpness needs calibrating:
  `face_vs_frame`, off by default).
- Looking down: done (pitch from both engines, ≥ 20° down not judged); calibrate the threshold on
  real frames.
- Settings → components: after installing the face models, the app picks them up on the next cull
  (no restart) as long as the AI runtime is installed; without the runtime face checks stay off.
