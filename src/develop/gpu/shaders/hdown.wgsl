// halation's grid (develop::halation::apply's Grid): the mean over each cell of what halates
// (halation::hot) in the picture after Mist.
struct U {
  gsz: vec2<i32>,
  W: vec2<i32>,
  n: i32,
  knee: f32,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var t: texture_2d<f32>;
// halation::hot
fn hot(l: vec3<f32>) -> f32 {
  let k = clamp((max(dot(l, LUM), 0.8 * max(l.r, max(l.g, l.b))) - u.knee) / (1.0 - u.knee), 0.0, 1.0);
  return k * k;
}
fn q(c: vec4<f32>) -> f32 { return hot(lin3(c.rgb)); }
