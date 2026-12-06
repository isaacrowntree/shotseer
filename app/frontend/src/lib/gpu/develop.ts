// The Edit view's GPU develop: the passes of src/develop/gpu (generated into shaders.gen.ts) run in
// the order develop::tone_hdr runs its steps, on WebGPU when there is an adapter, else WebGL2 (the
// caller falls back to Rust renders when neither is there). Values come from ./uniforms.ts (Rust's,
// checked by vectors); this file only wires targets, textures and passes.
import type { Edit_Serialize as Edit, LensCorrection } from "../bindings";
import { type Backend, type Tex, type Uniforms } from "./backend";
import { CONSTANTS } from "./shaders.gen";
import { plan, type Effect, type Level, type Source } from "./uniforms";
import { markVecs, spotTexels, type Mark } from "./spots";
import { WebGl } from "./webgl";
import { WebGpu } from "./webgpu";

type Grid = { a: Tex; b: Tex };
export type BackendKind = "webgpu" | "webgl";

export class Develop {
  /** The frame drawn (the source turned by the edit's quarter turns), set by `render`. */
  fw = 0;
  fh = 0;
  /** The upright source's size. */
  w = 0;
  h = 0;
  /** EXIF orientation of the photo shown: spots are in sensor coordinates, the image upright. */
  orientation = 1;
  /** "Visualize spots": the high-contrast dust view, with rings round `marks`. */
  viz = false;
  marks: Mark[] = [];
  /** The screen's HDR headroom (its white over SDR white; 1: SDR) and whether HDR is shown. */
  headroom = 1;
  hdrOn = false;
  private src?: Tex;
  private spotTex?: Tex;
  private spotKey = "";
  private spotCount = 0;
  private matte?: Tex;
  private skin?: Tex;
  private skinFace: number | null = null;
  private geo?: Tex;
  private retouched?: Tex;
  private gain?: Tex;
  private planeMax = 0;
  private lensLut: number[] | null = null;
  private lensC: [number, number] = [0.5, 0.5];
  private luma?: Tex;
  private pic?: Tex;
  private misted?: Tex;
  private grids = new Map<string, Grid>();
  /** The canvas's size as last drawn. */
  private out: [number, number] = [0, 0];

  constructor(readonly gpu: Backend) {}

  get backend(): BackendKind { return this.gpu.kind; }

  /** HDR can be shown: WebGPU, a screen with headroom, the photo's gain plane loaded. */
  get hdrAvailable() { return this.gpu.hdrCapable && this.headroom > 1 && !!this.gain && this.planeMax > 0; }

  setImage(img: HTMLImageElement) {
    this.src = this.gpu.image(this.src, img);
    this.w = img.naturalWidth;
    this.h = img.naturalHeight;
  }

  /** The photo's HDR gain plane (`thumb://…&d=1&g=1`: rawdev's codes, grey), or null (no HDR). */
  setGain(img: HTMLImageElement | null) {
    if (!img) { this.gpu.free(this.gain); this.gain = undefined; this.planeMax = 0; return; }
    this.gain = this.gpu.image(this.gain, img);
    // Its largest code: how far the rendition reaches above white (develop::gpu::hdr_scale).
    const k = document.createElement("canvas");
    k.width = Math.min(img.naturalWidth, 512); k.height = Math.max(1, Math.round((k.width * img.naturalHeight) / Math.max(img.naturalWidth, 1)));
    const x = k.getContext("2d", { willReadFrequently: true })!;
    x.drawImage(img, 0, 0, k.width, k.height);
    const d = x.getImageData(0, 0, k.width, k.height).data;
    let m = 0;
    for (let i = 0; i < d.length; i += 4) m = Math.max(m, d[i]);
    this.planeMax = m;
  }

  /** The photo's person matte (`commands.personMatte`: develop::matte::Wire), or null: a mask in
   *  `people` mode follows it, else (none to be had) its ellipses alone, as the Rust renderer does. */
  setMatte(m: { w: number; h: number; data: string } | null) {
    if (!m) { this.gpu.free(this.matte); this.matte = undefined; return; }
    const rgb = Uint8Array.from(atob(m.data), (ch) => ch.charCodeAt(0));
    const rgba = new Uint8Array(m.w * m.h * 4);
    for (let i = 0; i < m.w * m.h; i++) rgba.set([rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2], 255], i * 4);
    this.matte = this.gpu.bytes(this.matte, m.w, m.h, rgba);
  }

  /** The photo's facial-skin map (`commands.skinMask`: develop::skin::SkinWire), or null: the Face retouch
   *  acts through it, and does nothing without one, as the Rust renderer. */
  setSkin(m: { w: number; h: number; data: string; face: number } | null) {
    if (!m) { this.gpu.free(this.skin); this.skin = undefined; this.skinFace = null; return; }
    const rgb = Uint8Array.from(atob(m.data), (ch) => ch.charCodeAt(0));
    const rgba = new Uint8Array(m.w * m.h * 4);
    for (let i = 0; i < m.w * m.h; i++) rgba.set([rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2], 255], i * 4);
    this.skin = this.gpu.bytes(this.skin, m.w, m.h, rgba);
    this.skinFace = m.face;
  }

  /** The photo's lens correction (`commands.lensCorrection`), or null. */
  setLens(c: LensCorrection | null) {
    this.lensLut = c && c.lut.length === 64 ? c.lut.flat() : null;
    this.lensC = c ? [c.center[0], c.center[1]] : [0.5, 0.5];
  }

  /** The edit's spots (4 RGBA32F texels each), uploaded when they or the image changed. */
  private spots(e: Edit) {
    const { data, count } = spotTexels(e.spots ?? [], this.w, this.h, this.orientation);
    const key = `${this.w}x${this.h}/${this.orientation}/${data.join(",")}`;
    if (key !== this.spotKey || !this.spotTex) {
      this.spotKey = key;
      this.spotTex = this.gpu.floats(this.spotTex, 4, Math.max(1, count), count ? data : new Float32Array(16));
    }
    this.spotCount = count;
  }

  /** Draw the edit; `withCrop` false shows the whole straightened frame (while cropping). */
  render(e: Edit, withCrop: boolean) {
    if (!this.w || !this.src) return;
    const g = this.gpu;
    const source: Source = {
      w: this.w, h: this.h, with_crop: withCrop, lens: this.lensLut ? this.lensC : null, matte: !!this.matte,
      hdr: this.hdrOn && this.hdrAvailable && !this.viz ? { plane_max: this.planeMax, headroom: this.headroom } : null,
      skin: this.skin ? this.skinFace : null,
    };
    const pl = plan(e, source);
    [this.fw, this.fh] = pl.frame;
    const [ow, oh] = pl.out;
    this.out = [ow, oh];
    const hdr = pl.develop.hdr[0] === 1;
    g.canvas(ow, oh, hdr);
    this.spots(e);
    const m = markVecs(this.viz ? this.marks : [], this.w, this.h);
    const u: Uniforms = { ...pl.develop, mode: 0, flip: 0, hdr: 0, nSpots: this.spotCount, viz: this.viz ? 1 : 0, nMarks: m.count, marks: m.data, lens: this.lensLut ?? [] };
    const tex: Record<string, Tex> = { src: this.src, spotTex: this.spotTex!, matteTex: pl.develop.people[0] || pl.develop.skinP[0] ? this.matte! : g.blank, gainTex: this.gain ?? g.blank, skinTex: this.skin ?? g.blank };
    // Process 3's Pop and Sheen: each output pixel's luminance, each level's grid of it, blurred.
    if (pl.presence.length && !this.viz) {
      const luma = (this.luma = g.target(this.luma, ow, oh));
      g.run("develop", { ...u, mode: 1 }, tex, luma);
      for (const lv of pl.presence) tex[`${lv.name}Tex`] = this.grid(lv, "down", { W: [ow, oh] }, luma);
    }
    const mist = this.viz ? null : pl.mist, hal = this.viz ? null : pl.halation, rt = this.viz ? null : pl.retouch;
    const canvas = { flip: g.flipCanvas ? 1 : 0, hdr: hdr ? 1 : 0 };
    if (!mist && !hal && !rt) {
      g.run("develop", { ...u, ...canvas }, tex, null);
      return;
    }
    // The Face retouch, Mist and Halation act on the developed picture: drawn into a texture first (its
    // HDR stops in alpha), then filtered onto the canvas, in that order.
    const intoTex = { flip: 0, hdr: hdr ? 2 : 0 };
    const pic = (this.pic = g.target(this.pic, ow, oh));
    g.run("develop", { ...u, ...intoTex }, tex, pic);
    let from = pic;
    if (rt) {
      // The skin map placed in the output (the develop pass in mode 2), the grids, then the retouch.
      const geo = (this.geo = g.target(this.geo, ow, oh));
      g.run("develop", { ...u, mode: 2, flip: 0, hdr: 0 }, tex, geo);
      const rtex: Record<string, Tex> = { pic, geo };
      rt.levels.forEach((lv, i) => {
        rtex[CONSTANTS.RETOUCH_LEVELS[i]] = this.grid(lv, "rdown", { W: [ow, oh], what: lv.what }, pic, "retouch/", { geo });
      });
      const to = mist || hal ? (this.retouched = g.target(this.retouched, ow, oh)) : null;
      g.run("retouch", { ...rt.pass, ...(to ? intoTex : canvas) }, rtex, to);
      if (to) from = to;
    }
    if (mist) {
      const to = hal ? (this.misted = g.target(this.misted, ow, oh)) : null;
      this.effect("mdown", "mist", mist, from, hal ? intoTex : canvas, to);
      if (to) from = to;
    }
    if (hal) this.effect("hdown", "hal", hal, from, canvas, null);
  }

  /** One effect (develop::mist or develop::halation): its grids from `pic`, blurred, then its pass. */
  private effect(down: "mdown" | "hdown", pass: "mist" | "hal", fx: Effect, pic: Tex, out: Uniforms, to: Tex | null) {
    const tex: Record<string, Tex> = { pic };
    const names = pass === "mist" ? CONSTANTS.MIST_LEVELS : ["hnear", "hfar"];
    fx.levels.forEach((lv, i) => {
      tex[names[i]] = this.grid(lv, down, { W: [pic.w, pic.h], what: lv.what, knee: fx.knee }, pic, `${pass}/`);
    });
    this.gpu.run(pass, { ...fx.pass, ...out }, tex, to);
  }

  /** A level's grid: the cell means of `from` (pass `down`), blurred horizontally then vertically. */
  private grid(lv: Level, down: "down" | "mdown" | "hdown" | "rdown", extra: Uniforms, from: Tex, prefix = "", more: Record<string, Tex> = {}): Tex {
    const g = this.gpu, key = prefix + lv.name, [gw, gh] = lv.grid;
    const old = this.grids.get(key);
    const grid = { a: g.target(old?.a, gw, gh), b: g.target(old?.b, gw, gh) };
    this.grids.set(key, grid);
    g.run(down, { gsz: lv.grid, n: lv.n, ...extra }, { t: from, ...more }, grid.a);
    const blur = { g: lv.grid, sigma: lv.sigma, r: lv.r };
    g.run("blur", { ...blur, dir: [1, 0] }, { t: grid.a }, grid.b);
    g.run("blur", { ...blur, dir: [0, 1] }, { t: grid.b }, grid.a);
    return grid.a;
  }

  /** The picture just drawn, at most `max` px on its long edge (nearest sample, on the GPU), for the
   *  histogram: call right after `render`. Null while the last read is still on its way. */
  sample(max: number): { w: number; h: number; data: Promise<Uint8Array> } | null {
    const [ow, oh] = this.out;
    if (!ow || !oh) return null;
    const k = Math.min(1, max / Math.max(ow, oh));
    const w = Math.max(1, Math.round(ow * k)), h = Math.max(1, Math.round(oh * k));
    const data = this.gpu.sample(w, h);
    return data ? { w, h, data } : null;
  }

  dispose() {
    this.gpu.dispose();
  }
}

/** The GPU develop on `canvas`: WebGPU when it gives an adapter, else WebGL2 (`backends` limits and
 *  orders the choice); null when neither works (the caller renders in Rust). */
export async function createDevelop(canvas: HTMLCanvasElement, opts: { backends?: BackendKind[] } = {}): Promise<Develop | null> {
  for (const kind of opts.backends ?? ["webgpu", "webgl"]) {
    try {
      const b = kind === "webgpu" ? await WebGpu.create(canvas) : new WebGl(canvas);
      if (b) return new Develop(b);
    } catch {
      // the next way
    }
  }
  return null;
}
