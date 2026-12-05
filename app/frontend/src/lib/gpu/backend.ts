// What the GPU develop needs from a graphics API: targets, textures, and running a generated pass
// (lib/gpu/shaders.gen.ts: WGSL for WebGPU, GLSL ES 3.00 for WebGL2) with its uniforms by field name
// and its textures by WGSL name. Wiring only: the maths is the WGSL in src/develop/gpu.
import { PASSES, type PassDef, type PassName } from "./shaders.gen";

/** A texture the passes read, or an RGBA8 target they draw into (both are readable). */
export interface Tex { readonly w: number; readonly h: number }

export type Uniforms = Record<string, number | ArrayLike<number>>;

export interface Backend {
  readonly kind: "webgpu" | "webgl";
  /** The canvas shows WebGL's row 0 at the bottom: the pass drawn onto it takes `flip` 1. */
  readonly flipCanvas: boolean;
  /** Can show HDR (an extended-range canvas). */
  readonly hdrCapable: boolean;
  /** A stand-in for a texture a pass declares but doesn't read this time (1×1, black). */
  readonly blank: Tex;
  /** An RGBA8 target of w×h, `old` kept when it has that size. */
  target(old: Tex | undefined, w: number, h: number): Tex;
  /** A picture (row 0 = top), sampled with linear filtering. */
  image(old: Tex | undefined, img: HTMLImageElement): Tex;
  /** RGBA8 bytes (row 0 = top), linear filtering. */
  bytes(old: Tex | undefined, w: number, h: number, data: Uint8Array): Tex;
  /** RGBA32F texels (row 0 = top), read exactly. */
  floats(old: Tex | undefined, w: number, h: number, data: Float32Array): Tex;
  /** Size the canvas, and whether it shows HDR (an extended-range canvas: WebGPU only). */
  canvas(w: number, h: number, hdr: boolean): void;
  /** Draw `pass` into `to` (the canvas: null), filling it. */
  run(pass: PassName, uniforms: Uniforms, textures: Record<string, Tex>, to: Tex | null): void;
  /** The canvas as last drawn, scaled on the GPU (nearest sample) to w×h: RGBA8, row 0 = top. Call it
   *  right after drawing (a WebGPU canvas is readable only in that task); resolves later (WebGPU reads
   *  back without waiting on the GPU). Null while a read is still on its way. */
  sample(w: number, h: number): Promise<Uint8Array> | null;
  free(t: Tex | undefined): void;
  dispose(): void;
}

/** A pass's uniform block filled from values by field name (std140 = WGSL layout: the generator checks). */
export function pack(def: PassDef, values: Uniforms): ArrayBuffer {
  const buf = new ArrayBuffer(Math.ceil(def.uniform.size / 16) * 16);
  const f = new Float32Array(buf), i = new Int32Array(buf);
  for (const [name, field] of Object.entries(def.uniform.fields)) {
    const v = values[name];
    if (v === undefined) continue;
    const list: ArrayLike<number> = typeof v === "number" ? [v] : v;
    const lanes = field.type === "f32" || field.type === "i32" ? 1 : Number(field.type[3]);
    const int = field.type === "i32" || field.type.endsWith("i");
    // Arrays: one vec4 per element (stride 16).
    const n = Math.min(list.length, lanes * (field.count ?? 1));
    for (let k = 0; k < n; k++) {
      const at = field.offset / 4 + k;
      if (int) i[at] = Math.round(list[k]); else f[at] = list[k];
    }
  }
  return buf;
}

export { PASSES };
export type { PassName };
