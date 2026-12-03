// mist's grids (develop::mist::Grid::new): the mean over each cell of the developed picture's linear
// luminance (what 0) or one channel of what blooms (mist::hot; what 1-3: red, green, blue).
struct U {
  gsz: vec2<i32>,
  W: vec2<i32>,
  n: i32,
  what: i32,
  knee: f32,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var t: texture_2d<f32>;
fn q(c: vec4<f32>) -> f32 {
  let l = lin3(c.rgb);
  if (u.what == 0) { return dot(l, LUM); }
  // mist::hot: the whole pixel, by how far its brightest channel is above the knee (colour kept).
  let w = pow(clamp((max(l.r, max(l.g, l.b)) - u.knee) / (1.0 - u.knee), 0.0, 1.0), 1.5);
  if (u.what == 1) { return w * l.r; }
  if (u.what == 2) { return w * l.g; }
  return w * l.b;
}
