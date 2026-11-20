import os, sys, glob, torch, numpy as np
from PIL import Image
from transformers import AutoModel, AutoProcessor
torch.backends.cudnn.enabled = False  # broken cuDNN engines in this venv
root = sys.argv[1]
files = sorted(glob.glob(f"{root}/prev/*/*.jpg"))
m = AutoModel.from_pretrained("google/siglip2-base-patch16-512", torch_dtype=torch.float16).cuda().eval()
p = AutoProcessor.from_pretrained("google/siglip2-base-patch16-512")
embs = []
with torch.no_grad():
    for i in range(0, len(files), 32):
        ims = [Image.open(f).convert("RGB") for f in files[i:i + 32]]
        x = p(images=ims, return_tensors="pt").to("cuda")
        e = m.get_image_features(pixel_values=x["pixel_values"].half())
        e = getattr(e, "pooler_output", e)
        embs.append(torch.nn.functional.normalize(e.float(), dim=-1).cpu().numpy())
        if i % 1600 == 0: print(i, len(files), flush=True)
np.savez(f"{root}/emb.npz", files=np.array(files), emb=np.concatenate(embs))
print("done", len(files))
