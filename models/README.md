# Local AI models

shotseer's AI runs locally through ONNX Runtime. Files live in the app's data folder
(`%LOCALAPPDATA%\shotseer\models` on Windows, `~/Library/Application Support/shotseer/models` on macOS,
`~/.local/share/shotseer/models` on Linux), or wherever `SHOTSEER_MODELS` points.

| File | What | Licence |
|---|---|---|
| `siglip2-base-512-vision.onnx` | SigLIP 2 image encoder, exported by `export_siglip.py` | Apache-2.0 (google/siglip2-base-patch16-512) |
| `siglip2-base-512-vision-fp16-fused.onnx` | The same encoder in fp16 with fused attention (also from `export_siglip.py`); used on Windows, ~5× faster on DirectML | Apache-2.0 |
| `tags.json`, `tags.f32` | Tag vocabulary + text embeddings, made by `vocab.py`. Built into the app from this folder of the repo (not the data folder); `SHOTSEER_TAGS=<dir>` overrides them for experiments | — |
| `onnxruntime.dll` (+ `DirectML.dll`) | ONNX Runtime 1.24 DirectML build (Windows) | MIT |

Rebuild with a Python env that has `torch transformers onnx onnxruntime sentencepiece`:

```sh
python export_siglip.py && python vocab.py
```
