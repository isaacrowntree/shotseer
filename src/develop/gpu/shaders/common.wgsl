// Shared by every pass (develop::gpu::wgsl puts it first). Constants named HDR_* and GAIN_STOPS are
// written in by develop::gpu from their Rust definitions.

const LUM = vec3<f32>(0.2126, 0.7152, 0.0722);

// The full-screen triangle every pass draws (no vertex buffer).
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
  let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
  let y = f32(i & 2u) * 2.0 - 1.0;
  return vec4<f32>(x, y, 0.0, 1.0);
}

// Luminance values between passes are kept in RGBA8 as two bytes (1/65025 steps): float colour
// targets are optional in WebGL2 and sampling them misbehaved on the Linux route's llvmpipe.
fn packL(v0: f32) -> vec4<f32> {
  let v = clamp(v0, 0.0, 1.0);
  let h = floor(v * 255.0) / 255.0;
  return vec4<f32>(h, (v - h) * 255.0, 0.0, 1.0);
}
fn unpackL(c: vec4<f32>) -> f32 { return c.r + c.g / 255.0; }

// develop::srgb_to_lin / lin_to_srgb (both extend past 1: light above SDR white).
fn lin(v: f32) -> f32 {
  if (v <= 0.04045) { return v / 12.92; }
  return pow((v + 0.055) / 1.055, 2.4);
}
fn srgb(v0: f32) -> f32 {
  let v = max(v0, 0.0);
  if (v <= 0.0031308) { return v * 12.92; }
  return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
}
fn lin3(c: vec3<f32>) -> vec3<f32> { return vec3<f32>(lin(c.r), lin(c.g), lin(c.b)); }
fn srgb3(c: vec3<f32>) -> vec3<f32> { return vec3<f32>(srgb(c.r), srgb(c.g), srgb(c.b)); }
// GLSL's mod (floored), which Rust's rem_euclid matches for a positive divisor.
fn fmod(x: f32, y: f32) -> f32 { return x - y * floor(x / y); }

// The HDR rendition on screen (ADR 0029): an SDR display colour brightened by `stops` scaled to the
// screen's headroom (`scale`), as a gain-map viewer applies a map: (SDR + o) · G − o per channel in
// linear light, back to extended sRGB (values past 1 are light above SDR white).
fn hdrOut(c: vec3<f32>, stops: f32, scale: f32) -> vec3<f32> {
  let g = exp2(stops * scale);
  return srgb3((lin3(c) + HDR_OFFSET) * g - HDR_OFFSET);
}
