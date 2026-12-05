# 0018. People: ArcFace by default, SFace for commercial use and as the fallback; local, opt-in

- Status: accepted
- Date: 2026-11-27

## Context

The owner wants Google Photos' people filter: faces grouped by person, a People view, and "Picks with Maria" in
the day, month and search views. Faces are biometric data, so this has to be opt-in and local, and forgetting must
be one step. Shotseer is MIT OR Apache-2.0 (ADR 0017) and is used personally by its owner.

Identity models that align on five points and are small enough for a laptop:

- **ArcFace** (InsightFace `buffalo_l` → `w600k_r50.onnx`, IResNet-50 on WebFace600K, 174 MB). The best open
  weights, but InsightFace licenses its pretrained models for **non-commercial research use only**.
- **SFace** (OpenCV Zoo `face_recognition_sface_2021dec.onnx`, MobileFaceNet, 37 MB). **Apache-2.0**.

Measured with the shipped pipeline on LFW (docs/research/people.md): on the Mac route (Apple Vision faces, MLX)
ArcFace verifies 99.75% of pairs whose faces are found and SFace 99.48%; clustering pairwise F1 99.5% vs 99.3% at
each model's best threshold. LFW is easy and saturates (its pairwise F1 is dominated by a few people with
hundreds of photos); profiles, age gaps and low light separate the models more, which our real shoots will show
(docs/research/people.md, "On real shoots").

## Decision

1. **Opt-in**: People is off by default. Switching it on (Settings → People, `shotseer people setup on`) asks one
   question: *Do you use Shotseer for paid or commercial work?* (default No).
   - **No → ArcFace.** Settings shows InsightFace's licence in one line ("non-commercial research use only";
     personal photo organising is the user's call) and records the answer with the version of that summary and
     when (`PeopleSettings::arcface_terms`). The model is downloaded only then, from InsightFace's own GitHub
     release, checksum-verified (GitHub's digest, or the SHA-256 recorded in `components::INSIGHTFACE_KNOWN` for
     assets uploaded before GitHub kept digests; an unverifiable newer asset is refused). Shotseer never hosts,
     bundles or mirrors it; THIRD_PARTY_NOTICES lists it as a user-downloaded component with its terms.
     `components::install` refuses it without the recorded answer.
   - **Yes → SFace** (Apache-2.0), the same feature.
2. **Fallback chain** (`people::model::chain`): the model asked for → SFace with a sentence why (ArcFace missing or
   failing to load) → off with "Install components". `SHOTSEER_PEOPLE_MODEL=arcface|sface|off` forces a step (no
   fallback when forced). SFace is installed whenever People is on, so the fallback is there.
3. **Pipeline** (`src/people/`): the culling face engine finds faces (ADR 0006: Vision on macOS, YuNet elsewhere)
   with five points; Vision's 76 landmarks are mapped to YuNet's five points by fitted weights
   (`faces::calibrated_five`). A similarity transform puts them on the standard 112×112 template (`align`). The
   crop is stored (JPEG q95) and the vector is always made from the stored crop. Faces under 16 px between the eyes,
   or turned past |turn − 0.5| > 0.35, aren't recognised.
4. **Where it runs**: macOS runs both models on the GPU through MLX, from the downloaded ONNX file itself (a small
   protobuf reader, `onnxpb`, and an interpreter for the ops these networks use, `mlx_net`; BN folded into convs).
   MLX ↔ ONNX Runtime on the same 497 crops: cosine ≥ 0.9997 (ArcFace) and ≥ 0.99997 (SFace). ONNX Runtime CPU on
   the Mac was 3–8 ms/face for ArcFace and ~20 ms for SFace vs MLX 6.2 and 2.7 ms batched; detection and decoding
   cost 30–40 ms per real photo either way, so MLX wins by needing no ONNX Runtime download on a Mac (the AI runtime
   component doesn't exist there). Windows and Linux: ONNX Runtime (the AI runtime component), CPU.
5. **Clustering** (`cluster`): incremental centroid clustering per library: placed faces stay; new faces (best
   first) join the nearest person if cosine ≥ the model's threshold (ArcFace 0.48, SFace 0.60, tuned on LFW),
   never one they were taken out of; leftover groups merge closest-first when their means are close; groups of ≥ 2
   faces become persons. Merge, split, "not this person", rename, hide, cover and forget are stored corrections;
   naming or merging pins faces so re-grouping keeps them.
6. **Changing the answer** switches models: the stored crops are embedded again (no photo is decoded), unpinned
   faces are grouped afresh, and each new group takes over the person (name, cover, hidden) most of its faces
   were in before. The cache key is the model file, its installed version and the alignment rules (ADR 0001: no
   compatibility shims).
7. **Privacy**: everything is in `<library>/.shotseer/people.db`; sync sends a photo's faces and names only when
   both computers allow it (`PeopleSettings::sync_names`, default off; ADR 0019). Copying photos into another of
   the user's libraries brings them, as it brings every other per-photo store. Names reach
   Lightroom only with `xmp_names` (`People|Name`, through the byte-preserving merge, ADR 0005). "Forget all faces"
   deletes the database (and its journal) and switches People off.

## Consequences

- A licence question in the opt-in, and a 288 MB download (the `buffalo_l` pack; only `w600k_r50.onnx` is kept)
  for the default model. Commercial users get SFace with the same features.
- If InsightFace's release moves or changes without a digest, ArcFace stops installing (SFace carries on).
- The People database holds face crops (small JPEGs) so model switches never re-read photos; "Forget all faces"
  removes them with everything else.
- A macOS update that changes Vision's landmark constellation drops back to a rougher five-point rule until the
  weights are fitted again (`docs/research/people/fit5.py`).
