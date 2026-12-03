// mist::apply: micro-diffusion on luminance, halation in the source's colour, highlight compression,
// in linear light on the developed picture (8-bit, as the Rust renderer's).
struct U {
  microSz: vec2<i32>,
  glowSz: vec2<i32>,
  outSize: vec2<f32>,
  soft: f32,
  add: f32,
  squash: f32,
  veil: f32,
  share: f32,
  // 1: onto the canvas (texel row j = output row H − 1 − j: WebGL's), 0: into a texture or WebGPU's canvas
  flip: i32,
  // 0: SDR; 1: onto the canvas as HDR (the picture's alpha holds its stops / HDR_MAX_STOPS); 2: into a
  // texture, the alpha carried through
  hdr: i32,
  hdrScale: f32,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var pic: texture_2d<f32>;
@group(0) @binding(3) var micro: texture_2d<f32>;
@group(0) @binding(4) var nr: texture_2d<f32>;
@group(0) @binding(5) var ng: texture_2d<f32>;
@group(0) @binding(6) var nb: texture_2d<f32>;
@group(0) @binding(7) var fr: texture_2d<f32>;
@group(0) @binding(8) var fg: texture_2d<f32>;
@group(0) @binding(9) var fb: texture_2d<f32>;
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  var px = pos.xy;
  if (u.flip == 1) { px.y = u.outSize.y - px.y; }
  let s = textureLoad(pic, vec2<i32>(px), 0);
  var c = lin3(s.rgb);
  let l = dot(c, LUM);
  if (l > 1e-6) {
    let mid = clamp(l * 6.0, 0.0, 1.0) * clamp((1.0 - l) * 3.0, 0.0, 1.0);
    c *= (l + (grid_micro(u.microSz, px) - l) * u.soft * mid) / l;
  }
  let near = vec3<f32>(grid_nr(u.glowSz, px), grid_ng(u.glowSz, px), grid_nb(u.glowSz, px));
  let far = vec3<f32>(grid_fr(u.glowSz, px), grid_fg(u.glowSz, px), grid_fb(u.glowSz, px));
  c += max(u.share * near + (1.0 - u.share) * far - u.veil, vec3<f32>(0.0)) * u.add;
  c /= 1.0 + u.squash * c;
  let o = clamp(srgb3(c), vec3<f32>(0.0), vec3<f32>(1.0));
  if (u.hdr == 1) { return vec4<f32>(hdrOut(o, s.a * HDR_MAX_STOPS, u.hdrScale), 1.0); }
  if (u.hdr == 2) { return vec4<f32>(o, s.a); }
  return vec4<f32>(o, 1.0);
}
