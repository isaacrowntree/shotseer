// The Face retouch's grids (develop::retouch::Grid::new): the mean over each cell of the facial skin's
// weight m (the skin map placed in this output, `geo`'s red, × skinTest of the pixel) times the
// luminance (what 0) or of m alone (what 1), from the developed picture.
struct U {
  gsz: vec2<i32>,
  W: vec2<i32>,
  n: i32,
  what: i32,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(2) var t: texture_2d<f32>;
@group(0) @binding(3) var geo: texture_2d<f32>;
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  let cell = vec2<i32>(pos.xy);
  let a = (cell * u.W + u.gsz - 1) / u.gsz;
  let b = ((cell + 1) * u.W + u.gsz - 1) / u.gsz;
  var sum = 0.0;
  let n = min(u.n, 96);
  for (var yy = 0; yy < n; yy++) {
    for (var xx = 0; xx < n; xx++) {
      let p = a + vec2<i32>(xx, yy);
      if (p.x < b.x && p.y < b.y) {
        let c = textureLoad(t, p, 0).rgb;
        let m = textureLoad(geo, p, 0).r * skinTest(c);
        if (u.what == 0) { sum += dot(c, LUM) * m; } else { sum += m; }
      }
    }
  }
  return packL(sum / f32(max((b.x - a.x) * (b.y - a.y), 1)));
}
