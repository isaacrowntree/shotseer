// presence's grid (develop::presence::Presence::new): the mean luminance of each cell, from the
// per-pixel luminance texture (the develop pass in mode 1).
struct U {
  gsz: vec2<i32>,  // the grid's size
  W: vec2<i32>,    // the luminance texture's
  n: i32,          // the largest cell's side in pixels + 1
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var t: texture_2d<f32>;
fn q(c: vec4<f32>) -> f32 { return unpackL(c); }
