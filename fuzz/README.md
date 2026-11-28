# Fuzzing

Targets for the parsers that read untrusted bytes; each calls one entry point in `src/fuzz.rs`:

| Target | What it feeds |
|---|---|
| `xmp` | a Lightroom sidecar: `xmp::doc` parse + exact write-back, and the merge with marks |
| `onnx` | an ONNX model file: `people::onnxpb` (People's models on MLX) |
| `media` | a file on a card: EXIF (JPEG, TIFF RAWs, HEIF), MP4 `moov/mvhd`, Sony XML times |
| `sync_request` | a sync request: request line, headers, an upload's query and each JSON body |

```sh
cargo install cargo-fuzz          # once
cargo xtask fuzz <target> [secs]  # default 60 s; seeds from fuzz/seeds/<target>, corpus in fuzz/corpus/<target>
```

It runs on stable Rust without a sanitizer (`-s none`; panics, overflows in debug assertions and
infinite loops are what it finds). A crash is saved in `fuzz/artifacts/<target>/`: fix it, then add the
input to `fuzz/seeds/<target>/` so `cargo test` (`fuzz::tests::entry_points_take_their_seeds`) keeps it
fixed. Seeds made from code are rewritten by `cargo test --lib fuzz::tests::write_seeds -- --ignored`.
Not part of `cargo xtask check`.
