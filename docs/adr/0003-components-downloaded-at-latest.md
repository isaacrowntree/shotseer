# 0003. Heavy dependencies are components, downloaded at their latest versions

- Status: accepted
- Date: 2026-11-21

## Context

ffmpeg (~170 MB), ONNX Runtime with NVIDIA CUDA/cuDNN/cuBLAS (~1.3 GB) and the SigLIP 2 model (~190 MB) dwarf the app itself (~30 MB). Which runtime is right depends on the PC (NVIDIA vs other GPUs), and all of them release often. Bundling pinned copies makes the installer huge and stale.

## Decision

The installer ships only Shotseer. `src/components.rs` installs the rest on first run (Settings → Updates & components, or `shotseer components --install`), at their latest versions, in the style of SVP's online installer:

| Component | Source | Rule |
|---|---|---|
| ffmpeg | BtbN FFmpeg-Builds, newest `nX.Y` LGPL win64 build | Skipped if an ffmpeg at least as new is on PATH |
| AI runtime | PyPI wheels | NVIDIA driver present: `onnxruntime-gpu` plus every `nvidia-*` package its metadata requires (cuda, cudnn extras), resolved transitively. Otherwise `onnxruntime-directml`. Only the shared libraries are kept |
| AI model | Hugging Face `onnx-community/siglip2-base-patch16-512-ONNX` | fp16 on GPUs. Versioned by the file's LFS checksum, so repo edits don't re-download it |

Each lands in `%LOCALAPPDATA%\shotseer\components\<id>\` with a `component.json`. Installs build into `<id>.new` and swap in, so a failed download never breaks a working copy. Per ADR 0001 there's no pinning: if a new runtime needs a newer driver, the app degrades to CPU and says so.

## Consequences

- An 18 MB-class installer; first run needs the internet.
- We depend on PyPI, GitHub and Hugging Face being reachable; when they aren't, what's installed keeps working.
- No hosting of our own needed (our fused fp16 model export is ~2x faster but isn't hosted; a PC that has it locally uses it).
