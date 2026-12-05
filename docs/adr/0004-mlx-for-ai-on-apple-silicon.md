# 0004. MLX runs the AI on Apple Silicon

- Status: accepted; amended by [0015](0015-mlx-jit-kernels.md) (JIT kernels, no 136 MB metallib)
- Date: 2026-11-21

## Context

Windows and Linux run SigLIP 2 through ONNX Runtime (CUDA on NVIDIA, DirectML otherwise). On a Mac, the obvious routes were ONNX Runtime's Core ML backend or a native Core ML model (which can use the Neural Engine). The project's own guide for local models on Apple hardware (isaacrowntree/local-llm-coding-guide) says MLX is the engine to use on Apple Silicon, and to measure on your own machine.

## Measurements (M3 Pro, 36 GB, macOS 27.2, SigLIP 2 base 512, 2026-11-21)

| Route | Images/s | Notes |
|---|---|---|
| ONNX Runtime, CPU | 2.3 | |
| ONNX Runtime + Core ML EP (MLProgram) | – | fails to compile the model |
| ONNX Runtime + Core ML EP (NeuralNetwork) | 2.3 | everything falls back to the CPU |
| Native Core ML (coremltools 9, torch 2.7 and 2.15, jit.trace and torch.export) | – | conversion fails (`int` casts, then "non-contiguous dim order"), even with the pooling head and patch embedding rewritten |
| MLX GPU fp16 (Python, compiled) | 24.5 | cosine 0.99999 to the reference |
| **MLX GPU fp16 from Rust (`mlx-rs`, `src/mlx_siglip.rs`)** | **22.3** | cosine 0.999996; weights load in 0.1 s |

## Decision

On macOS the model runs on MLX through `mlx-rs`, with SigLIP's vision tower written out in `src/mlx_siglip.rs`. Weights are Google's own `google/siglip2-base-patch16-512` `model.safetensors`. Since stream LIB (2026-11-27) the components installer downloads the whole 1.5 GB file once, checks it against its published sha256 while it streams, and keeps the vision tensors as published (`siglip2-vision.safetensors`, 374 MB) and the text tensors in f16 (`siglip2-text.safetensors`, 564 MB, for search by any phrase), plus `tokenizer.json`; the vision part alone used to be one unverifiable HTTP range, and the text tower is 75% of the file anyway. The text tower is in `src/mlx_siglip.rs` too (`SiglipText`), sharing the encoder layers; it matches PyTorch at cosine ≥ 0.99999 (`tests/text_parity.rs`). ONNX Runtime isn't downloaded on a Mac. `SHOTSEER_EP=onnx` forces the ONNX path for comparison.

## Consequences

- About 10× faster than ONNX Runtime on the same Mac; the whole library (~39k photos) indexes in about half an hour.
- Building on a Mac needs CMake and Xcode's Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`), because MLX compiles its GPU kernels.
- The Neural Engine is unused. If a later coremltools converts the model, re-measure (per ADR 0001, the latest wins).
