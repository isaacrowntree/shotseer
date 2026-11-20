import glob, sys, os, cv2, numpy as np, torch
from PIL import Image
from transformers import AutoModel, AutoProcessor
torch.backends.cudnn.enabled = False
root = sys.argv[1]
files = sorted(glob.glob(f"{root}/prev1024/*/*.jpg"))
det = cv2.FaceDetectorYN.create(os.path.expanduser("~/.cache/focalcut/faces/face_detection_yunet_2023mar.onnx"), "", (320, 320), 0.7, 0.3, 50)
m = AutoModel.from_pretrained("google/siglip2-base-patch16-512", torch_dtype=torch.float16).cuda().eval()
p = AutoProcessor.from_pretrained("google/siglip2-base-patch16-512")
prompts = ["a close-up of a face with both eyes closed", "a close-up of a face with eyes open",
           "a close-up of a smiling face", "a close-up of a face with a neutral expression",
           "a close-up of a blurry face", "a close-up of a sharp, in-focus face"]
with torch.no_grad():
    t = p(text=prompts, return_tensors="pt", padding="max_length", max_length=64).to("cuda")
    T = m.get_text_features(**t); T = getattr(T, "pooler_output", T); T = torch.nn.functional.normalize(T.float(), dim=-1)
feats, crops, owner = {}, [], []
def lap(g): return float(cv2.Laplacian(g, cv2.CV_64F).var())
for i, f in enumerate(files):
    img = cv2.imread(f); h, w = img.shape[:2]
    det.setInputSize((w, h)); _, faces = det.detect(img)
    gray = cv2.cvtColor(img, cv2.COLOR_BGR2GRAY)
    overall = lap(cv2.resize(gray, (w // 2, h // 2)))
    if faces is None or len(faces) == 0:
        feats[f] = [0, 0, 0, overall, 0, 0, 0]; continue
    big = max(faces, key=lambda r: r[2] * r[3]); x, y, fw, fh = [int(v) for v in big[:4]]
    pad = int(0.35 * max(fw, fh)); x0, y0 = max(0, x - pad), max(0, y - pad); x1, y1 = min(w, x + fw + pad), min(h, y + fh + pad)
    fg = cv2.resize(gray[max(0, y):y + fh, max(0, x):x + fw], (112, 112)) if fw > 4 and fh > 4 else gray[:8, :8]
    feats[f] = [len(faces), fw * fh / (w * h), lap(fg), overall, 0, 0, 0]
    crops.append(Image.fromarray(cv2.cvtColor(img[y0:y1, x0:x1], cv2.COLOR_BGR2RGB))); owner.append(f)
    if i % 2000 == 0: print(i, len(files), flush=True)
with torch.no_grad():
    for k in range(0, len(crops), 64):
        x = p(images=crops[k:k + 64], return_tensors="pt").to("cuda")
        e = m.get_image_features(pixel_values=x["pixel_values"].half()); e = getattr(e, "pooler_output", e)
        s = torch.nn.functional.normalize(e.float(), dim=-1) @ T.T  # cosine per prompt
        for j, f in enumerate(owner[k:k + 64]):
            r = s[j].cpu().numpy()
            feats[f][4:7] = [float(r[1] - r[0]), float(r[2] - r[3]), float(r[5] - r[4])]  # eyes open, smiling, face sharp
names = sorted(feats)
np.savez(f"{root}/faces.npz", files=np.array([n.replace("/prev1024/", "/prev/") for n in names]), feats=np.array([feats[n] for n in names], dtype=np.float32))
print("faces found in", len(crops), "of", len(files))
