"""Prototype agent-driven grade: per-frame parameters chosen by looking at the frame.

python grade.py params.json in_dir out_dir
Each entry: file, ev, temp (+warm/-cool, ~stops of r/b gain), tint (+magenta/-green), highlights (0..1 roll-off),
blacks (EV pull on the darkest tones), purple_sat, purple_lum, skin_lum, vibrance,
vignette: {cx, cy (0..1 of the frame), rx, ry (radius as share of the long edge), ev (darkening outside), feather}.
"""
import json, sys
from pathlib import Path
import numpy as np
from PIL import Image, ImageOps


def to_lin(x):
    return np.where(x <= 0.04045, x / 12.92, ((x + 0.055) / 1.055) ** 2.4)


def to_srgb(x):
    x = np.clip(x, 0, 1)
    return np.where(x <= 0.0031308, x * 12.92, 1.055 * x ** (1 / 2.4) - 0.055)


def rgb_to_hsv(rgb):
    r, g, b = rgb[..., 0], rgb[..., 1], rgb[..., 2]
    mx, mn = rgb.max(-1), rgb.min(-1)
    d = mx - mn + 1e-9
    h = np.where(mx == r, ((g - b) / d) % 6, np.where(mx == g, (b - r) / d + 2, (r - g) / d + 4)) * 60
    s = np.where(mx > 0, (mx - mn) / (mx + 1e-9), 0)
    return h, s, mx


def hsv_to_rgb(h, s, v):
    c = v * s
    x = c * (1 - np.abs((h / 60) % 2 - 1))
    m = v - c
    z = np.zeros_like(h)
    i = (h // 60).astype(int) % 6
    r = np.choose(i, [c, x, z, z, x, c])
    g = np.choose(i, [x, c, c, x, z, z])
    b = np.choose(i, [z, z, x, c, c, x])
    return np.stack([r + m, g + m, b + m], -1)


def band(h, centre, width):
    d = np.abs((h - centre + 180) % 360 - 180)
    return np.clip(1 - d / width, 0, 1)


def grade(img, p):
    x = to_lin(np.asarray(img, dtype=np.float32) / 255)
    H, W = x.shape[:2]
    # exposure and white balance in linear light
    t, tint = p.get("temp", 0), p.get("tint", 0)
    gains = np.array([2 ** (t / 2), 2 ** (-tint / 2), 2 ** (-t / 2)], dtype=np.float32)
    x = x * gains * 2 ** p.get("ev", 0)
    # subject-centred vignette: darken outside an ellipse around the subject
    v = p.get("vignette")
    if v:
        L = max(H, W)
        yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
        dx = (xx - v["cx"] * W) / (v["rx"] * L)
        dy = (yy - v["cy"] * H) / (v["ry"] * L)
        r = np.sqrt(dx * dx + dy * dy)
        f = v.get("feather", 0.6)
        m = np.clip((r - 1) / f + 1, 0, 1) if f > 0 else (r > 1).astype(np.float32)
        m = m * m * (3 - 2 * m)
        x = x * (2 ** (-v["ev"] * m))[..., None]
    # blacks: pull the darkest tones down (contrast without crushing midtones)
    b = p.get("blacks", 0)
    if b:
        lum = x.mean(-1, keepdims=True)
        x = x * (1 - b * np.clip(1 - lum / 0.02, 0, 1))
    # highlight roll-off (keeps light trails from clipping)
    hl = p.get("highlights", 0)
    if hl:
        knee = 0.55
        over = np.clip(x - knee, 0, None)
        x = np.where(x > knee, knee + over / (1 + hl * 3 * over / (1 - knee)), x)
    s = to_srgb(x)
    # HSL: purple/magenta down, skin luminance up, vibrance
    h, sat, val = rgb_to_hsv(s)
    purple = np.maximum(band(h, 275, 40), band(h, 310, 35))
    skin = band(h, 25, 25) * np.clip((sat - 0.12) / 0.2, 0, 1)
    sat = sat * (1 + p.get("purple_sat", 0) * purple)
    val = val * (1 + p.get("purple_lum", 0) * purple) * (1 + p.get("skin_lum", 0) * skin)
    vib = p.get("vibrance", 0)
    sat = sat + vib * sat * (1 - sat) * (1 - skin * 0.7)
    s = hsv_to_rgb(h, np.clip(sat, 0, 1), np.clip(val, 0, 1))
    return Image.fromarray((np.clip(s, 0, 1) * 255 + 0.5).astype(np.uint8))


def main():
    params, src, out = json.load(open(sys.argv[1])), Path(sys.argv[2]), Path(sys.argv[3])
    out.mkdir(exist_ok=True)
    for p in params:
        img = ImageOps.exif_transpose(Image.open(src / p["file"])).convert("RGB")
        g = grade(img, p)
        g.save(out / p["file"], quality=90)
        both = Image.new("RGB", (img.width * 2 + 16, img.height), (255, 255, 255))
        both.paste(img, (0, 0)); both.paste(g, (img.width + 16, 0))
        both.thumbnail((1800, 1800))
        both.save(out / ("ba-" + p["file"]), quality=85)
        print("graded", p["file"])


main()
