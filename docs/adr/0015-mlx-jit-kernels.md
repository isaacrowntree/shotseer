# 0015. MLX builds with JIT kernels; nothing version-locked ships beside the app

- Status: accepted
- Date: 2026-11-27
- Amends: [0004](0004-mlx-for-ai-on-apple-silicon.md)

## Context

ADR 0003 keeps heavy dependencies out of the installers. The Mac bundle broke that: 136 MB of its 200 MB was MLX's
precompiled Metal kernels (`mlx.metallib`), against a ~31 MB Windows package. The metallib must match the MLX
compiled into the app exactly, so making it a downloaded "latest" component would mean a component pinned per app
build: the opposite of ADR 0001's "latest, degrade".

## Decision

`mlx-rs` is built with `metal-jit` (CMake `MLX_METAL_JIT=ON`). MLX compiles the kernels SigLIP actually uses from
source at first use; Metal's shader cache keeps them. The remaining metallib (1.5 MB, a few kernels) still ships
beside the executable, as before. `mlx-rs` stays at its latest version in Cargo; nothing else to download.
Measured ([apple-silicon.md §4](../research/apple-silicon.md)): same images/s within noise, identical embeddings
(cosine 1.0), first-ever inference 1.2 s instead of 0.55 s, then 55 ms per run like before.

`xtask package_mac` ships only a JIT metallib (< 32 MB), never a full one that a shared build folder may also hold.

## Consequences

- Installed app 200 MB → 68 MB, DMG 26 MB, update package 28 MB (measured from `cargo xtask package`).
- The first AI run after installing (or after a macOS update clears the shader cache) takes ~0.65 s longer.
- If MLX's JIT can't compile a kernel (no Metal device, a driver bug), the encoder's error turns local AI off with
  its sentence, as a missing model does; `SIFTSHOT_EP=onnx` remains the comparison route.
- Every machine that builds the Mac app builds MLX once more (JIT variant): about 25 minutes on a loaded M3 Pro.
