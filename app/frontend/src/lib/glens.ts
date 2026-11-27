// Lens correction in the WebGL preview: the same table and maths as src/lens/mod.rs `correct`
// (exports). Rust builds the table (`commands.lensCorrection`); the shader only looks it up, so
// both agree by construction. One pass: three texture reads (one per colour, for lateral CA) and
// one table lookup per pixel, in linear light, before straighten/crop and tone.
import type { LensCorrection as Correction } from "./bindings";

/** GLSL, inserted into gldevelop.ts's fragment shader after `lin3`. `lensSample(s)` returns the
 *  linear RGB the rest of the shader works on, for source position `s` (pixels, centres at +0.5). */
export const LENS_GLSL = `
uniform vec4 lensLut[64];   // (m_r, m_g, m_b, gain) at output radius i / 63 (lens::model::KNOTS)
uniform float lensOn;
uniform vec2 lensC;         // optical centre, fractions of the frame
vec3 lensSample(vec2 s) {
  if (lensOn < 0.5) return lin3(texture(src, s / size).rgb);
  vec2 ctr = lensC * size, off = s - ctr;
  float t = clamp(length(off) / length(max(ctr, size - ctr)), 0.0, 1.0) * 63.0;
  int i = min(int(t), 62);
  vec4 m = mix(lensLut[i], lensLut[i + 1], t - float(i));
  vec3 c = vec3(texture(src, (ctr + off * m.r) / size).r,
                texture(src, (ctr + off * m.g) / size).g,
                texture(src, (ctr + off * m.b) / size).b);
  return clamp(lin3(c) * m.a, 0.0, 1.0);
}`;

/** Uniforms for LENS_GLSL. */
export class LensGl {
  private lut: WebGLUniformLocation | null;
  private on: WebGLUniformLocation | null;
  private c: WebGLUniformLocation | null;
  private data: Float32Array | null = null;
  private center: [number, number] = [0.5, 0.5];

  constructor(private gl: WebGL2RenderingContext, prog: WebGLProgram) {
    this.lut = gl.getUniformLocation(prog, "lensLut");
    this.on = gl.getUniformLocation(prog, "lensOn");
    this.c = gl.getUniformLocation(prog, "lensC");
  }

  /** The photo's correction (null: nothing to correct). */
  set(c: Correction | null) {
    this.data = c && c.lut.length === 64 ? new Float32Array(c.lut.flat()) : null;
    this.center = c ? [c.center[0], c.center[1]] : [0.5, 0.5];
  }

  bind(enabled: boolean) {
    const gl = this.gl, on = enabled && !!this.data;
    gl.uniform1f(this.on, on ? 1 : 0);
    if (on) {
      gl.uniform4fv(this.lut, this.data!);
      gl.uniform2f(this.c, this.center[0], this.center[1]);
    }
  }
}
