import json, numpy as np, onnxruntime as ort, torch
from transformers import AutoModel, AutoProcessor
s = ort.InferenceSession("siglip2-base-512-vision.onnx", providers=["CPUExecutionProvider"])
out = s.run(None, {"pixel_values": np.load("ref_in.npy")})[0]
print("onnx vs torch max diff:", float(np.abs(out - np.load("ref_out.npy")).max()))
TAGS = {
 "people": ["portrait", "group photo", "people at a party", "people dancing at a party", "couple", "group of people", "crowd", "child", "baby", "family", "selfie", "bride and groom", "friends laughing"],
 "dance": ["salsa dancing", "bachata dancing", "kizomba dancing", "ballroom dancing", "dance performance on stage", "dance class", "couple dancing", "hip hop dance", "ballet"],
 "events": ["wedding", "birthday party", "concert", "music festival", "nightclub", "DJ performing", "band playing music", "singer on stage", "award ceremony", "church service", "baptism", "graduation"],
 "sport": ["surfing", "swimming", "bodyboarding", "hiking", "running", "cycling", "skateboarding", "rock climbing", "yoga"],
 "nature": ["leaves", "plants", "close-up of a plant", "beach", "ocean waves", "rock pool", "sunset", "sunrise", "mountains", "forest", "waterfall", "river", "lake", "snow", "desert", "flowers", "trees", "clouds", "starry night sky"],
 "places": ["city at night", "city street", "skyline", "architecture", "church interior", "restaurant", "cafe", "bar", "living room", "studio backdrop", "park", "garden", "harbour", "bridge", "temple", "market", "airport", "road trip"],
 "animals": ["dog", "cat", "bird", "seagull", "horse", "cow", "fish", "insect", "butterfly"],
 "things": ["car", "motorbike", "boat", "food", "drinks", "cake", "musical instrument", "microphone", "camera"],
 "light": ["stage lighting", "golden hour light", "blue hour", "night photography", "backlit silhouette", "low light", "neon lights", "fireworks"],
 "shot": ["landscape", "close-up of a face", "full body shot", "wide landscape", "aerial view", "black and white photo", "macro photo", "long exposure", "motion blur", "candid moment", "posed photo"],
}
m = AutoModel.from_pretrained("google/siglip2-base-patch16-512").eval()
p = AutoProcessor.from_pretrained("google/siglip2-base-patch16-512")
PLURAL = {"leaves", "plants", "flowers", "trees", "clouds", "ocean waves", "mountains", "drinks", "fireworks", "neon lights", "stage lighting"}
def prompt(g, t):
    special = {
        "portrait": "a portrait photo of a person", "group photo": "a group photo of people", "couple": "a photo of a couple",
        "crowd": "a photo of a crowd of people", "family": "a family photo", "selfie": "a selfie", "friends laughing": "a photo of friends laughing",
        "people at a party": "a photo of people at a party", "people dancing at a party": "a photo of people dancing at a party",
        "close-up of a face": "a close-up photo of a face", "full body shot": "a full body photo of a person", "wide landscape": "a wide landscape photo",
        "aerial view": "an aerial photo", "black and white photo": "a black and white photo", "macro photo": "a macro photo",
        "long exposure": "a long exposure photo", "motion blur": "a photo with motion blur", "candid moment": "a candid photo",
        "posed photo": "a posed photo of people", "landscape": "a landscape photo", "yoga": "a photo of someone doing yoga",
        "golden hour light": "a photo in golden hour light", "blue hour": "a photo taken at blue hour", "night photography": "a photo taken at night",
        "backlit silhouette": "a backlit silhouette", "low light": "a photo taken in low light", "starry night sky": "a photo of a starry night sky",
        "road trip": "a photo from a road trip", "studio backdrop": "a studio photo against a backdrop", "close-up of a plant": "a close-up photo of a plant",
    }
    if t in special: return special[t]
    if g == "dance" and t.endswith("dancing"): return f"a photo of people {t}"
    if g == "sport": return f"a photo of someone {t}"
    if t in PLURAL: return f"a photo of {t}"
    return f"a photo of {'an' if t[0] in 'aeiou' else 'a'} {t}"
flat = [(g, t) for g, ts in TAGS.items() for t in ts]
with torch.no_grad():
    x = p(text=[prompt(g, t) for g, t in flat], return_tensors="pt", padding="max_length", max_length=64)
    e = m.get_text_features(**x); e = getattr(e, "pooler_output", e)
    e = torch.nn.functional.normalize(e, dim=-1).numpy()
json.dump({"model": "google/siglip2-base-patch16-512", "logit_scale": float(m.logit_scale.exp()), "logit_bias": float(m.logit_bias),
           "tags": [{"group": g, "tag": t} for g, t in flat], "dim": int(e.shape[1])}, open("tags.json", "w"), indent=1)
e.astype("<f4").tofile("tags.f32")
print(len(flat), "tags")
