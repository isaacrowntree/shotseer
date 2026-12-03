// The mean over one grid cell of `q(texel)` (presence::Presence::new, mist::Grid::new): the cell holds
// the pixels x with x · gsz / W == cell (integers). The loops share a bound (u.n, at most 96).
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
      if (p.x < b.x && p.y < b.y) { sum += q(textureLoad(t, p, 0)); }
    }
  }
  return packL(sum / f32(max((b.x - a.x) * (b.y - a.y), 1)));
}
