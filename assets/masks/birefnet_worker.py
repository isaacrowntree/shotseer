"""Shotseer's person cut-out worker (`shotseer::masks::worker`): BiRefNet-portrait kept loaded, one
picture at a time over JSON lines.

Run as `python -I birefnet_worker.py --weights <birefnet-portrait.safetensors>` with the component's
packages in `site/` beside this file (installed with `uv pip install --target`, so the folder can
move). It answers on stdout, one JSON object per line:

- first `{"ready": true, "device": "mps" | "cuda" | "cpu", "load_ms": …}` once the model is loaded
  (or `{"ready": false, "error": "…"}` and exits 3);
- then, for each request line on stdin, `{"id": …, "image": "<in.png>", "out": "<mask.png>"}`, the
  mask written as an 8-bit grey PNG the size of the input and `{"id": …, "ok": true, "ms": …}`, or
  `{"id": …, "error": "…"}`.

It ends at the end of stdin. Pre- and post-processing are clean-backdrop's (rembg's for birefnet):
LANCZOS to 1024x1024, scaled by the maximum, ImageNet mean and std; the sigmoid min-max scaled and
LANCZOS back to the input's size.

BiRefNet: Copyright (c) 2024 ZhengPeng, MIT License (https://github.com/ZhengPeng7/BiRefNet).
"""

import json
import os
import struct
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "site"))
sys.path.insert(0, HERE)


def say(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def load_safetensors(path, torch):
    """A safetensors file as {name: tensor}, without the safetensors package (an 8-byte header
    length, a JSON header, then the raw little-endian tensors)."""
    dtypes = {"F32": torch.float32, "F16": torch.float16, "BF16": torch.bfloat16, "I64": torch.int64,
              "I32": torch.int32, "U8": torch.uint8, "BOOL": torch.bool}
    with open(path, "rb") as f:
        (n,) = struct.unpack("<Q", f.read(8))
        header = json.loads(f.read(n))
        data = bytearray(f.read())
    out = {}
    for name, spec in header.items():
        if name == "__metadata__":
            continue
        a, b = spec["data_offsets"]
        dt = dtypes[spec["dtype"]]
        t = torch.frombuffer(data, dtype=dt, count=(b - a) // dt.itemsize, offset=a) if b > a else torch.empty(0, dtype=dt)
        out[name] = t.reshape(spec["shape"])
    return out


def main():
    args = sys.argv[1:]
    weights = args[args.index("--weights") + 1] if "--weights" in args else os.path.join(HERE, "birefnet-portrait.safetensors")
    t0 = time.time()
    try:
        import numpy as np
        import torch
        from PIL import Image

        from birefnet_torch import BiRefNet

        if torch.backends.mps.is_available():
            device = "mps"
        elif torch.cuda.is_available():
            device = "cuda"
        else:
            device = "cpu"
        net = BiRefNet()
        net.load_state_dict(load_safetensors(weights, torch), strict=True)
        net = net.eval().to(device)
        if device != "cpu":
            net = net.half()
    except Exception as e:  # a broken install, an old macOS, a damaged weights file
        say({"ready": False, "error": f"{type(e).__name__}: {e}"})
        sys.exit(3)
    say({"ready": True, "device": device, "load_ms": round((time.time() - t0) * 1000)})
    mean, std = np.array([0.485, 0.456, 0.406]), np.array([0.229, 0.224, 0.225])
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        rid = None
        try:
            req = json.loads(line)
            rid = req.get("id")
            t = time.time()
            with Image.open(req["image"]) as im:
                img = im.convert("RGB")
            x = np.asarray(img.resize((1024, 1024), Image.Resampling.LANCZOS), dtype=np.float64)
            x = x / max(float(x.max()), 1e-6)
            x = ((x - mean) / std).transpose(2, 0, 1)[None].astype(np.float32)
            with torch.inference_mode():
                xt = torch.from_numpy(x).to(device)
                if device != "cpu":
                    xt = xt.half()
                pred = torch.sigmoid(net(xt))[0, 0].float().cpu().numpy()
            lo, hi = float(pred.min()), float(pred.max())
            pred = (pred - lo) / max(hi - lo, 1e-6)
            mask = Image.fromarray((pred * 255).astype("uint8"), mode="L").resize(img.size, Image.Resampling.LANCZOS)
            tmp = req["out"] + ".part"
            mask.save(tmp, format="PNG")
            os.replace(tmp, req["out"])
            say({"id": rid, "ok": True, "ms": round((time.time() - t) * 1000)})
        except Exception as e:
            say({"id": rid, "error": f"{type(e).__name__}: {e}"})


if __name__ == "__main__":
    main()
