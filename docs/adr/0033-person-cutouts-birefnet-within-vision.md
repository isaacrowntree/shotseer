# 0033. Person cut-outs: BiRefNet's outline, kept to Vision's people along their limbs, as an optional component; mask sources behind one seam

- Status: accepted (owner's choice of "option 1", 2026-12-06)
- Date: 2026-12-06
- Amends: 0027 (the people lift's matte), 0003 (a component built by uv)

## Context

The club look lifts people through Vision's person segmentation (`VNGeneratePersonSegmentationRequest`,
accurate). On backlit sunset frames from 2026-12-06 it takes in palm trunks beside a raised arm (DSC01896's
"third arm", DSC01866), leaves (DSC01877), ghosts at the edges (DSC01883), drops a hand and wristband
(DSC01700) and keeps a background person (DSC01919). The owner asked whether SAM 3 would do better.

Tried on those frames (`examples/mattecompare.rs`, docs in the evaluation notes):

- **SAM 3**: gated on Hugging Face (manual approval), so not tested. Licence allows commercial use with
  trade-control terms; 848M parameters, ~3.4 GB. Its masks are binary, which the matte would have to soften.
- **SAM 2.1 tiny** (box prompts from Vision): soft, blotchy outlines; worst of the lot.
- **BiRefNet-portrait** (MIT, 220M parameters, 885 MB; what clean-backdrop already uses): crisp outlines,
  hair and hands kept; but it takes in the trunk on DSC01858 and the drink on DSC01919, since it cuts out
  the foreground, not people.
- **BiRefNet ∩ Vision grown 1.2%**: trunks gone both ways, but a sliver stays on DSC01858 and the hand on
  DSC01700 is trimmed (Vision dropped it).

Speed on an M3 Pro: Vision 40–80 ms; BiRefNet on PyTorch MPS 0.9 s (fp16), 3.4 s to load the model. Its ONNX
export is slow on a Mac (9 s on the CPU, Core ML fails), Core ML conversion is blocked by `deform_conv2d`, and
an MLX port would be weeks of work.

## Decision

- **The person mask is BiRefNet's cut-out kept to where the people are** (`masks::combine`): Vision's person
  area grown by 0.6% of the long edge, plus capsules along each body's pose limbs and head
  (`people::reach`, from the same claims the body split uses), softened; the cut-out × that gate. So a hand
  Vision dropped stays where an arm reaches it, a trunk that is neither near Vision's people nor on a limb
  goes. `matte::refine` and `people`'s body split run on the result as before. `matte::VERSION` 6,
  `people::VERSION` 4, and both caches are keyed by the source (`masks::person_tag`).
- **It is a component, "Better person cut-outs (BiRefNet)"**, macOS only (off a Mac there is no matte to
  improve): uv's managed Python 3.12, PyTorch and friends pinned in `masks::cutout::PACKAGES` and installed
  with `uv pip compile --generate-hashes` + `--require-hashes` into the component's `site/`, the model code
  vendored from clean-backdrop (`assets/masks/birefnet_torch.py`, MIT) and a JSON-lines worker
  (`assets/masks/birefnet_worker.py`), and the weights at a pinned Hugging Face revision, checked by SHA-256.
  Without it: Vision's person cut-out, as before.
- **One worker per session**: started on first use, kept loaded, stopped after 10 minutes idle; a crash
  fails that picture and the next starts a new worker; a model that won't load is not retried for 10
  minutes. Cut-outs are cached by picture content (`<cache>/shotseer/masks`).
- **In the app the cut-out is made in the background**: until it lands Vision's mask stands in, held in
  memory only (never written to the matte/people caches), and when it lands (or fails for good) the photo's
  entries are dropped and `matte-ready` tells the Edit view to fetch its matte again. The CLI waits for it.
- **Mask sources behind one seam** (`masks`): a `Concept` (person now; subject; face, skin, sky and water
  reserved for the face-retouch tool and auto-straighten), `Source`s in order of preference, the first that
  answers wins, a pending one marks the result provisional. New sources `register()` in front.

## Consequences

- Edited thumbnails are keyed by the edit stamp, not the matte, so a thumbnail drawn with Vision's stand-in
  isn't redrawn when the cut-out lands (until the edit changes or the cache is cleared).
- An export started before a photo's cut-out lands uses Vision's stand-in.
- A 1.1 GB download, ~1.6 GB on disk (weights, PyTorch in `site/`, uv's Python); about a second per photo on the GPU once the worker is loaded (~15 s for the first after a start: PyTorch import, model load, Metal kernels).
- Tests use a fake worker (`shotseer tools fake-masks`, `SHOTSEER_TEST_MASK_WORKER`): no model in CI.
- If SAM 3 opens up (or a smaller model does better), it becomes another `Source`; nothing else changes.
