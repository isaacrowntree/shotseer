// Develop on the GPU: the same straighten/crop/tone maths as src/develop/mod.rs (which renders
// exports), as a WebGL2 fragment shader, so every slider move redraws within a frame.
import type { Edit } from "./types";
import { PROCESSES, type LensCorrection } from "./bindings";
import { LENS_GLSL, LensGl } from "./glens";
import { SPOTS_FS, spotTexels, markVecs, fillScale, type Mark } from "./gldust";

// Luminance values between passes are kept in RGBA8 as two bytes (1/65025 steps): float colour
// buffers are optional in WebGL2 and sampling them misbehaved on the Linux route's llvmpipe.
const PACK_GLSL = `
vec4 packL(float v) { v = clamp(v, 0.0, 1.0); float h = floor(v * 255.0) / 255.0; return vec4(h, (v - h) * 255.0, 0.0, 1.0); }
float unpackL(vec4 c) { return c.r + c.g / 255.0; }`;

// presence::Level::sample (and mist's grids): bilinear on a grid at output pixel centre px, edges clamped.
const GRID_GLSL = `
float gridAt(sampler2D t, ivec2 g, vec2 px) {
  ivec2 mx = g - 1;
  vec2 u = px * vec2(g) / outSize - 0.5, fl = floor(u), fr = u - fl;
  ivec2 i = ivec2(fl);
  float a = unpackL(texelFetch(t, clamp(i, ivec2(0), mx), 0)), b = unpackL(texelFetch(t, clamp(i + ivec2(1, 0), ivec2(0), mx), 0));
  float c = unpackL(texelFetch(t, clamp(i + ivec2(0, 1), ivec2(0), mx), 0)), d = unpackL(texelFetch(t, clamp(i + ivec2(1, 1), ivec2(0), mx), 0));
  float top = a + (b - a) * fr.x, bot = c + (d - c) * fr.x;
  return top + (bot - top) * fr.y;
}`;

const VS = `#version 300 es
in vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }`;

const FS = `#version 300 es
precision highp float;
precision highp int; // the grids' index maths passes 2^15 (mediump ints are 16-bit on some GPUs)
uniform sampler2D src;
uniform vec2 size;      // source w, h (upright)
uniform vec2 fsize;     // the frame: the source turned by the edit's quarter turns
uniform int quarter;    // quarter turns clockwise, 0-3 (develop::Edit::quarter)
uniform vec2 outSize;   // output w, h
uniform vec4 crop;      // x, y, w, h (0..1)
uniform float k, sn, cs;
uniform float gain, con, hi, sh, sat, vib, toneK;
uniform vec3 wb;
// Process 2's grading (develop::grade): mask ellipses (cx, cy, rx, ry) + feathers, blacks, roll-off, purple/skin.
uniform int grade, nEll;
uniform vec4 ell[8];
uniform float feath[8], ellAng[8];
uniform float maskEv, blacks, rolloff, knee, floorL, psat, plum, slum;
// Process 3's presence (develop::presence): mode 1 renders each output pixel's luminance, mode 0 the
// picture; popTex / sheenTex are the blurred grids.
uniform int mode;
uniform sampler2D popTex, sheenTex;
uniform ivec2 popSz, sheenSz;
uniform float popA, sheenA, popGain, sheenGain, sheenLift, halo;
// 1: the picture goes to a texture for Mist (texel row j = output row j from the top), not the canvas.
uniform int picOut;
// A mask that follows the people (develop::matte): the person matte over the upright source (r: person,
// g: the surroundings' darkness, b: the lifted person's brightness), sampled where each output pixel comes from.
uniform int people;
uniform sampler2D matteTex;
// The faces Sheen keeps out of (develop::grade::Mask::faces).
uniform int nFace;
uniform vec4 face[8];
uniform float ffeath[8], fang[8];
out vec4 o;
const vec3 LUM = vec3(0.2126, 0.7152, 0.0722);
${PACK_GLSL}
float lin(float v) { return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4); }
float srgb(float v) { v = max(v, 0.0); return v <= 0.0031308 ? v * 12.92 : 1.055 * pow(v, 1.0 / 2.4) - 0.055; }
vec3 lin3(vec3 c) { return vec3(lin(c.r), lin(c.g), lin(c.b)); }
vec3 srgb3(vec3 c) { return vec3(srgb(c.r), srgb(c.g), srgb(c.b)); }
${SPOTS_FS}
// The source as the sensor saw it, dust taken out (dust::remove::apply in Rust, before the lens).
vec3 srcAt(vec2 p) { return spots(texture(src, p / size).rgb, p); }
${LENS_GLSL}
// A point in an ellipse's own axes over its radii (grade::outside): its x axis turned a degrees clockwise.
vec2 ellD(vec2 px, vec4 e, float a, float l) {
  vec2 p = px - e.xy * outSize;
  if (a != 0.0) { float t = radians(a), c = cos(t), s = sin(t); p = vec2(p.x * c + p.y * s, -p.x * s + p.y * c); }
  return p / (e.zw * l);
}
// develop::matte: (person, surroundings' darkness, brightness) at output pixel px, through the crop, straighten and turns.
vec3 matteAt(vec2 px) {
  vec2 f = (crop.xy * fsize + px - fsize / 2.0) / k;
  vec2 s = vec2(f.x * cs - f.y * sn, f.x * sn + f.y * cs) + fsize / 2.0;
  if (quarter == 1) s = vec2(s.y, fsize.x - s.x);
  else if (quarter == 2) s = fsize - s;
  else if (quarter == 3) s = vec2(fsize.y - s.y, s.x);
  vec3 m = texture(matteTex, s / size).rgb;
  return vec3(smoothstep(0.3, 0.7, m.x), m.y, m.z);
}
// matte::ease: the share of the falloff left where the surroundings are lit (EASE = 0.25).
float easeAt(vec2 px) { return people == 1 ? 0.25 + 0.75 * matteAt(px).y : 1.0; }
// matte::pop_hold: Pop held back on the outline's band where the surroundings are lit.
float popHold(vec2 px) { if (people != 1) return 1.0; vec3 m = matteAt(px); return 1.0 - 4.0 * m.x * (1.0 - m.x) * (1.0 - m.y); }
// matte::tame: how far (EV) a lifted person is darkened for being bright already (0: the whole lift).
float tame(vec3 m) {
  if (maskEv <= 0.0 || m.z <= 0.0) return 0.0;
  return clamp(m.z * 8.0 - 8.0 + log2(gain) - log2(max(knee, 1e-3)), 0.0, maskEv);
}
// grade::outside: 0 on a subject (an ellipse, a lifted person), 1 outside them all.
float ellW(vec2 px) {
  float l = max(outSize.x, outSize.y), m = 1.0;
  for (int i = 0; i < 8; i++) {
    if (i >= nEll) break;
    vec4 e = ell[i];
    vec2 d = ellD(px, e, ellAng[i], l);
    float r = length(d), f = feath[i];
    float t = f > 0.0 ? clamp((r - 1.0) / f + 1.0, 0.0, 1.0) : (r > 1.0 ? 1.0 : 0.0);
    m = min(m, t * t * (3.0 - 2.0 * t));
  }
  return m;
}
// grade::Mask::weight: the falloff's share, 0 on a subject (an ellipse, a lifted person).
float maskW(vec2 px) { float m = ellW(px); return people == 1 ? m * (1.0 - matteAt(px).x) : m; }
// grade::Mask::darkening: the falloff, and where the lift is what is taken back for the people being bright.
float darkening(vec2 px) {
  float w = maskW(px), d = maskEv * easeAt(px) * w;
  if (people != 1) return d;
  return d + (1.0 - w) * tame(matteAt(px));
}
float band(float h, float c, float w) { float d = abs(mod(h - c + 180.0, 360.0) - 180.0); return clamp(1.0 - d / w, 0.0, 1.0); }
// develop::grade::hsv_adjust: purple saturation/value and skin value, the hue held.
vec3 hsvAdjust(vec3 c) {
  float mx = max(c.r, max(c.g, c.b)), mn = min(c.r, min(c.g, c.b)), d = mx - mn + 1e-9;
  float h = (mx == c.r ? mod((c.g - c.b) / d, 6.0) : mx == c.g ? (c.b - c.r) / d + 2.0 : (c.r - c.g) / d + 4.0) * 60.0;
  float s = mx > 0.0 ? (mx - mn) / (mx + 1e-9) : 0.0;
  float purple = max(band(h, 275.0, 40.0), band(h, 310.0, 35.0));
  float skin = band(h, 25.0, 25.0) * clamp((s - 0.12) / 0.2, 0.0, 1.0);
  float s2 = clamp(s * (1.0 + psat * purple), 0.0, 1.0);
  float v2 = clamp(mx * (1.0 + plum * purple) * (1.0 + slum * skin), 0.0, 1.0);
  float vs = mx * s;
  if (vs <= 1e-9) return vec3(v2);
  return v2 - (v2 * s2 / vs) * (mx - c);
}
// Everything up to contrast (display space) at output pixel centre px; s is the source position.
vec3 baseAt(vec2 px, out vec2 s) {
  // Output pixel centre -> frame coords -> centred -> un-zoom -> un-rotate -> source (as develop::geometry).
  vec2 f = (crop.xy * fsize + px - fsize / 2.0) / k;
  s = vec2(f.x * cs - f.y * sn, f.x * sn + f.y * cs) + fsize / 2.0;
  // The turned frame -> the upright source (develop::render turns the orientation: preview::turn).
  if (quarter == 1) s = vec2(s.y, fsize.x - s.x);
  else if (quarter == 2) s = fsize - s;
  else if (quarter == 3) s = vec2(fsize.y - s.y, s.x);
  vec3 c, l3 = lensSample(s) * gain * wb; // dust (inside srcAt), then the lens, in linear light: as develop::render
  if (grade == 1) {
    if (nEll > 0) l3 *= exp2(-darkening(px));
    if (blacks != 0.0) l3 *= 1.0 + blacks * clamp(1.0 - (l3.r + l3.g + l3.b) / 3.0 / floorL, 0.0, 1.0);
    if (rolloff != 0.0) {
      float kk = rolloff * 3.0 / (1.0 - knee);
      vec3 ov = max(l3 - knee, 0.0);
      l3 = mix(l3, knee + ov / (1.0 + kk * ov), step(knee, l3));
    }
  }
  // Tone (as develop::tone).
  float l = max(dot(l3, LUM), 1e-6);
  float ld = srgb(l);
  float ws = pow(clamp(1.0 - ld / 0.5, 0.0, 1.0), 2.0);
  float wh = pow(clamp((ld - 0.5) / 0.5, 0.0, 1.0), 2.0);
  float ld2 = clamp(ld + sh * toneK * ws + hi * toneK * wh, 0.0, 1.0);
  l3 *= lin(ld2) / l;
  c = srgb3(l3);
  return (c - 0.5) * (1.0 + con) + 0.5;
}
float lumaOf(vec3 c) { return clamp(dot(c, LUM), 0.0, 1.0); }
${GRID_GLSL}
// grade::Mask::face_weight: 0 inside a face (feathered), 1 clear of them all.
float faceW(vec2 px) {
  float l = max(outSize.x, outSize.y), m = 1.0;
  for (int i = 0; i < 8; i++) {
    if (i >= nFace) break;
    vec4 e = face[i];
    vec2 d = ellD(px, e, fang[i], l);
    float r = length(d), f = ffeath[i];
    float t = f > 0.0 ? clamp((r - 1.0) / f + 1.0, 0.0, 1.0) : (r > 1.0 ? 1.0 : 0.0);
    m = min(m, t * t * (3.0 - 2.0 * t));
  }
  return m;
}
// grade::skin_weight: (skin, HSV saturation).
vec2 skinW(vec3 c) {
  float mx = max(c.r, max(c.g, c.b)), mn = min(c.r, min(c.g, c.b)), d = mx - mn + 1e-9;
  float h = (mx == c.r ? mod((c.g - c.b) / d, 6.0) : mx == c.g ? (c.b - c.r) / d + 2.0 : (c.r - c.g) / d + 4.0) * 60.0;
  float s = mx > 0.0 ? (mx - mn) / (mx + 1e-9) : 0.0;
  return vec2(band(h, 25.0, 25.0) * clamp((s - 0.12) / 0.2, 0.0, 1.0), s);
}
// presence::Presence::not_face: Pop never reaches faces or skin.
float notFaceW(vec3 c, vec2 px) {
  float f = nFace > 0 ? faceW(px) : 1.0;
  if (f <= 0.0) return 0.0;
  vec2 k = skinW(clamp(c, 0.0, 1.0));
  return f * (1.0 - smoothstep(0.05, 0.3, k.x));
}
// presence::Presence::hair: long hair for Sheen, never faces, skin or saturated colour.
float hairW(vec3 c, vec2 px) {
  float f = nFace > 0 ? faceW(px) : 1.0;
  if (f <= 0.0) return 0.0;
  vec2 k = skinW(clamp(c, 0.0, 1.0));
  return f * (1.0 - smoothstep(0.05, 0.3, k.x)) * (1.0 - smoothstep(0.5, 0.8, k.y));
}
// presence::Presence::apply: Pop and Sheen on luminance, every channel scaled by one factor.
vec3 presence(vec3 c, vec2 px) {
  float inside = nEll > 0 ? 1.0 - maskW(px) : 1.0;
  if (inside <= 0.0) return c;
  float l = lumaOf(c);
  if (l <= 1e-4) return c;
  float l2 = l;
  if (popA != 0.0) {
    float d = l - gridAt(popTex, popSz, px);
    l2 += popA * popGain * inside * popHold(px) * notFaceW(c, px) * 4.0 * l * (1.0 - l) * (d / (1.0 + abs(d) / halo));
  }
  if (sheenA != 0.0) {
    float hair = hairW(c, px);
    if (hair > 0.0) {
      float b = gridAt(sheenTex, sheenSz, px), d = l - b;
      float up = smoothstep(0.0, 0.02, d);
      float bnd = smoothstep(0.01, 0.04, l) * (1.0 - smoothstep(0.18, 0.3, l));
      // presence::BACKDROP: only hair against a dark backdrop (the Pop grid, built whenever Sheen is on).
      float backdrop = 1.0 - smoothstep(0.05, 0.12, gridAt(popTex, popSz, px));
      float w = sheenA * inside * hair * up * backdrop;
      float dark = 1.0 - smoothstep(0.1, 0.5, b);
      l2 = l2 * exp2(sheenLift * w * bnd) + sheenGain * w * dark * (d / (1.0 + abs(d) / halo));
    }
  }
  float kf = clamp(l2, 0.0, 1.0) / l, mx = max(c.r, max(c.g, c.b));
  if (kf > 1.0 && mx > 0.0) kf = min(kf, max(1.0 / mx, 1.0));
  return c * kf;
}
void main() {
  vec2 s;
  if (mode == 1) {
    // The luminance presence works on, one output pixel per texel (texel row j = output row j from the top).
    o = packL(lumaOf(baseAt(gl_FragCoord.xy, s)));
    return;
  }
  vec2 px = picOut == 1 ? gl_FragCoord.xy : vec2(gl_FragCoord.x, outSize.y - gl_FragCoord.y);
  vec3 c = baseAt(px, s);
  if (popA != 0.0 || sheenA != 0.0) c = presence(c, px);
  if (grade == 1 && (psat != 0.0 || plum != 0.0 || slum != 0.0)) c = hsvAdjust(clamp(c, 0.0, 1.0));
  float y = dot(c, LUM);
  float mx = max(c.r, max(c.g, c.b)), mn = min(c.r, min(c.g, c.b));
  float sNow = mx > 0.0 ? (mx - mn) / mx : 0.0;
  float amt = 1.0 + sat + vib * (1.0 - sNow);
  o = vec4(clamp(y + (c - y) * amt, 0.0, 1.0), 1.0);
  if (viz == 1) o = vec4(vizView(s), 1.0);
}`;

// presence's grid (develop::presence::Presence::new): the mean luminance of the output pixels x with
// x * gsz / size == cell (integers), from the per-pixel luminance texture.
const DOWN_FS = `#version 300 es
precision highp float;
precision highp int; // the grids' index maths passes 2^15 (mediump ints are 16-bit on some GPUs)
uniform sampler2D t;
uniform ivec2 gsz, W; // the grid's size and the luminance texture's
uniform int n; // the largest cell's side in pixels: the loops' bound is the same for every cell
out vec4 o;
${PACK_GLSL}
void main() {
  ivec2 cell = ivec2(gl_FragCoord.xy);
  ivec2 a = (cell * W + gsz - 1) / gsz, b = ((cell + 1) * W + gsz - 1) / gsz;
  float sum = 0.0;
  // The loops run to a bound every cell shares (n); the cell's own edge is a condition inside.
  for (int yy = 0; yy < 96; yy++) {
    if (yy >= n) break;
    for (int xx = 0; xx < 96; xx++) {
      if (xx >= n) break;
      ivec2 q = a + ivec2(xx, yy);
      if (q.x < b.x && q.y < b.y) sum += unpackL(texelFetch(t, q, 0));
    }
  }
  o = packL(sum / float(max((b.x - a.x) * (b.y - a.y), 1)));
}`;

// presence's blur (develop::presence::blur): separable Gaussian on the grid, edges clamped.
const BLUR_FS = `#version 300 es
precision highp float;
precision highp int; // the grids' index maths passes 2^15 (mediump ints are 16-bit on some GPUs)
uniform sampler2D t;
uniform ivec2 dir;
uniform float sigma;
uniform int r;
uniform ivec2 g; // the grid's size
out vec4 o;
${PACK_GLSL}
void main() {
  ivec2 p = ivec2(gl_FragCoord.xy);
  float sum = 0.0, ws = 0.0;
  for (int k = -32; k <= 32; k++) {
    if (k < -r || k > r) continue;
    float w = exp(-float(k * k) / (2.0 * sigma * sigma));
    sum += w * unpackL(texelFetch(t, clamp(p + dir * k, ivec2(0), g - 1), 0));
    ws += w;
  }
  o = packL(sum / ws);
}`;

// mist's grids (develop::mist::Grid::new): the mean over each cell of the developed picture's linear
// luminance (what 0) or one channel of what blooms (mist::hot; what 1-3: red, green, blue).
const MDOWN_FS = `#version 300 es
precision highp float;
precision highp int; // the grids' index maths passes 2^15 (mediump ints are 16-bit on some GPUs)
uniform sampler2D t;
uniform ivec2 gsz, W; // the grid's size and the picture's
uniform int n, what;
uniform float knee;
out vec4 o;
const vec3 LUM = vec3(0.2126, 0.7152, 0.0722);
${PACK_GLSL}
float lin(float v) { return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4); }
float q(vec3 c) {
  vec3 l = vec3(lin(c.r), lin(c.g), lin(c.b));
  if (what == 0) return dot(l, LUM);
  // mist::hot: the whole pixel, by how far its brightest channel is above the knee (colour kept).
  float w = pow(clamp((max(l.r, max(l.g, l.b)) - knee) / (1.0 - knee), 0.0, 1.0), 1.5);
  return w * (what == 1 ? l.r : what == 2 ? l.g : l.b);
}
void main() {
  ivec2 cell = ivec2(gl_FragCoord.xy);
  ivec2 a = (cell * W + gsz - 1) / gsz, b = ((cell + 1) * W + gsz - 1) / gsz;
  float sum = 0.0;
  for (int yy = 0; yy < 96; yy++) {
    if (yy >= n) break;
    for (int xx = 0; xx < 96; xx++) {
      if (xx >= n) break;
      ivec2 p = a + ivec2(xx, yy);
      if (p.x < b.x && p.y < b.y) sum += q(texelFetch(t, p, 0).rgb);
    }
  }
  o = packL(sum / float(max((b.x - a.x) * (b.y - a.y), 1)));
}`;

// mist::apply: micro-diffusion on luminance, halation in the source's colour, highlight compression,
// in linear light on the developed picture (8-bit, as the Rust renderer's).
const MIST_FS = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D pic, micro, nr, ng, nb, fr, fg, fb;
uniform ivec2 microSz, glowSz;
uniform vec2 outSize;
uniform float soft, add, squash, veil, share;
uniform int toTex; // 1: into a texture for Halation (texel row j = output row j from the top), not the canvas
out vec4 o;
const vec3 LUM = vec3(0.2126, 0.7152, 0.0722);
${PACK_GLSL}
${GRID_GLSL}
float lin(float v) { return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4); }
float srgb(float v) { v = max(v, 0.0); return v <= 0.0031308 ? v * 12.92 : 1.055 * pow(v, 1.0 / 2.4) - 0.055; }
void main() {
  vec2 px = vec2(gl_FragCoord.x, toTex == 1 ? gl_FragCoord.y : outSize.y - gl_FragCoord.y);
  vec3 s = texelFetch(pic, ivec2(px), 0).rgb, c = vec3(lin(s.r), lin(s.g), lin(s.b));
  float l = dot(c, LUM);
  if (l > 1e-6) {
    float mid = clamp(l * 6.0, 0.0, 1.0) * clamp((1.0 - l) * 3.0, 0.0, 1.0);
    c *= (l + (gridAt(micro, microSz, px) - l) * soft * mid) / l;
  }
  vec3 near = vec3(gridAt(nr, glowSz, px), gridAt(ng, glowSz, px), gridAt(nb, glowSz, px));
  vec3 far = vec3(gridAt(fr, glowSz, px), gridAt(fg, glowSz, px), gridAt(fb, glowSz, px));
  c += max(share * near + (1.0 - share) * far - veil, 0.0) * add;
  c /= 1.0 + squash * c;
  o = vec4(clamp(vec3(srgb(c.r), srgb(c.g), srgb(c.b)), 0.0, 1.0), 1.0);
}`;

// halation's grid (develop::halation::apply's Grid): the mean over each cell of what halates
// (halation::hot) in the picture after Mist.
const HDOWN_FS = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D t;
uniform ivec2 gsz, W;
uniform int n;
uniform float knee;
out vec4 o;
const vec3 LUM = vec3(0.2126, 0.7152, 0.0722);
${PACK_GLSL}
float lin(float v) { return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4); }
float hot(vec3 l) { float t = clamp((max(dot(l, LUM), 0.8 * max(l.r, max(l.g, l.b))) - knee) / (1.0 - knee), 0.0, 1.0); return t * t; }
void main() {
  ivec2 cell = ivec2(gl_FragCoord.xy);
  ivec2 a = (cell * W + gsz - 1) / gsz, b = ((cell + 1) * W + gsz - 1) / gsz;
  float sum = 0.0;
  for (int yy = 0; yy < 96; yy++) {
    if (yy >= n) break;
    for (int xx = 0; xx < 96; xx++) {
      if (xx >= n) break;
      ivec2 p = a + ivec2(xx, yy);
      if (p.x < b.x && p.y < b.y) { vec3 c = texelFetch(t, p, 0).rgb; sum += hot(vec3(lin(c.r), lin(c.g), lin(c.b))); }
    }
  }
  o = packL(sum / float(max((b.x - a.x) * (b.y - a.y), 1)));
}`;

// halation::apply: CineStill's red fringe around what halates, less the source's own core, in linear
// light on the picture after Mist (8-bit, as the Rust renderer's).
const HAL_FS = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D pic, hnear, hfar;
uniform ivec2 halSz;
uniform vec2 outSize;
uniform float knee, share, core;
uniform vec3 tint; // the tint × k
out vec4 o;
const vec3 LUM = vec3(0.2126, 0.7152, 0.0722);
${PACK_GLSL}
${GRID_GLSL}
float lin(float v) { return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4); }
float srgb(float v) { v = max(v, 0.0); return v <= 0.0031308 ? v * 12.92 : 1.055 * pow(v, 1.0 / 2.4) - 0.055; }
float hot(vec3 l) { float t = clamp((max(dot(l, LUM), 0.8 * max(l.r, max(l.g, l.b))) - knee) / (1.0 - knee), 0.0, 1.0); return t * t; }
void main() {
  vec2 px = vec2(gl_FragCoord.x, outSize.y - gl_FragCoord.y);
  vec3 s = texelFetch(pic, ivec2(px), 0).rgb, c = vec3(lin(s.r), lin(s.g), lin(s.b));
  float fringe = max(share * gridAt(hnear, halSz, px) + (1.0 - share) * gridAt(hfar, halSz, px) - core * hot(c), 0.0);
  c += fringe * tint;
  o = vec4(clamp(vec3(srgb(c.r), srgb(c.g), srgb(c.b)), 0.0, 1.0), 1.0);
}`;

/** Halation's strength (k = halation / 100 × the process's gain) and the process whose constants it
 *  renders with: an edit using it renders with process 5 at least (develop::Edit::sanitize). Null when
 *  it does nothing. */
export function halationOf(e: Edit, pv: (typeof PROCESSES)[number]) {
  const a = Math.min(Math.max((e.halation ?? 0) / 100, 0), 1);
  if (!a) return null;
  const p = pv.halation_gain > 0 ? pv : PROCESSES.find((x) => x.halation_gain > 0);
  return p ? { k: a * p.halation_gain, p } : null;
}

/** The mist grids: micro-diffusion's luminance, then each channel's glow at the near and far radius. */
const MIST_LEVELS = ["micro", "nr", "ng", "nb", "fr", "fg", "fb"] as const;
type MistLevel = (typeof MIST_LEVELS)[number];

/** develop::presence::grid_dims: the grid for a w×h output and a long edge of `grid` cells. */
export function gridDims(w: number, h: number, grid: number): [number, number] {
  const l = Math.max(w, h, 1), g = Math.max(1, Math.min(grid, l));
  const d = (v: number) => Math.max(1, Math.ceil((v * g) / l));
  return [d(w), d(h)];
}

/** One presence level's textures: the grid and the blur's intermediate (the result lands in `a`). */
type Level = { a: WebGLTexture; b: WebGLTexture; fa: WebGLFramebuffer; fb: WebGLFramebuffer; w: number; h: number };

/** Mist's strength (0..1) and the process whose constants it renders with: an edit using it renders
 *  with process 4 at least (develop::Edit::sanitize). Null when it does nothing. */
export function mistOf(e: Edit, pv: (typeof PROCESSES)[number]) {
  const k = Math.min(Math.max((e.mist ?? 0) / 100, 0), 1);
  if (!k) return null;
  const p = pv.mist_glow > 0 ? pv : PROCESSES.find((x) => x.mist_glow > 0);
  return p ? { k, p } : null;
}

/** The process version's constants (develop::process: unknown → the newest known, 0 → the first). */
export function processOf(v: number | undefined) {
  return PROCESSES[Math.min(Math.max(v ?? 1, 1), PROCESSES.length) - 1];
}

/** The crop clamped inside the frame, as develop::clamp_crop: x, y in 0..1, w, h > 0, x + w <= 1,
 *  y + h <= 1; anything not a finite number, or nothing left, means no crop. */
export function clampCrop(c: readonly number[] | null | undefined): [number, number, number, number] | null {
  if (!c || c.length !== 4 || c.some((v) => !Number.isFinite(v))) return null;
  const x = Math.min(Math.max(c[0], 0), 1), y = Math.min(Math.max(c[1], 0), 1);
  const w = Math.min(c[2], 1 - x), h = Math.min(c[3], 1 - y);
  return w > 0 && h > 0 ? [x, y, w, h] : null;
}

export class GlDevelop {
  private gl: WebGL2RenderingContext;
  private prog: WebGLProgram;
  private tex: WebGLTexture;
  private spotTex: WebGLTexture;
  private spotKey = "";
  /** The frame drawn (the source turned by the edit's quarter turns), set by `render`. */
  fw = 0;
  fh = 0;
  /** EXIF orientation of the photo shown: spots are in sensor coordinates, the image upright. */
  orientation = 1;
  /** "Visualize spots": the high-contrast dust view, with rings round `marks`. */
  viz = false;
  marks: Mark[] = [];
  private u: Record<string, WebGLUniformLocation | null> = {};
  private lens: LensGl;
  /** Process 3's presence: the blur program, its uniforms, a level per tool, a 1×1 stand-in texture. */
  private blurProg: WebGLProgram;
  private downProg: WebGLProgram;
  private ub: Record<string, WebGLUniformLocation | null> = {};
  private ud: Record<string, WebGLUniformLocation | null> = {};
  private levels: { pop?: Level; sheen?: Level } = {};
  /** Process 4's Mist: its programs, the developed picture it starts from, its grids. */
  private mdownProg: WebGLProgram;
  private mistProg: WebGLProgram;
  private um: Record<string, WebGLUniformLocation | null> = {};
  private umd: Record<string, WebGLUniformLocation | null> = {};
  private pic?: Level;
  private mistLevels: Partial<Record<MistLevel, Level>> = {};
  /** Process 5's Halation: its programs, the picture after Mist it starts from, its two grids. */
  private hdownProg: WebGLProgram;
  private halProg: WebGLProgram;
  private uh: Record<string, WebGLUniformLocation | null> = {};
  private uhd: Record<string, WebGLUniformLocation | null> = {};
  private misted?: Level;
  private halLevels: { near?: Level; far?: Level } = {};
  /** Each output pixel's luminance (mode 1), the grids' source. */
  private luma?: Level;
  private blank: WebGLTexture;
  w = 0;
  h = 0;

  /** Throws if WebGL2 isn't available (the caller falls back to rendering in Rust). */
  constructor(private canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl2", { antialias: false, premultipliedAlpha: false, preserveDrawingBuffer: true });
    if (!gl) throw new Error("WebGL2 unavailable");
    this.gl = gl;
    const sh = (type: number, src: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? "shader");
      return s;
    };
    const link = (fs: string) => {
      const p = gl.createProgram()!;
      gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
      gl.attachShader(p, sh(gl.FRAGMENT_SHADER, fs));
      gl.bindAttribLocation(p, 0, "p"); // both programs draw the same triangle
      gl.linkProgram(p);
      if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "link");
      return p;
    };
    const p = link(FS);
    this.blurProg = link(BLUR_FS);
    for (const n of ["t", "dir", "sigma", "r", "g"]) this.ub[n] = gl.getUniformLocation(this.blurProg, n);
    this.downProg = link(DOWN_FS);
    for (const n of ["t", "gsz", "W", "n"]) this.ud[n] = gl.getUniformLocation(this.downProg, n);
    this.mdownProg = link(MDOWN_FS);
    for (const n of ["t", "gsz", "W", "n", "what", "knee"]) this.umd[n] = gl.getUniformLocation(this.mdownProg, n);
    this.mistProg = link(MIST_FS);
    for (const n of ["pic", ...MIST_LEVELS, "microSz", "glowSz", "outSize", "soft", "add", "squash", "veil", "share", "toTex"]) this.um[n] = gl.getUniformLocation(this.mistProg, n);
    this.hdownProg = link(HDOWN_FS);
    for (const n of ["t", "gsz", "W", "n", "knee"]) this.uhd[n] = gl.getUniformLocation(this.hdownProg, n);
    this.halProg = link(HAL_FS);
    for (const n of ["pic", "hnear", "hfar", "halSz", "outSize", "knee", "share", "core", "tint"]) this.uh[n] = gl.getUniformLocation(this.halProg, n);
    this.prog = p;
    gl.useProgram(p);
    for (const n of ["src", "size", "fsize", "quarter", "outSize", "crop", "k", "sn", "cs", "gain", "con", "hi", "sh", "sat", "vib", "toneK", "wb", "grade", "nEll", "ell", "feath", "ellAng", "maskEv", "blacks", "rolloff", "knee", "floorL", "psat", "plum", "slum", "spotTex", "nSpots", "viz", "nMarks", "marks", "mode", "popTex", "sheenTex", "popA", "sheenA", "popGain", "sheenGain", "sheenLift", "halo", "nFace", "face", "ffeath", "fang", "popSz", "sheenSz", "picOut", "people", "matteTex"]) this.u[n] = gl.getUniformLocation(p, n);
    this.lens = new LensGl(gl, p);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    this.blank = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, this.blank);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
    this.tex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]])
      gl.texParameteri(gl.TEXTURE_2D, k, v);
    this.spotTex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, this.spotTex);
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
  }

  /** Upload the edit's spots (4 RGBA32F texels each) when they or the image changed. */
  private uploadSpots(e: Edit) {
    const gl = this.gl;
    const { data, count } = spotTexels(e.spots ?? [], this.w, this.h, this.orientation);
    const key = `${this.w}x${this.h}/${this.orientation}/${data.join(",")}`;
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, this.spotTex);
    if (key !== this.spotKey) {
      this.spotKey = key;
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, 4, Math.max(1, count), 0, gl.RGBA, gl.FLOAT, count ? data : new Float32Array(16));
    }
    gl.uniform1i(this.u.spotTex, 1);
    gl.uniform1i(this.u.nSpots, count);
    const m = markVecs(this.viz ? this.marks : [], this.w, this.h);
    gl.uniform1i(this.u.viz, this.viz ? 1 : 0);
    gl.uniform1i(this.u.nMarks, m.count);
    gl.uniform4fv(this.u.marks, m.data);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
  }

  setImage(img: HTMLImageElement) {
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, img);
    this.w = img.naturalWidth;
    this.h = img.naturalHeight;
  }

  /** The photo's person matte (`commands.personMatte`: develop::matte::Wire), or null: a mask in
   *  `people` mode follows it, else (none to be had) its ellipses alone, as the Rust renderer does. */
  setMatte(m: { w: number; h: number; data: string } | null) {
    const gl = this.gl;
    if (!m) { this.matteOn = false; return; }
    const bytes = Uint8Array.from(atob(m.data), (ch) => ch.charCodeAt(0));
    this.matteTex ??= gl.createTexture()!;
    gl.activeTexture(gl.TEXTURE7);
    gl.bindTexture(gl.TEXTURE_2D, this.matteTex);
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]])
      gl.texParameteri(gl.TEXTURE_2D, k, v);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB8, m.w, m.h, 0, gl.RGB, gl.UNSIGNED_BYTE, bytes);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    this.matteOn = true;
  }
  private matteTex: WebGLTexture | null = null;
  private matteOn = false;

  /** The photo's lens correction (`commands.lensCorrection`), or null. */
  setLens(c: LensCorrection | null) { this.lens.set(c); }

  /** Draw the edit; `withCrop` false shows the whole straightened frame (while cropping). */
  render(e: Edit, withCrop: boolean) {
    if (!this.w) return;
    const gl = this.gl, u = this.u, { w, h } = this;
    const q = (((e.quarter ?? 0) % 4) + 4) % 4;
    const [fw, fh] = q % 2 ? [h, w] : [w, h];
    this.fw = fw; this.fh = fh;
    const [cx, cy, cw, ch] = (withCrop && clampCrop(e.crop)) || [0, 0, 1, 1];
    const ow = Math.max(1, Math.round(fw * cw)), oh = Math.max(1, Math.round(fh * ch));
    if (this.canvas.width !== ow || this.canvas.height !== oh) { this.canvas.width = ow; this.canvas.height = oh; }
    gl.viewport(0, 0, ow, oh);
    const a = (-e.angle * Math.PI) / 180;
    gl.uniform1i(u.mode, 0);
    gl.uniform1i(u.src, 0);
    gl.uniform2f(u.size, w, h);
    gl.uniform2f(u.fsize, fw, fh);
    gl.uniform1i(u.quarter, q);
    gl.uniform2f(u.outSize, ow, oh);
    gl.uniform4f(u.crop, cx, cy, cw, ch);
    gl.uniform1f(u.k, fillScale(fw, fh, e.angle));
    gl.uniform1f(u.sn, Math.sin(a));
    gl.uniform1f(u.cs, Math.cos(a));
    gl.uniform1f(u.gain, 2 ** e.exposure);
    // The edit's own process version (develop::Process): a retune never changes a saved edit.
    const pv = processOf(e.process);
    gl.uniform3f(u.wb, 1 + pv.wb * e.temp, 1 - pv.wb * e.tint, 1 - pv.wb * e.temp);
    gl.uniform1f(u.toneK, pv.tone);
    gl.uniform1f(u.con, e.contrast / 100);
    gl.uniform1f(u.hi, e.highlights / 100);
    gl.uniform1f(u.sh, e.shadows / 100);
    gl.uniform1f(u.sat, e.saturation / 100);
    gl.uniform1f(u.vib, e.vibrance / 100);
    this.bindGrade(e, pv, withCrop ? e.crop : null, w / h);
    this.lens.bind(e.lens !== "off");
    this.uploadSpots(e);
    this.presence(e, pv, ow, oh);
    const mist = this.viz ? null : mistOf(e, pv);
    const hal = this.viz ? null : halationOf(e, pv);
    gl.viewport(0, 0, ow, oh);
    if (!mist && !hal) {
      gl.uniform1i(u.picOut, 0);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      return;
    }
    // Mist acts on the developed picture: drawn into a texture first, then filtered onto the canvas.
    const pic = (this.pic = this.level(this.pic, ow, oh));
    gl.bindFramebuffer(gl.FRAMEBUFFER, pic.fa);
    gl.uniform1i(u.picOut, 1);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.uniform1i(u.picOut, 0);
    if (!hal) {
      this.mist(mist!.k, mist!.p, pic, ow, oh);
      return;
    }
    // Halation acts on the picture after Mist: Mist drawn into a texture too, then Halation onto the canvas.
    let from = pic;
    if (mist) {
      from = this.misted = this.level(this.misted, ow, oh);
      this.mist(mist.k, mist.p, pic, ow, oh, from);
    }
    this.halation(hal.k, hal.p, from, ow, oh);
  }

  /** Process 5's Halation (develop::halation): what halates on a grid, blurred at two radii, then the
   *  fringe pass onto the canvas. */
  private halation(k: number, p: (typeof PROCESSES)[number], pic: Level, ow: number, oh: number) {
    const gl = this.gl, uh = this.uh, uhd = this.uhd;
    const [gw, gh] = gridDims(ow, oh, p.halation_grid);
    const near = (this.halLevels.near = this.level(this.halLevels.near, gw, gh));
    const far = (this.halLevels.far = this.level(this.halLevels.far, gw, gh));
    const long = Math.max(gw, gh);
    const made: [Level, number][] = [[near, p.halation_near_radius * long], [far, p.halation_far_radius * long]];
    gl.useProgram(this.hdownProg);
    gl.uniform1i(uhd.t, 2);
    gl.uniform2i(uhd.W, ow, oh);
    gl.uniform1f(uhd.knee, p.halation_knee);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, pic.a);
    for (const [lv] of made) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, lv.fa);
      gl.viewport(0, 0, lv.w, lv.h);
      gl.uniform2i(uhd.gsz, lv.w, lv.h);
      gl.uniform1i(uhd.n, Math.min(96, Math.ceil(Math.max(ow / lv.w, oh / lv.h)) + 1));
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    gl.useProgram(this.blurProg);
    gl.uniform1i(this.ub.t, 2);
    for (const [lv, sigma] of made) {
      gl.uniform1f(this.ub.sigma, sigma);
      gl.uniform1i(this.ub.r, Math.min(32, Math.max(1, Math.ceil(3 * sigma))));
      gl.uniform2i(this.ub.g, lv.w, lv.h);
      gl.viewport(0, 0, lv.w, lv.h);
      for (const [from, to, dir] of [[lv.a, lv.fb, [1, 0]], [lv.b, lv.fa, [0, 1]]] as const) {
        gl.bindFramebuffer(gl.FRAMEBUFFER, to);
        gl.bindTexture(gl.TEXTURE_2D, from);
        gl.uniform2i(this.ub.dir, dir[0], dir[1]);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
    }
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.useProgram(this.halProg);
    // Units 13-15: no other program samples them, so they can stay bound while others draw into them.
    for (const [i, [name, t]] of ([["pic", pic.a], ["hnear", near.a], ["hfar", far.a]] as const).entries()) {
      gl.activeTexture(gl.TEXTURE13 + i);
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.uniform1i(uh[name], 13 + i);
    }
    gl.uniform2i(uh.halSz, gw, gh);
    gl.uniform2f(uh.outSize, ow, oh);
    gl.uniform1f(uh.knee, p.halation_knee);
    gl.uniform1f(uh.share, p.halation_near_share);
    gl.uniform1f(uh.core, p.halation_core);
    gl.uniform3f(uh.tint, p.halation_tint[0] * k, p.halation_tint[1] * k, p.halation_tint[2] * k);
    gl.viewport(0, 0, ow, oh);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.useProgram(this.prog);
  }

  /** Process 4's Mist (develop::mist): each grid from the picture, blurred, then the filter pass onto
   *  the canvas, or into `to`'s texture when Halation follows. */
  private mist(k: number, p: (typeof PROCESSES)[number], pic: Level, ow: number, oh: number, to?: Level) {
    const gl = this.gl, um = this.um, umd = this.umd;
    const [mw, mh] = gridDims(ow, oh, p.mist_micro_grid), [gw, gh] = gridDims(ow, oh, p.mist_glow_grid);
    const plan: [MistLevel, number, number, number, number][] = [
      ["micro", 0, mw, mh, p.mist_micro_radius * Math.max(mw, mh)],
      ...([1, 2, 3] as const).map((w, i) => [(["nr", "ng", "nb"] as const)[i], w, gw, gh, p.mist_near_radius * Math.max(gw, gh)] as [MistLevel, number, number, number, number]),
      ...([1, 2, 3] as const).map((w, i) => [(["fr", "fg", "fb"] as const)[i], w, gw, gh, p.mist_far_radius * Math.max(gw, gh)] as [MistLevel, number, number, number, number]),
    ];
    const made = plan.map(([name, what, w, h, sigma]) => [(this.mistLevels[name] = this.level(this.mistLevels[name], w, h)), what, sigma] as [Level, number, number]);
    gl.useProgram(this.mdownProg);
    gl.uniform1i(umd.t, 2);
    gl.uniform2i(umd.W, ow, oh);
    gl.uniform1f(umd.knee, p.mist_knee);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, pic.a);
    for (const [lv, what] of made) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, lv.fa);
      gl.viewport(0, 0, lv.w, lv.h);
      gl.uniform2i(umd.gsz, lv.w, lv.h);
      gl.uniform1i(umd.what, what);
      gl.uniform1i(umd.n, Math.min(96, Math.ceil(Math.max(ow / lv.w, oh / lv.h)) + 1));
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    gl.useProgram(this.blurProg);
    gl.uniform1i(this.ub.t, 2);
    for (const [lv, , sigma] of made) {
      gl.uniform1f(this.ub.sigma, sigma);
      gl.uniform1i(this.ub.r, Math.min(32, Math.max(1, Math.ceil(3 * sigma))));
      gl.uniform2i(this.ub.g, lv.w, lv.h);
      gl.viewport(0, 0, lv.w, lv.h);
      for (const [from, to, dir] of [[lv.a, lv.fb, [1, 0]], [lv.b, lv.fa, [0, 1]]] as const) {
        gl.bindFramebuffer(gl.FRAMEBUFFER, to);
        gl.bindTexture(gl.TEXTURE_2D, from);
        gl.uniform2i(this.ub.dir, dir[0], dir[1]);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
    }
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, to ? to.fa : null);
    gl.useProgram(this.mistProg);
    gl.uniform1i(um.toTex, to ? 1 : 0);
    // Units 5-12: the main program never samples them, so they can stay bound while it draws into them.
    gl.activeTexture(gl.TEXTURE5);
    gl.bindTexture(gl.TEXTURE_2D, pic.a);
    gl.uniform1i(um.pic, 5);
    made.forEach(([lv], i) => {
      gl.activeTexture(gl.TEXTURE6 + i);
      gl.bindTexture(gl.TEXTURE_2D, lv.a);
      gl.uniform1i(um[MIST_LEVELS[i]], 6 + i);
    });
    gl.uniform2i(um.microSz, mw, mh);
    gl.uniform2i(um.glowSz, gw, gh);
    gl.uniform2f(um.outSize, ow, oh);
    gl.uniform1f(um.soft, p.mist_micro * k);
    gl.uniform1f(um.add, p.mist_glow * k);
    gl.uniform1f(um.squash, p.mist_compress * k);
    gl.uniform1f(um.veil, p.mist_veil);
    gl.uniform1f(um.share, p.mist_near_share);
    gl.viewport(0, 0, ow, oh);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
    gl.useProgram(this.prog);
  }

  /** A level's textures at the grid's size (made or resized when needed). */
  private level(old: Level | undefined, w: number, h: number): Level {
    const gl = this.gl;
    if (old && old.w === w && old.h === h) return old;
    if (old) { gl.deleteTexture(old.a); gl.deleteTexture(old.b); gl.deleteFramebuffer(old.fa); gl.deleteFramebuffer(old.fb); }
    // Made on unit 2 (the blur's input): unit 0 keeps the photo, which the grid pass samples.
    gl.activeTexture(gl.TEXTURE2);
    const tex = () => {
      const t = gl.createTexture()!;
      gl.bindTexture(gl.TEXTURE_2D, t);
      for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]])
        gl.texParameteri(gl.TEXTURE_2D, k, v);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
      const f = gl.createFramebuffer()!;
      gl.bindFramebuffer(gl.FRAMEBUFFER, f);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 0);
      return [t, f] as const;
    };
    const [a, fa] = tex(), [b, fb] = tex();
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return { a, b, fa, fb, w, h };
  }

  /** Process 3's Pop and Sheen (develop::presence): each level's luminance grid (mode 1), blurred
   *  horizontally then vertically, then bound for the picture pass. Nothing extra when both are 0. */
  private presence(e: Edit, pv: (typeof PROCESSES)[number], ow: number, oh: number) {
    const gl = this.gl, u = this.u;
    const pop = e.pop ?? 0, sheen = e.sheen ?? 0;
    const p = (pop || sheen) && !pv.pop_radius ? (PROCESSES.find((x) => x.pop_radius > 0) ?? pv) : pv;
    const on = p.pop_radius > 0;
    const want: ["pop" | "sheen", number, number, number][] = [];
    // The Pop grid is also Sheen's backdrop, so it's built for either (popA stays 0 without Pop).
    if (on && (pop || sheen)) want.push(["pop", pop || sheen, p.pop_grid, p.pop_radius]);
    if (on && sheen) want.push(["sheen", sheen, p.sheen_grid, p.sheen_radius]);
    gl.uniform1f(u.popA, on ? pop / 100 : 0);
    gl.uniform1f(u.sheenA, on ? sheen / 100 : 0);
    gl.uniform1f(u.popGain, p.pop_gain);
    gl.uniform1f(u.sheenGain, p.sheen_gain);
    gl.uniform1f(u.sheenLift, p.sheen_lift);
    gl.uniform1f(u.halo, p.halo || 1);
    gl.uniform1i(u.popTex, 3);
    gl.uniform1i(u.sheenTex, 4);
    // Never sample a texture being drawn into: the stand-in on both units while the grids render.
    for (const unit of [gl.TEXTURE3, gl.TEXTURE4]) { gl.activeTexture(unit); gl.bindTexture(gl.TEXTURE_2D, this.blank); }
    gl.activeTexture(gl.TEXTURE0);
    if (!want.length) return;
    // Every target made (or resized) first, then each output pixel's luminance, then each level's grid.
    const lu = (this.luma = this.level(this.luma, ow, oh));
    const sized = want.map(([name, , grid, radius]) => {
      const [gw, gh] = gridDims(ow, oh, grid);
      const lv = (this.levels[name] = this.level(this.levels[name], gw, gh));
      return [lv, radius * Math.max(gw, gh)] as [Level, number];
    });
    gl.bindFramebuffer(gl.FRAMEBUFFER, lu.fa);
    gl.viewport(0, 0, ow, oh);
    gl.uniform1i(u.mode, 1);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    const made: [Level, number][] = [];
    gl.useProgram(this.downProg);
    gl.uniform1i(this.ud.t, 2);
    gl.activeTexture(gl.TEXTURE2);
    gl.bindTexture(gl.TEXTURE_2D, lu.a);
    for (const [i, [lv, sigma]] of sized.entries()) {
      made.push([lv, sigma]);
      gl.bindFramebuffer(gl.FRAMEBUFFER, lv.fa);
      gl.viewport(0, 0, lv.w, lv.h);
      gl.uniform2i(this.ud.gsz, lv.w, lv.h);
      gl.uniform2i(this.ud.W, ow, oh);
      gl.uniform1i(this.ud.n, Math.min(96, Math.ceil(Math.max(ow / lv.w, oh / lv.h)) + 1));
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    gl.useProgram(this.blurProg);
    gl.uniform1i(this.ub.t, 2);
    gl.activeTexture(gl.TEXTURE2);
    for (const [lv, sigma] of made) {
      gl.uniform1f(this.ub.sigma, sigma);
      gl.uniform1i(this.ub.r, Math.min(32, Math.max(1, Math.ceil(3 * sigma))));
      gl.uniform2i(this.ub.g, lv.w, lv.h);
      gl.viewport(0, 0, lv.w, lv.h);
      for (const [from, to, dir] of [[lv.a, lv.fb, [1, 0]], [lv.b, lv.fa, [0, 1]]] as const) {
        gl.bindFramebuffer(gl.FRAMEBUFFER, to);
        gl.bindTexture(gl.TEXTURE_2D, from);
        gl.uniform2i(this.ub.dir, dir[0], dir[1]);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
    }
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.useProgram(this.prog);
    gl.uniform1i(u.mode, 0);
    want.forEach(([name], i) => {
      const lv = made[i][0];
      gl.activeTexture(name === "pop" ? gl.TEXTURE3 : gl.TEXTURE4);
      gl.bindTexture(gl.TEXTURE_2D, lv.a);
      gl.uniform2i(name === "pop" ? u.popSz : u.sheenSz, lv.w, lv.h);
    });
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.tex);
  }

  /** Process 2's grading (develop::grade). An edit using a grading tool renders with process 2 at
   *  least (develop::Edit::sanitize), whatever version it was saved with. */
  private bindGrade(e: Edit, pv: (typeof PROCESSES)[number], crop: readonly number[] | null | undefined, aspect: number) {
    const gl = this.gl, u = this.u;
    const uses = !!(e.blacks || e.rolloff || e.purple_sat || e.purple_lum || e.skin_lum || e.mask);
    const p = uses && !pv.grade ? (PROCESSES.find((x) => x.grade) ?? pv) : pv;
    gl.uniform1i(u.grade, p.grade && uses ? 1 : 0);
    // The ellipses also say where Pop and Sheen act, so a mask that darkens nothing still binds them.
    const ells = (p.grade && e.mask ? e.mask.ellipses : []).slice(0, 8);
    const ev = new Float32Array(32), fe = new Float32Array(8), ea = new Float32Array(8);
    ells.forEach((m, i) => { ev.set([m.cx, m.cy, Math.max(m.rx, 0.01), Math.max(m.ry, 0.01)], i * 4); fe[i] = m.feather ?? 0.6; ea[i] = m.angle ?? 0; });
    gl.uniform1i(u.nEll, ells.length);
    // The face keep-outs in this output: the old output-frame ones, then those kept in the upright photo mapped.
    const faces = p.grade && e.mask ? keepoutsInOutput(e.mask, e.quarter ?? 0, e.angle, crop, aspect) : [];
    const fv = new Float32Array(32), ff = new Float32Array(8), fa = new Float32Array(8);
    faces.forEach((m, i) => { fv.set([m.cx, m.cy, Math.max(m.rx, 0.01), Math.max(m.ry, 0.01)], i * 4); ff[i] = m.feather ?? 0.6; fa[i] = m.angle ?? 0; });
    gl.uniform1i(u.nFace, faces.length);
    // A mask that follows the people, with the photo's matte loaded (develop::matte::resolve).
    const people = p.grade && e.mask?.subject === "people" && this.matteOn;
    gl.uniform1i(u.people, people ? 1 : 0);
    gl.uniform1i(u.matteTex, 7);
    gl.activeTexture(gl.TEXTURE7);
    gl.bindTexture(gl.TEXTURE_2D, people ? this.matteTex : this.blank);
    gl.activeTexture(gl.TEXTURE0);
    gl.uniform4fv(u.face, fv);
    gl.uniform1fv(u.ffeath, ff);
    gl.uniform1fv(u.fang, fa);
    gl.uniform4fv(u.ell, ev);
    gl.uniform1fv(u.feath, fe);
    gl.uniform1fv(u.ellAng, ea);
    gl.uniform1f(u.maskEv, e.mask?.ev ?? 0);
    gl.uniform1f(u.blacks, (e.blacks ?? 0) / 100);
    gl.uniform1f(u.rolloff, (e.rolloff ?? 0) / 100);
    gl.uniform1f(u.knee, p.knee);
    gl.uniform1f(u.floorL, p.floor);
    gl.uniform1f(u.psat, (e.purple_sat ?? 0) / 100);
    gl.uniform1f(u.plum, (e.purple_lum ?? 0) / 100);
    gl.uniform1f(u.slum, (e.skin_lum ?? 0) / 100);
  }

  dispose() {
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}

type Ell = { cx: number; cy: number; rx: number; ry: number; feather?: number; angle?: number };

/** develop::keepout::to_output: a face keep-out kept in the upright photo (`Mask.keepouts`) into the
 *  output of an edit turned `quarter` quarters, straightened `angle`° and cropped `crop`, for a photo of
 *  upright `aspect` (width / height). */
export function keepoutToOutput(k: Ell, quarter: number, angle: number, crop: readonly number[] | null | undefined, aspect: number): Ell {
  const q = ((quarter % 4) + 4) % 4;
  let t = { ...k };
  for (let i = 0; i < q; i++) t = { ...t, cx: 1 - t.cy, cy: t.cx, rx: t.ry, ry: t.rx };
  const w = Math.max(q % 2 ? 1 / Math.max(aspect, 1e-3) : aspect, 1e-3), h = 1;
  const kk = fillScale(w, h, angle);
  const [cx, cy, cw, ch] = clampCrop(crop) || [0, 0, 1, 1];
  const a = (-angle * Math.PI) / 180, sn = Math.sin(a), cs = Math.cos(a);
  const dx = t.cx * w - w / 2, dy = t.cy * h - h / 2;
  const fx = (dx * cs + dy * sn) * kk, fy = (-dx * sn + dy * cs) * kk;
  const share = Math.max(cw * w, ch * h) / Math.max(w, h), sc = kk / Math.max(share, 1e-6);
  let ang = (t.angle ?? 0) + angle;
  ang = ((((ang + 180) % 360) + 360) % 360) - 180;
  return { cx: (fx + w / 2 - cx * w) / (cw * w), cy: (fy + h / 2 - cy * h) / (ch * h), rx: t.rx * sc, ry: t.ry * sc, feather: t.feather ?? 0.6, angle: ang };
}

/** develop::keepout::in_output: the mask's old output-frame keep-outs, then its upright ones mapped
 *  (those that can reach the output), at most 8. */
export function keepoutsInOutput(m: { faces?: Ell[]; keepouts?: Ell[] }, quarter: number, angle: number, crop: readonly number[] | null | undefined, aspect: number): Ell[] {
  const mapped = (m.keepouts ?? [])
    .map((k) => keepoutToOutput(k, quarter, angle, crop, aspect))
    .filter((k) => { const r = Math.max(k.rx, k.ry) * (1 + (k.feather ?? 0.6)) * 2; return k.cx > -r && k.cx < 1 + r && k.cy > -r && k.cy < 1 + r; });
  return [...(m.faces ?? []), ...mapped].slice(0, 8);
}

/** The EXIF orientation that shows a photo stored with orientation `o` turned `quarter` quarters clockwise
 *  (as `preview::turn` in Rust): a rotation (clockwise quarters) then an optional horizontal flip. */
export function turn(o: number, quarter: number): number {
  const codes: [number, boolean][] = [[0, false], [0, true], [2, false], [2, true], [1, true], [1, false], [3, true], [3, false]];
  const [r, f] = codes[Math.min(Math.max(o || 1, 1), 8) - 1];
  const q = ((quarter % 4) + 4) % 4;
  const r2 = f ? (r + 4 - q) % 4 : (r + q) % 4;
  return codes.findIndex(([a, b]) => a === r2 && b === f) + 1;
}
