// The GPU develop on WebGL2: the generated GLSL ES 3.00 (naga's, from the WGSL in src/develop/gpu), one
// uniform buffer per pass, samplers by the names naga gave them. Targets are RGBA8 (float colour targets
// are optional in WebGL2 and sampling them misbehaved on the Linux route's llvmpipe).
import { PASSES, pack, type Backend, type PassName, type Tex, type Uniforms } from "./backend";

class GlTex implements Tex {
  fb: WebGLFramebuffer | null = null;
  constructor(readonly t: WebGLTexture, public w: number, public h: number) {}
}

type Program = { prog: WebGLProgram; ubo: WebGLBuffer; samplers: { name: string; loc: WebGLUniformLocation | null }[] };

export class WebGl implements Backend {
  readonly kind = "webgl";
  readonly flipCanvas = true;
  readonly hdrCapable = false;
  readonly blank: GlTex;
  private gl: WebGL2RenderingContext;
  private programs = new Map<PassName, Program>();
  private vao: WebGLVertexArrayObject;

  /** Throws when WebGL2 isn't there (the caller tries the next way). */
  constructor(private cv: HTMLCanvasElement) {
    const gl = cv.getContext("webgl2", { antialias: false, premultipliedAlpha: false, preserveDrawingBuffer: true });
    if (!gl) throw new Error("WebGL2 unavailable");
    this.gl = gl;
    this.vao = gl.createVertexArray()!;
    gl.bindVertexArray(this.vao);
    for (const name of Object.keys(PASSES) as PassName[]) this.programs.set(name, this.link(name));
    this.blank = this.make(1, 1, gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
  }

  private link(name: PassName): Program {
    const gl = this.gl, def = PASSES[name];
    const sh = (type: number, src: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(`${name}: ${gl.getShaderInfoLog(s) ?? "shader"}`);
      return s;
    };
    const prog = gl.createProgram()!;
    gl.attachShader(prog, sh(gl.VERTEX_SHADER, def.vs));
    gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, def.fs));
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(`${name}: ${gl.getProgramInfoLog(prog) ?? "link"}`);
    gl.uniformBlockBinding(prog, gl.getUniformBlockIndex(prog, def.uniform.block), 0);
    const ubo = gl.createBuffer()!;
    return { prog, ubo, samplers: def.textures.map((t) => ({ name: t.name, loc: gl.getUniformLocation(prog, t.glsl) })) };
  }

  /** A texture bound on unit 0, with its filtering. */
  private make(w: number, h: number, filter: number): GlTex {
    const gl = this.gl, t = gl.createTexture()!;
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, t);
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, filter], [gl.TEXTURE_MAG_FILTER, filter], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]])
      gl.texParameteri(gl.TEXTURE_2D, k, v);
    return new GlTex(t, w, h);
  }

  target(old: Tex | undefined, w: number, h: number): Tex {
    if (old instanceof GlTex && old.fb && old.w === w && old.h === h) return old;
    this.free(old);
    const gl = this.gl, t = this.make(w, h, gl.NEAREST);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    t.fb = gl.createFramebuffer()!;
    gl.bindFramebuffer(gl.FRAMEBUFFER, t.fb);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t.t, 0);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.bindTexture(gl.TEXTURE_2D, null);
    return t;
  }

  image(old: Tex | undefined, img: HTMLImageElement): Tex {
    const gl = this.gl;
    const t = old instanceof GlTex && !old.fb ? old : (this.free(old), this.make(0, 0, gl.LINEAR));
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, t.t);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, img);
    t.w = img.naturalWidth; t.h = img.naturalHeight;
    return t;
  }

  bytes(old: Tex | undefined, w: number, h: number, data: Uint8Array): Tex {
    const gl = this.gl;
    const t = old instanceof GlTex && !old.fb ? old : (this.free(old), this.make(w, h, gl.LINEAR));
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, t.t);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, data);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
    t.w = w; t.h = h;
    return t;
  }

  floats(old: Tex | undefined, w: number, h: number, data: Float32Array): Tex {
    const gl = this.gl;
    const t = old instanceof GlTex && !old.fb ? old : (this.free(old), this.make(w, h, gl.NEAREST));
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, t.t);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, w, h, 0, gl.RGBA, gl.FLOAT, data);
    t.w = w; t.h = h;
    return t;
  }

  canvas(w: number, h: number) {
    if (this.cv.width !== w || this.cv.height !== h) { this.cv.width = w; this.cv.height = h; }
  }

  run(pass: PassName, uniforms: Uniforms, textures: Record<string, Tex>, to: Tex | null) {
    const gl = this.gl, p = this.programs.get(pass)!;
    gl.useProgram(p.prog);
    gl.bindBuffer(gl.UNIFORM_BUFFER, p.ubo);
    gl.bufferData(gl.UNIFORM_BUFFER, pack(PASSES[pass], uniforms), gl.DYNAMIC_DRAW);
    gl.bindBufferBase(gl.UNIFORM_BUFFER, 0, p.ubo);
    // Every sampler the program has gets a unit this time, so a target drawn into is never also read.
    p.samplers.forEach((s, unit) => {
      const t = (textures[s.name] ?? this.blank) as GlTex;
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, t.t);
      gl.uniform1i(s.loc, unit);
    });
    const out = to as GlTex | null;
    gl.bindFramebuffer(gl.FRAMEBUFFER, out ? out.fb : null);
    gl.viewport(0, 0, out ? out.w : this.cv.width, out ? out.h : this.cv.height);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  }

  private small?: GlTex;
  sample(w: number, h: number): Promise<Uint8Array> | null {
    const gl = this.gl;
    const t = (this.small = this.target(this.small, w, h) as GlTex);
    // The drawing buffer (kept: preserveDrawingBuffer) scaled into the small target on the GPU, then read.
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, null);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, t.fb);
    gl.blitFramebuffer(0, 0, this.cv.width, this.cv.height, 0, 0, w, h, gl.COLOR_BUFFER_BIT, gl.NEAREST);
    gl.bindFramebuffer(gl.FRAMEBUFFER, t.fb);
    const up = new Uint8Array(w * h * 4);
    gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, up);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    // GL's row 0 is the bottom.
    const out = new Uint8Array(up.length), row = w * 4;
    for (let y = 0; y < h; y++) out.set(up.subarray((h - 1 - y) * row, (h - y) * row), y * row);
    return Promise.resolve(out);
  }

  free(t: Tex | undefined) {
    if (!(t instanceof GlTex) || t === this.blank) return;
    this.gl.deleteTexture(t.t);
    if (t.fb) this.gl.deleteFramebuffer(t.fb);
  }

  dispose() {
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}
