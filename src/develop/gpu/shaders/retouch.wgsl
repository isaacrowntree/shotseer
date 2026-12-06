// develop::retouch::apply: the wrinkle band between the normalised fine and coarse blurs over the facial
// skin taken back (creases by `fill`, ridges by `flatten`, large differences held by the coring), every
// channel scaled by one factor, on the developed picture (8-bit, as the Rust renderer's).
struct U {
  fineSz: vec2<i32>,
  coarseSz: vec2<i32>,
  outSize: vec2<f32>,
  amount: f32,
  eyes: f32,
  fill: f32,
  flatten: f32,
  core: f32,
  flip: i32,
  hdr: i32,         // as mist.wgsl's
  hdrScale: f32,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var pic: texture_2d<f32>;
@group(0) @binding(3) var geo: texture_2d<f32>;
@group(0) @binding(4) var fa: texture_2d<f32>;
@group(0) @binding(5) var fm: texture_2d<f32>;
@group(0) @binding(6) var ca: texture_2d<f32>;
@group(0) @binding(7) var cm: texture_2d<f32>;
// retouch::Grid::at: blur(l·m) / blur(m), or l where the skin's weight is next to nothing.
fn normB(a: f32, m: f32, l: f32) -> f32 {
  if (m > 1e-3) { return a / m; }
  return l;
}
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  var px = pos.xy;
  if (u.flip == 1) { px.y = u.outSize.y - px.y; }
  let ip = vec2<i32>(px);
  let s = textureLoad(pic, ip, 0);
  var c = s.rgb;
  let g = textureLoad(geo, ip, 0);
  let w = g.r * skinTest(c);
  let l = dot(c, LUM);
  if (w > 0.0 && l > 1e-4) {
    let bf = normB(grid_fa(u.fineSz, px), grid_fm(u.fineSz, px), l);
    let bc = normB(grid_ca(u.coarseSz, px), grid_cm(u.coarseSz, px), l);
    // retouch::retouched
    let d = bf - bc;
    var k = u.flatten;
    if (d < 0.0) { k = u.fill; }
    let q = d / u.core;
    let core = 1.0 / (1.0 + q * q);
    let amt = min(u.amount + u.eyes * g.g, 1.0) * w;
    let l2 = max(l - amt * k * core * d, 0.0);
    var f = l2 / l;
    let mx = max(c.r, max(c.g, c.b));
    if (f > 1.0 && mx > 0.0) { f = min(f, max(1.0 / mx, 1.0)); }
    c = c * f;
  }
  let o = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
  if (u.hdr == 1) { return vec4<f32>(hdrOut(o, s.a * HDR_MAX_STOPS, u.hdrScale), 1.0); }
  if (u.hdr == 2) { return vec4<f32>(o, s.a); }
  return vec4<f32>(o, 1.0);
}
