# Rotate real photos by known angles: out/<i>.jpg + list.tsv path<TAB>edit angle that undoes it (+ = clockwise).
import sys, os, math, random
from PIL import Image
src, out = sys.argv[1], sys.argv[2]; os.makedirs(out, exist_ok=True)
rnd = random.Random(3); rows = []
for i, p in enumerate(open(src).read().split()):
    im = Image.open(p).convert("RGB"); w, h = im.size
    r = rnd.choice([-1, 1]) * rnd.choice([0.3, 0.6, 1.0, 1.5, 2.5, 4.0, 6.0])
    rot = im.rotate(r, resample=Image.BICUBIC)  # counter-clockwise by r
    t = math.radians(abs(r)); k = max((w * math.cos(t) + h * math.sin(t)) / w, (w * math.sin(t) + h * math.cos(t)) / h)
    cw, ch = w / k, h / k
    rot = rot.crop(((w - cw) / 2, (h - ch) / 2, (w + cw) / 2, (h + ch) / 2)).resize((w, h), Image.BICUBIC)
    q = f"{out}/r{i:03d}.jpg"; rot.save(q, quality=92); rows.append(f"{q}\t{r}")
open(f"{out}/list.tsv", "w").write("\n".join(rows) + "\n")
