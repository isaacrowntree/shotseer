// halation::apply: CineStill's red fringe around what halates, less the source's own core, in linear
// light on the picture after Mist (8-bit, as the Rust renderer's).
struct U {
  halSz: vec2<i32>,
  outSize: vec2<f32>,
  tint: vec3<f32>,  // the tint × k
  knee: f32,
  share: f32,
  core: f32,
  flip: i32,
  hdr: i32,         // as mist.wgsl's
  hdrScale: f32,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var pic: texture_2d<f32>;
@group(0) @binding(3) var hnear: texture_2d<f32>;
@group(0) @binding(4) var hfar: texture_2d<f32>;
// halation::hot
fn hot(l: vec3<f32>) -> f32 {
  let k = clamp((max(dot(l, LUM), 0.8 * max(l.r, max(l.g, l.b))) - u.knee) / (1.0 - u.knee), 0.0, 1.0);
  return k * k;
}
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  var px = pos.xy;
  if (u.flip == 1) { px.y = u.outSize.y - px.y; }
  let s = textureLoad(pic, vec2<i32>(px), 0);
  var c = lin3(s.rgb);
  let fringe = max(u.share * grid_hnear(u.halSz, px) + (1.0 - u.share) * grid_hfar(u.halSz, px) - u.core * hot(c), 0.0);
  c += fringe * u.tint;
  let o = clamp(srgb3(c), vec3<f32>(0.0), vec3<f32>(1.0));
  if (u.hdr == 1) { return vec4<f32>(hdrOut(o, s.a * HDR_MAX_STOPS, u.hdrScale), 1.0); }
  if (u.hdr == 2) { return vec4<f32>(o, s.a); }
  return vec4<f32>(o, 1.0);
}
