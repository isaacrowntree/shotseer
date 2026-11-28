# People: face recognition and grouping (2026-11-27)

What People ships (ADR 0018) and the measurements behind it. Everything here runs with
`cargo run --release --example peopleeval` (examples/peopleeval.rs) on images only; datasets are never committed.

## Data

- **LFW** (Labeled Faces in the Wild, 13,233 images of 5,749 people, `pairs.txt`: 10 folds × 600 pairs). Research
  use; downloaded for local evaluation only, from the scikit-learn mirror
  (`https://ndownloader.figshare.com/files/5976018` → `lfw.tgz`, `…/5976006` → `pairs.txt`), kept in the
  session's scratch `datasets/lfw/`, read as untrusted data (images decoded by our own pipeline; Python with `-I`).
- **Unsplash Lite** sample (323 photos, Unsplash licence): real-photo speed and memory, faces in context.

## Commands

```sh
export SIFTSHOT_MODELS=<dir with libonnxruntime.dylib (Mac ONNX route), face_detection_yunet.onnx,
       face_landmarks.onnx, face_blendshapes.onnx, w600k_r50.onnx, face_recognition_sface.onnx>
E="cargo run --release --example peopleeval --"
$E embed  lfw/ arcface_vision_mlx.json --model arcface          # Mac route: Vision + MLX
SIFTSHOT_FACES=onnx SIFTSHOT_EP=onnx \
$E embed  lfw/ arcface_yunet_ort.json  --model arcface          # Windows route: YuNet + ONNX Runtime (CPU)
$E verify arcface_vision_mlx.json lfw/pairs.txt                 # 10-fold verification accuracy
$E cluster arcface_vision_mlx.json --join 0.4,0.45,0.48,0.5     # pairwise precision / recall / F1
$E parity lfw/ 500 --model arcface                              # MLX vs ONNX Runtime: cosine, ms/face
$E landmarks lfw/ landmarks.tsv                                 # Vision's 76 landmarks beside YuNet's 5 points
python3 -I docs/research/people/fit5.py landmarks.tsv 1e-4 weights.rs   # → faces::VISION_FIVE
```

The whole pipeline on a throwaway library, with the CLI (scratch settings, components folder holding the models):

```sh
SIFTSHOT_CONFIG=<scratch>/config.json SIFTSHOT_COMPONENTS=<scratch>/components \
  siftshot people setup on --commercial no && siftshot people index && siftshot people list
```

## Vision's five points

Identity models are trained on crops aligned by five points as YuNet/RetinaFace place them (eye centres, nose
tip, mouth corners). Vision has no such points; hand-picked ones (pupils, the nose crest's lowest point, the outer
lip's corners) put the nose tip visibly off centre and cost ~4 points of verification accuracy. Instead,
`faces::VISION_FIVE` maps Vision's 76-point constellation to YuNet's five points linearly (each row sums to 1, so
it follows any move, turn or scale), fitted by ridge least squares with outlier rejection on 14,217 LFW faces both
engines found (identities A–K for fitting, L–Z held out). Held-out error: median 4.4–6.0% of the eye distance per
point (p90 9–13%).

While fitting, Vision's landmark results turned out **not to come back in the order the faces went in**: on
photos with several faces, landmarks (and capture quality) were attached to the wrong face. `faces::vision` now
matches each result to its face by box; this also fixes culling's eye and quality values on group photos.

| ArcFace, Mac route, LFW | faces found | verification (found pairs) |
|---|---|---|
| hand-picked Vision points, results zipped in order | 98.2% | 95.1% |
| fitted points, results zipped in order | 98.5% | 95.6% |
| fitted points, results matched by box (shipped) | 99.3% | **99.75%** |

## Results (Apple M-series Mac, 2026-11-27; the machine was shared with other builds)

### Verification (LFW 10-fold; a pair whose face isn't found counts as wrong)

| Route | Model | faces found | accuracy, all 6,000 pairs | accuracy, pairs with both faces found |
|---|---|---|---|---|
| Mac: Vision + MLX | ArcFace | 13,144 / 13,233 (99.3%) | 98.35% ± 0.46 | **99.75%** (5,916 pairs) |
| Mac: Vision + MLX | SFace | 13,144 | 98.08% ± 0.66 | 99.48% |
| Windows: YuNet + ONNX Runtime | ArcFace | 12,935 (97.7%) | 94.45% ± 1.45 | 99.02% (5,723 pairs) |
| Windows: YuNet + ONNX Runtime | SFace | 12,935 | 94.07% ± 1.65 | 98.62% |

YuNet misses more LFW faces (tight 250×250 crops, faces cut by the frame); the vectors themselves are as good.

### Clustering (every embedded LFW face, in a shuffled order as photos arrive; pairwise F1)

| Route | Model | threshold | precision | recall | F1 | persons |
|---|---|---|---|---|---|---|
| Mac | ArcFace | 0.40 | 99.1% | 99.5% | 99.3% | 1,693 |
| Mac | ArcFace | **0.48 (shipped)** | 99.5% | 99.5% | **99.5%** | 1,673 |
| Mac | ArcFace | 0.55 | 99.5% | 99.4% | 99.4% | 1,628 |
| Mac | SFace | 0.55 | 96.5% | 99.4% | 98.0% | 1,636 |
| Mac | SFace | **0.60 (shipped)** | 99.5% | 99.1% | **99.3%** | 1,560 |
| Mac | SFace | 0.65 | 99.5% | 98.1% | 98.8% | 1,444 |
| Windows | ArcFace | 0.48 | 97.8% | 96.4% | 97.1% | 1,648 |
| Windows | SFace | 0.60 | 98.2% | 96.0% | 97.1% | 1,512 |

Below ~0.45 (SFace) or ~0.25 (ArcFace) centroid clustering chains everyone together. LFW has 1,680 people with
two or more photos; ~4,000 faces stay unassigned (people seen once, as strangers in a library would be). Pairwise
F1 is dominated by the few people with hundreds of photos (George W. Bush: 530), so a merge error between two of
them would show; it didn't happen at the shipped thresholds. ArcFace vs SFace on LFW: +0.27 verification,
+0.2 F1 — LFW is saturated; the owner's choice of ArcFace as the default rests on harder conditions (profiles,
age gaps, low light), which the real-shoot evaluation below measures.

### Speed and memory

| | ArcFace | SFace |
|---|---|---|
| MLX (Apple GPU, fp32), batched 32 | 6.2 ms/face | 2.7 ms/face |
| MLX, one face at a time | 14.5 ms | 6.2 ms |
| ONNX Runtime CPU on the Mac, batched | 8.1 ms/face | 20.8 ms/face |
| ONNX Runtime CPU, one at a time | 3.0 ms | 20.0 ms |
| MLX ↔ ONNX Runtime cosine (497 crops) | min 0.99971, mean 0.99983 | min 0.99997, mean 1.00000 |
| Peak memory, model alone (parity run) | ~720 MB (MLX) / ~1.5 GB (ORT) | ~370 / ~490 MB |

Finding and aligning faces: 4–6 ms per LFW image (250 px) on all cores, either detector. Whole runs over 323
Unsplash photos (up to 4,000 px) through `siftshot people index`:

| Route | Model | wall time | per photo | max RSS |
|---|---|---|---|---|
| Mac: Vision + MLX | ArcFace | 10 s | 31 ms | 2.6 GB |
| Mac: Vision + MLX | SFace | 12 s | 37 ms | 2.4 GB |
| Mac, ONNX route: YuNet + ONNX Runtime CPU | ArcFace | 32 s | 99 ms | 1.25 GB |
| Mac, ONNX route | SFace | 27 s | 84 ms | 1.23 GB |
| Switching ArcFace → SFace (24 stored crops re-embedded, no photo read) | | 0.4 s | | 0.15 GB |

Decoding and detection dominate; recognition is a few percent of a run. Vision's own buffers account for the Mac
route's memory (the ONNX route on the same photos peaks at half). Clustering all 13,144 LFW faces from scratch:
16 s (ArcFace, 512-d) / 3 s (SFace, 128-d); later runs only place new faces.

Windows itself wasn't available here; the ONNX route's numbers on the Mac are its stand-in (same detector, same
model files, same ONNX Runtime on the CPU).

## On real shoots (to do when photos are at hand)

The owner's shoots are the real test: events, dance, stage light, motion, profiles. On a copy of a library (never
the original, CLAUDE.md):

1. `siftshot people setup on --commercial no && siftshot people index <copy>`; `siftshot people list`.
2. Label ground truth for two or three shoots: name the people you know (`siftshot people name`), merge what
   belongs together (`siftshot people merge`), split what doesn't (People view → Faces → Move to a new person).
   Every correction is a measured error: count merges (a person split in two: recall) and splits/"not this
   person" (two people in one: precision) per 1,000 faces.
3. Switch models (`siftshot people setup on --commercial yes`, then `index`: re-embeds the stored crops in seconds)
   and count again; the names carry over, so differences show as new corrections needed.
4. Note faces never found (small, profile, dark) against `MIN_EYE_PX` (16 px) and `MAX_TURN` (0.35) in
   `src/people/mod.rs`, and the threshold that needs fewest corrections per model.
