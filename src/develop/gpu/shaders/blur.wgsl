// presence's blur (develop::presence::blur): separable Gaussian on a grid, edges clamped.
struct U {
  dir: vec2<i32>,
  g: vec2<i32>,  // the grid's size
  sigma: f32,
  r: i32,        // the radius in cells, at most 32
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var t: texture_2d<f32>;
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  let p = vec2<i32>(pos.xy);
  var sum = 0.0;
  var ws = 0.0;
  let r = min(u.r, 32);
  for (var k = -r; k <= r; k++) {
    let w = exp(-f32(k * k) / (2.0 * u.sigma * u.sigma));
    sum += w * unpackL(textureLoad(t, clamp(p + u.dir * k, vec2<i32>(0), u.g - 1), 0));
    ws += w;
  }
  return packL(sum / ws);
}
