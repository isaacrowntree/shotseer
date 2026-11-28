# Compile time and a crate split (stream RUSTQ, 2026-11-28)

Measured on the owner's Mac (Apple silicon) with the stream rules: `CARGO_BUILD_JOBS=6`,
`CARGO_PROFILE_DEV_DEBUG=0`, a second stream building at the same time. Treat the numbers as
relative. Proposal only: no split is done in this stream.

## What a build costs

`cargo build --timings -p siftshot` (library + CLI, dev profile) into an empty target dir:

| | wall |
|---|---|
| Whole build, 427 units | 188 s (364 s CPU) |
| `mlx-sys` build script (CMake: clones and builds MLX) | 143 s, on the critical path |
| `siftshot` library | 13.8 s |
| `siftshot` CLI binary | 3.7 s |
| next slowest: objc2-foundation 8.5 s, mlx-rs 5.3 s, objc2-av-foundation 4.2 s, then 3 s each (rustls, tokio, image, bindgen, moxcms) | |

Rebuilding after a one-line change to `src/xmp/mod.rs` (warm target):

| Command | wall |
|---|---|
| `cargo build -p siftshot` (lib 1.7 s + CLI 1.6 s) | 3.8 s |
| `cargo test --no-run --lib` | 3.9 s |
| `cargo test --no-run` (lib, CLI, 8 `tests/*.rs`, 25 examples) | 25.5 s |
| `cargo clippy --all-targets` | 14.9 s |
| `cargo test --no-run -p siftshot-app` | 6.6 s (2.6 s after editing only `app/src`) |

Target dirs: this worktree's `target/` is 20 GB after a day (debug + clippy + the Linux e2e volume
outside it + 3 GB of instrumented fuzz builds).

## What it means

- **A fresh build is mostly MLX.** 143 of 188 s is `mlx-sys`'s CMake step, and every new worktree or
  target dir pays it (and one per profile: the fuzz build paid it again). Splitting our crate
  doesn't touch this. What would: build MLX once per machine and share it (`MLX_RS_*` or a
  `CMAKE` cache dir outside target/, if mlx-sys honours one), or a `mlx` cargo feature that is off
  for `check`'s clippy pass and the fuzz build (they never run SigLIP on MLX). **Expected gain: up to
  ~140 s per fresh target dir; the biggest single win available.**
- **The edit loop is already short for the library alone** (2–4 s) because debug info is off; with
  the default `debug = true` it is several times that. Keep `CARGO_PROFILE_DEV_DEBUG=0` (or
  `debug = "line-tables-only"` in `[profile.dev]`) as the project default.
- **What hurts is everything that links the library.** One edit anywhere in `siftshot` rebuilds and
  relinks every test binary in `tests/`, all 25 examples and the CLI (25.5 s), plus clippy of each.
  Those depend on the whole crate even when they use one module.

## Proposed split (along today's module seams)

Lines are from `src/` (64k total). Heavy dependencies follow modules closely:

| Crate | Modules | Heavy deps it would own | Lines |
|---|---|---|---|
| `siftshot-core` | `relpath`, `config`, `media`, `card`, `library`, `records`, `photo_state`, `plan`, `segments`, `trash`, `storage`, `util`, `api` types | chrono, blake3, walkdir, serde | ~6k |
| `siftshot-xmp` | `xmp`, `lightroom`, `merge`, `exports`, `adopt` | quick-xml, rusqlite | ~4k |
| `siftshot-image` | `preview`, `dng`, `ljpeg`, `develop`, `lens`, `horizon`, `dust`, `thumbs`, `video` | image, jxl-oxide, little_exif, fast_image_resize, jpeg-* | ~10k |
| `siftshot-ml` | `ml`, `mlx_siglip`, `faces`, `people`, `cull`, `collections`, `catalog` | ort, mlx-rs (MLX), objc2-vision, rusqlite | ~8k |
| `siftshot-net` | `sync`, `tether`, `components`, `awake` | tokio, libunftp, mdns-sd, spake2, ureq, zip, objc2 ImageCaptureCore, windows WPD | ~7.5k |
| `siftshot` | `browse`, `apple` glue, re-exports, the CLI | everything above | ~4k |

Expected gains (from the measurements above, not from building it):

- **Tests and examples relink only what they use.** `tests/sync.rs` and `tests/tether.rs` would
  depend on core + net; `tests/xmp*.rs` on core + xmp; most examples on image or ml. An edit in
  `xmp` would rebuild the xmp crate (~1 s), `siftshot` and the targets that use xmp, instead of all
  of them: roughly 25 s → 8–10 s for `cargo test --no-run` after an xmp edit, with a similar cut for
  clippy.
- **Parallel front-ends on a clean build:** today the library is one 13.8 s unit on one core at the
  end of the critical path; five crates of 2–4 s each, mostly independent after core, would save
  ~6–8 s of the clean build (small next to MLX).
- **Heavy deps off the paths that don't need them:** tests of core/xmp/net would stop waiting for
  `mlx-sys`, ort and objc2-vision to build, so a fresh target dir could run those tests after ~45 s
  instead of ~190 s.
- **Fewer merge conflicts and clearer ownership**, the same direction as stream CORE's `app-core`.

Costs: `pub(crate)` items crossing the new seams become `pub` (or move); `photo_state`'s registry
has stores in every crate, so the registry stays in core with each crate registering its stores
explicitly at startup (no `inventory`/`linkme`: the owner's rule); `cfg(test)` helpers shared across
modules (`testkit`, `onnxpb::tests`) move to a `siftshot-testkit` crate; the CLI docs test and
`tests/` paths move with their crates. About 2–3 days, best done module by module, starting with
`siftshot-net` (fewest inbound uses) and `siftshot-ml` (the heaviest dependencies), after stream
CORE's app-core work.

## Next steps, in order of value

1. MLX: build once per machine / feature-gate it out of clippy and fuzz builds (~140 s per fresh
   target dir).
2. `debug = "line-tables-only"` for `[profile.dev]` in Cargo.toml, so everyone gets the measured
   loop, not only the agents running with the env var.
3. The split above, net and ml first.

The raw report (`cargo-timing-*.html`) isn't committed: rerun with
`cargo build --timings -p siftshot` into an empty `CARGO_TARGET_DIR`.
