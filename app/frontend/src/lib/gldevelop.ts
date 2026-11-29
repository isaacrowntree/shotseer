// Develop on the GPU: the same straighten/crop/tone maths as src/develop/mod.rs (which renders
// exports), as a WebGL2 fragment shader, so every slider move redraws within a frame.
import type { Edit } from "./types";
import { PROCESSES, type LensCorrection } from "./bindings";
import { LENS_GLSL, LensGl } from "./glens";
import { SPOTS_FS, spotTexels, markVecs, fillScale, type Mark } from "./gldust";

const VS = `#version 300 es
in vec2 p; void main() { gl_Position = vec4(p, 0.0, 1.0); }`;

const FS = `#version 300 es
precision highp float;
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
uniform float feath[8];
uniform float maskEv, blacks, rolloff, knee, floorL, psat, plum, slum;
out vec4 o;
const vec3 LUM = vec3(0.2126, 0.7152, 0.0722);
float lin(float v) { return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4); }
float srgb(float v) { v = max(v, 0.0); return v <= 0.0031308 ? v * 12.92 : 1.055 * pow(v, 1.0 / 2.4) - 0.055; }
vec3 lin3(vec3 c) { return vec3(lin(c.r), lin(c.g), lin(c.b)); }
vec3 srgb3(vec3 c) { return vec3(srgb(c.r), srgb(c.g), srgb(c.b)); }
${SPOTS_FS}
// The source as the sensor saw it, dust taken out (dust::remove::apply in Rust, before the lens).
vec3 srcAt(vec2 p) { return spots(texture(src, p / size).rgb, p); }
${LENS_GLSL}
float maskW(vec2 px) {
  float l = max(outSize.x, outSize.y), m = 1.0;
  for (int i = 0; i < 8; i++) {
    if (i >= nEll) break;
    vec4 e = ell[i];
    vec2 d = vec2((px.x - e.x * outSize.x) / (e.z * l), (px.y - e.y * outSize.y) / (e.w * l));
    float r = length(d), f = feath[i];
    float t = f > 0.0 ? clamp((r - 1.0) / f + 1.0, 0.0, 1.0) : (r > 1.0 ? 1.0 : 0.0);
    m = min(m, t * t * (3.0 - 2.0 * t));
  }
  return m;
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
void main() {
  // Output pixel centre -> frame coords -> centred -> un-zoom -> un-rotate -> source (as develop::geometry).
  vec2 px = vec2(gl_FragCoord.x, outSize.y - gl_FragCoord.y);
  vec2 f = (crop.xy * fsize + px - fsize / 2.0) / k;
  vec2 s = vec2(f.x * cs - f.y * sn, f.x * sn + f.y * cs) + fsize / 2.0;
  // The turned frame -> the upright source (develop::render turns the orientation: preview::turn).
  if (quarter == 1) s = vec2(s.y, fsize.x - s.x);
  else if (quarter == 2) s = fsize - s;
  else if (quarter == 3) s = vec2(fsize.y - s.y, s.x);
  vec3 c, l3 = lensSample(s) * gain * wb; // dust (inside srcAt), then the lens, in linear light: as develop::render
  if (grade == 1) {
    if (nEll > 0) l3 *= exp2(-maskEv * maskW(px));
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
  c = (c - 0.5) * (1.0 + con) + 0.5;
  if (grade == 1 && (psat != 0.0 || plum != 0.0 || slum != 0.0)) c = hsvAdjust(clamp(c, 0.0, 1.0));
  float y = dot(c, LUM);
  float mx = max(c.r, max(c.g, c.b)), mn = min(c.r, min(c.g, c.b));
  float sNow = mx > 0.0 ? (mx - mn) / mx : 0.0;
  float amt = 1.0 + sat + vib * (1.0 - sNow);
  o = vec4(clamp(y + (c - y) * amt, 0.0, 1.0), 1.0);
  if (viz == 1) o = vec4(vizView(s), 1.0);
}`;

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
    const p = gl.createProgram()!;
    gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FS));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "link");
    this.prog = p;
    gl.useProgram(p);
    for (const n of ["src", "size", "fsize", "quarter", "outSize", "crop", "k", "sn", "cs", "gain", "con", "hi", "sh", "sat", "vib", "toneK", "wb", "grade", "nEll", "ell", "feath", "maskEv", "blacks", "rolloff", "knee", "floorL", "psat", "plum", "slum", "spotTex", "nSpots", "viz", "nMarks", "marks"]) this.u[n] = gl.getUniformLocation(p, n);
    this.lens = new LensGl(gl, p);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    const loc = gl.getAttribLocation(p, "p");
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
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
    this.bindGrade(e, pv);
    this.lens.bind(e.lens !== "off");
    this.uploadSpots(e);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  /** Process 2's grading (develop::grade). An edit using a grading tool renders with process 2 at
   *  least (develop::Edit::sanitize), whatever version it was saved with. */
  private bindGrade(e: Edit, pv: (typeof PROCESSES)[number]) {
    const gl = this.gl, u = this.u;
    const uses = !!(e.blacks || e.rolloff || e.purple_sat || e.purple_lum || e.skin_lum || e.mask);
    const p = uses && !pv.grade ? (PROCESSES.find((x) => x.grade) ?? pv) : pv;
    gl.uniform1i(u.grade, p.grade && uses ? 1 : 0);
    const ells = (p.grade && e.mask && e.mask.ev ? e.mask.ellipses : []).slice(0, 8);
    const ev = new Float32Array(32), fe = new Float32Array(8);
    ells.forEach((m, i) => { ev.set([m.cx, m.cy, Math.max(m.rx, 0.01), Math.max(m.ry, 0.01)], i * 4); fe[i] = m.feather ?? 0.6; });
    gl.uniform1i(u.nEll, ells.length);
    gl.uniform4fv(u.ell, ev);
    gl.uniform1fv(u.feath, fe);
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

/** The EXIF orientation that shows a photo stored with orientation `o` turned `quarter` quarters clockwise
 *  (as `preview::turn` in Rust): a rotation (clockwise quarters) then an optional horizontal flip. */
export function turn(o: number, quarter: number): number {
  const codes: [number, boolean][] = [[0, false], [0, true], [2, false], [2, true], [1, true], [1, false], [3, true], [3, false]];
  const [r, f] = codes[Math.min(Math.max(o || 1, 1), 8) - 1];
  const q = ((quarter % 4) + 4) % 4;
  const r2 = f ? (r + 4 - q) % 4 : (r + q) % 4;
  return codes.findIndex(([a, b]) => a === r2 && b === f) + 1;
}
