# 0001. Always run the latest of everything; degrade instead of staying backwards compatible

- Status: accepted
- Date: 2026-11-21

## Context

Shotseer depends on fast-moving things: ONNX Runtime, NVIDIA's CUDA/cuDNN/cuBLAS, ffmpeg, the SigLIP model, WebView2, and its own on-disk caches and settings. Keeping old combinations working (old runtimes with new models, old cache formats, old settings files, old app versions talking to new components) multiplies test cases for a small project and slows everything down.

## Decision

1. **Latest wins.** Shotseer, and every component it downloads (ADR 0003), tracks the newest release. Updates are checked in the background and *offered*; the user says yes.
2. **No backwards compatibility.** We don't keep code paths, migrations or shims for older versions of our own formats or of dependencies. When something we wrote changes shape (thumbnail and cull caches, embeddings, settings fields), the new version discards and rebuilds it rather than reading the old one.
3. **Degrade, don't break.** When something is missing, too old, or fails to load, the feature that needs it switches off or falls back. The rest of the app keeps working, and the UI says what's missing and offers the fix (usually "update"):

| What fails | Fallback |
|---|---|
| ffmpeg missing or broken | Video previews use the card's thumbnail file; clips still import |
| AI runtime missing, or CUDA won't initialise (driver too old for the runtime) | CPU inference; if the runtime won't load at all, AI features (search, tags, taste) are off |
| AI model missing | AI features off; import, library and develop unaffected |
| Embeddings from a different model build | Re-embedded by the next index run |
| A cache from an older build (thumbnails, cull scores) | Ignored (versioned cache key) and rebuilt on demand |
| Settings with unknown or missing fields | Defaults for what's missing; unknown fields are dropped on next save |
| App update can't be applied | Keep running the installed version; offer again later |

4. **Library data is the exception.** The user's photos, videos, folder layout, import ledger (`imported.tsv`), flags and edits are never discarded. If their format must change, the new version converts them once, forward only.

## Consequences

- Less code, fewer branches, faster upgrades of the AI stack (e.g. CUDA 12 → 13 needed no compatibility work).
- An update can temporarily cost work: a re-index or cache rebuild after an update is expected and fine.
- Users on old GPU drivers may lose acceleration after a runtime update until they update the driver. The UI should say so rather than pin old runtimes.
- Every new feature must state its fallback when its dependency is absent.
