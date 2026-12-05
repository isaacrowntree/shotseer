// The GPU develop on WebGPU: the WGSL from src/develop/gpu as it is. Its canvas can show HDR (ADR 0029):
// configured rgba16float with extended tone mapping, it takes extended sRGB values past 1.
import { PASSES, pack, type Backend, type PassName, type Tex, type Uniforms } from "./backend";

class GpuTex implements Tex {
  view: GPUTextureView;
  constructor(readonly t: GPUTexture, readonly w: number, readonly h: number, readonly sampled: boolean, readonly target: boolean) {
    this.view = t.createView();
  }
}

const RGBA8: GPUTextureFormat = "rgba8unorm";
// WebGPU's flag values (the spec's; TypeScript's DOM types have the interfaces but not these globals).
const FRAGMENT = 0x2;
const BUF = { UNIFORM: 0x40, COPY_DST: 0x8 };
const TEX = { COPY_SRC: 0x1, COPY_DST: 0x2, TEXTURE_BINDING: 0x4, RENDER_ATTACHMENT: 0x10 };
const MAP_READ = 0x1, BUF_MAP_READ = 0x1, BUF_COPY_DST = 0x8;
// The canvas scaled down for reading (the histogram): nearest sample, any canvas format to RGBA8.
// Wiring, not develop maths, so it lives here rather than in src/develop/gpu.
const SAMPLE_WGSL = `
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> dst: vec4f;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
  let size = vec2f(textureDimensions(src));
  let p = min(vec2i(floor(at.xy * size / dst.xy)), vec2i(size) - 1);
  return vec4f(textureLoad(src, p, 0).rgb, 1.0);
}`;

export class WebGpu implements Backend {
  readonly kind = "webgpu";
  readonly flipCanvas = false;
  readonly hdrCapable = true;
  readonly blank: GpuTex;
  private ctx: GPUCanvasContext;
  private modules = new Map<PassName, GPUShaderModule>();
  private layouts = new Map<PassName, GPUBindGroupLayout>();
  private pipelines = new Map<string, GPURenderPipeline>();
  private buffers = new Map<PassName, GPUBuffer>();
  private sampler: GPUSampler;
  private format: GPUTextureFormat = navigator.gpu.getPreferredCanvasFormat();
  private hdr: boolean | null = null;
  /** The canvas can be sampled (configured with TEXTURE_BINDING). */
  private readable = false;

  /** A device on the first adapter, or null (the caller tries WebGL2). */
  static async create(cv: HTMLCanvasElement): Promise<WebGpu | null> {
    if (!("gpu" in navigator) || !navigator.gpu) return null;
    const adapter = await navigator.gpu.requestAdapter().catch(() => null);
    if (!adapter) return null;
    const device = await adapter.requestDevice({ requiredLimits: { maxTextureDimension2D: adapter.limits.maxTextureDimension2D } }).catch(() => null);
    if (!device) return null;
    const ctx = cv.getContext("webgpu") as GPUCanvasContext | null;
    if (!ctx) return null;
    return new WebGpu(cv, device, ctx);
  }

  private constructor(private cv: HTMLCanvasElement, private device: GPUDevice, ctx: GPUCanvasContext) {
    this.ctx = ctx;
    this.sampler = device.createSampler({ magFilter: "linear", minFilter: "linear", addressModeU: "clamp-to-edge", addressModeV: "clamp-to-edge" });
    for (const name of Object.keys(PASSES) as PassName[]) {
      const def = PASSES[name];
      this.modules.set(name, device.createShaderModule({ code: def.wgsl }));
      const entries: GPUBindGroupLayoutEntry[] = [{ binding: def.uniform.binding, visibility: FRAGMENT, buffer: { type: "uniform" } }];
      if (def.textures.some((t) => t.sampled)) entries.push({ binding: 1, visibility: FRAGMENT, sampler: { type: "filtering" } });
      for (const t of def.textures) entries.push({ binding: t.binding, visibility: FRAGMENT, texture: { sampleType: t.sampled ? "float" : "unfilterable-float" } });
      this.layouts.set(name, device.createBindGroupLayout({ entries }));
      this.buffers.set(name, device.createBuffer({ size: Math.ceil(def.uniform.size / 16) * 16, usage: BUF.UNIFORM | BUF.COPY_DST }));
    }
    this.blank = this.texture(1, 1, RGBA8, false);
    device.queue.writeTexture({ texture: this.blank.t }, new Uint8Array(4), { bytesPerRow: 4 }, [1, 1]);
    this.canvas(cv.width || 1, cv.height || 1, false);
  }

  private texture(w: number, h: number, format: GPUTextureFormat, target: boolean) {
    const usage = TEX.TEXTURE_BINDING | TEX.COPY_DST | (target || format === RGBA8 ? TEX.RENDER_ATTACHMENT : 0);
    return new GpuTex(this.device.createTexture({ size: [Math.max(w, 1), Math.max(h, 1)], format, usage }), w, h, format === RGBA8, target);
  }

  private pipeline(pass: PassName, format: GPUTextureFormat) {
    const key = `${pass}/${format}`;
    let p = this.pipelines.get(key);
    if (!p) {
      const module = this.modules.get(pass)!;
      p = this.device.createRenderPipeline({
        layout: this.device.createPipelineLayout({ bindGroupLayouts: [this.layouts.get(pass)!] }),
        vertex: { module, entryPoint: "vs" },
        fragment: { module, entryPoint: "fs", targets: [{ format }] },
        primitive: { topology: "triangle-list" },
      });
      this.pipelines.set(key, p);
    }
    return p;
  }

  target(old: Tex | undefined, w: number, h: number): Tex {
    if (old instanceof GpuTex && old.target && old.w === w && old.h === h) return old;
    this.free(old);
    return this.texture(w, h, RGBA8, true);
  }

  image(old: Tex | undefined, img: HTMLImageElement): Tex {
    const w = img.naturalWidth, h = img.naturalHeight;
    const t = old instanceof GpuTex && !old.target && old.w === w && old.h === h && old.sampled ? old : (this.free(old), this.texture(w, h, RGBA8, false));
    this.device.queue.copyExternalImageToTexture({ source: img }, { texture: t.t }, [w, h]);
    return t;
  }

  bytes(old: Tex | undefined, w: number, h: number, data: Uint8Array): Tex {
    const t = old instanceof GpuTex && !old.target && old.w === w && old.h === h && old.sampled ? old : (this.free(old), this.texture(w, h, RGBA8, false));
    this.device.queue.writeTexture({ texture: t.t }, data as Uint8Array<ArrayBuffer>, { bytesPerRow: w * 4 }, [w, h]);
    return t;
  }

  floats(old: Tex | undefined, w: number, h: number, data: Float32Array): Tex {
    const t = old instanceof GpuTex && !old.sampled && old.w === w && old.h === h ? old : (this.free(old), this.texture(w, h, "rgba32float", false));
    this.device.queue.writeTexture({ texture: t.t }, data as Float32Array<ArrayBuffer>, { bytesPerRow: w * 16 }, [w, h]);
    return t;
  }

  canvas(w: number, h: number, hdr: boolean) {
    if (this.cv.width !== w || this.cv.height !== h) { this.cv.width = w; this.cv.height = h; }
    if (this.hdr === hdr) return;
    this.hdr = hdr;
    this.format = hdr ? "rgba16float" : navigator.gpu.getPreferredCanvasFormat();
    // HDR: values past 1 are light above SDR white, shown up to the screen's headroom.
    const cfg = { device: this.device, format: this.format, alphaMode: "opaque", colorSpace: "srgb", ...(hdr ? { toneMapping: { mode: "extended" } } : {}) } as GPUCanvasConfiguration;
    // Readable by the histogram's sampling pass; a canvas that refuses it still shows the photo (no sampling then).
    try { this.ctx.configure({ ...cfg, usage: TEX.RENDER_ATTACHMENT | TEX.TEXTURE_BINDING }); this.readable = true; }
    catch { this.ctx.configure(cfg); this.readable = false; }
  }

  run(pass: PassName, uniforms: Uniforms, textures: Record<string, Tex>, to: Tex | null) {
    const def = PASSES[pass], d = this.device;
    const buf = this.buffers.get(pass)!;
    // Written, then submitted, before the next pass writes it again (queue order).
    d.queue.writeBuffer(buf, 0, pack(def, uniforms));
    const entries: GPUBindGroupEntry[] = [{ binding: def.uniform.binding, resource: { buffer: buf } }];
    if (def.textures.some((t) => t.sampled)) entries.push({ binding: 1, resource: this.sampler });
    for (const t of def.textures) {
      let tex = (textures[t.name] ?? this.blank) as GpuTex;
      if (t.sampled && !tex.sampled) tex = this.blank;
      entries.push({ binding: t.binding, resource: tex.view });
    }
    const group = d.createBindGroup({ layout: this.layouts.get(pass)!, entries });
    const out = to as GpuTex | null;
    const view = out ? out.view : this.ctx.getCurrentTexture().createView();
    const enc = d.createCommandEncoder();
    const rp = enc.beginRenderPass({ colorAttachments: [{ view, loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 1] }] });
    rp.setPipeline(this.pipeline(pass, out ? RGBA8 : this.format));
    rp.setBindGroup(0, group);
    rp.draw(3);
    rp.end();
    d.queue.submit([enc.finish()]);
  }

  private sampler8?: { pipe: GPURenderPipeline; ubo: GPUBuffer; tex?: GPUTexture; buf?: GPUBuffer; w: number; h: number; busy: boolean };
  sample(w: number, h: number): Promise<Uint8Array> | null {
    const d = this.device;
    if (!this.sampler8) {
      const module = d.createShaderModule({ code: SAMPLE_WGSL });
      const pipe = d.createRenderPipeline({ layout: "auto", vertex: { module, entryPoint: "vs" }, fragment: { module, entryPoint: "fs", targets: [{ format: RGBA8 }] }, primitive: { topology: "triangle-list" } });
      this.sampler8 = { pipe, ubo: d.createBuffer({ size: 16, usage: BUF.UNIFORM | BUF.COPY_DST }), w: 0, h: 0, busy: false };
    }
    const sm = this.sampler8;
    if (sm.busy || !this.readable) return null;
    const row = Math.ceil((w * 4) / 256) * 256; // copies want rows in 256-byte steps
    if (sm.w !== w || sm.h !== h || !sm.tex || !sm.buf) {
      sm.tex?.destroy(); sm.buf?.destroy();
      sm.tex = d.createTexture({ size: [w, h], format: RGBA8, usage: TEX.RENDER_ATTACHMENT | TEX.COPY_SRC });
      sm.buf = d.createBuffer({ size: row * h, usage: BUF_MAP_READ | BUF_COPY_DST });
      sm.w = w; sm.h = h;
    }
    let src: GPUTexture;
    try { src = this.ctx.getCurrentTexture(); } catch { return null; }
    d.queue.writeBuffer(sm.ubo, 0, new Float32Array([w, h, 0, 0]));
    const group = d.createBindGroup({ layout: sm.pipe.getBindGroupLayout(0), entries: [{ binding: 0, resource: src.createView() }, { binding: 1, resource: { buffer: sm.ubo } }] });
    const enc = d.createCommandEncoder();
    const rp = enc.beginRenderPass({ colorAttachments: [{ view: sm.tex.createView(), loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 1] }] });
    rp.setPipeline(sm.pipe); rp.setBindGroup(0, group); rp.draw(3); rp.end();
    enc.copyTextureToBuffer({ texture: sm.tex }, { buffer: sm.buf, bytesPerRow: row }, [w, h]);
    d.queue.submit([enc.finish()]);
    sm.busy = true;
    const buf = sm.buf;
    return buf.mapAsync(MAP_READ).then(() => {
      const raw = new Uint8Array(buf.getMappedRange());
      const out = new Uint8Array(w * h * 4);
      for (let y = 0; y < h; y++) out.set(raw.subarray(y * row, y * row + w * 4), y * w * 4);
      buf.unmap();
      return out;
    }).finally(() => { sm.busy = false; });
  }

  free(t: Tex | undefined) {
    if (t instanceof GpuTex && t !== this.blank) t.t.destroy();
  }

  dispose() {
    this.device.destroy();
  }
}
