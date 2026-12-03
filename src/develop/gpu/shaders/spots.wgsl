// Dust spots (dust::remove::apply, before the lens): the same maths as src/dust/remove.rs (`place`,
// `correct`). Spots are placed on the upright source by lib/gpu/spots.ts `spotTexels` (pinned to Rust's
// values by scripts/gldust-check.mjs), 4 texels each: (cx, cy, r, a), (hard, rc, reach, 0),
// (offX, offY, gradX, gradY), (gainR, gainG, gainB, 0).

// The source's display colour at source pixel position p (pixel centres at +0.5).
fn srcTex(p: vec2<f32>) -> vec3<f32> { return textureSampleLevel(src, samp, p / u.size, 0.0).rgb; }
fn prof(rho: f32, hard: f32) -> f32 { return exp(-0.6931472 * pow(rho, 2.0 * hard)); }
fn spots(c: vec3<f32>, s: vec2<f32>) -> vec3<f32> {
  if (u.nSpots == 0) { return c; }
  let l = lin3(c);
  var f = 1.0;
  for (var i = 0; i < u.nSpots; i++) {
    let a = textureLoad(spotTex, vec2<i32>(0, i), 0);
    let b = textureLoad(spotTex, vec2<i32>(1, i), 0);
    let rho = distance(s, a.xy) / a.z;
    if (rho < b.y) { f *= exp(a.w * prof(rho, b.x)); }
  }
  var o = l * f;
  for (var i = 0; i < u.nSpots; i++) {
    let a = textureLoad(spotTex, vec2<i32>(0, i), 0);
    let b = textureLoad(spotTex, vec2<i32>(1, i), 0);
    if (b.z <= 0.0) { continue; }
    let d = s - a.xy;
    let rho = length(d) / a.z;
    if (rho >= 1.5 * b.z) { continue; }
    let g = textureLoad(spotTex, vec2<i32>(2, i), 0);
    let k = textureLoad(spotTex, vec2<i32>(3, i), 0);
    let m = 1.0 - smoothstep(b.z, 1.5 * b.z, rho);
    let near = lin3(srcTex(s + g.xy));
    let slope = dot(g.zw, d) / a.z;
    o = mix(o, near * exp(k.rgb + slope), m);
  }
  return srgb3(o);
}
// "Visualize spots": the dust-corrected source as a high-contrast ratio to its surroundings (a dip
// of 3 % shows clearly), with rings round the day's specks (yellow: confirmed in this photo, cyan:
// predicted from the day's map).
fn vizView(s: vec2<f32>) -> vec3<f32> {
  let l = dot(lin3(spots(srcTex(s), s)), LUM);
  let rad = max(u.size.x, u.size.y) * 0.006;
  var m = 0.0;
  for (var i = 0; i < 16; i++) {
    let t = f32(i) * 0.3926991;
    let rr = rad * (1.0 + f32(i % 2));
    m += dot(lin3(srcTex(s + rr * vec2<f32>(cos(t), sin(t)))), LUM);
  }
  let v = clamp(0.5 + 8.0 * log(max(l, 1e-4) / max(m / 16.0, 1e-4)), 0.0, 1.0);
  var g = vec3<f32>(v);
  let px = max(1.0, max(u.size.x, u.size.y) / 1600.0);
  for (var i = 0; i < u.nMarks; i++) {
    let k = u.marks[i];
    if (abs(distance(s, k.xy) - (2.0 * k.z + 4.0 * px)) < px) {
      g = select(vec3<f32>(0.2, 0.85, 1.0), vec3<f32>(1.0, 0.85, 0.1), k.w > 0.5);
    }
  }
  return g;
}
