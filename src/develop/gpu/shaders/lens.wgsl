// Lens correction (lens::correct, ADR 0016): Rust builds the table (`commands.lensCorrection`), the
// shader only looks it up. Three reads (one per colour, for lateral CA) and one table lookup per pixel,
// in linear light, after dust and before straighten and crop.

// The source as the sensor saw it, dust taken out.
fn srcAt(p: vec2<f32>) -> vec3<f32> { return spots(srcTex(p), p); }
// The table at source position s: (m_r, m_g, m_b, gain), radius over the farthest corner.
fn lensAt(s: vec2<f32>) -> vec4<f32> {
  let ctr = u.lensC * u.size;
  let t = clamp(length(s - ctr) / length(max(ctr, u.size - ctr)), 0.0, 1.0) * 63.0;
  let i = min(i32(t), 62);
  return mix(u.lens[i], u.lens[i + 1], t - f32(i));
}
// The linear RGB the rest of the develop pass works on, for source position s.
fn lensSample(s: vec2<f32>) -> vec3<f32> {
  if (u.lensOn == 0) { return lin3(srcAt(s)); }
  let ctr = u.lensC * u.size;
  let off = s - ctr;
  let m = lensAt(s);
  let c = vec3<f32>(srcAt(ctr + off * m.r).r, srcAt(ctr + off * m.g).g, srcAt(ctr + off * m.b).b);
  return clamp(lin3(c) * m.a, vec3<f32>(0.0), vec3<f32>(1.0));
}
// The HDR gain plane's code (0…255) at source position s: the plane goes through the lens as a ratio
// layer (preview::Layer::Ratio: read where green is, never brightened, no dust).
fn planeAt(s: vec2<f32>) -> f32 {
  var p = s;
  if (u.lensOn != 0) {
    let ctr = u.lensC * u.size;
    p = ctr + (s - ctr) * lensAt(s).g;
  }
  return textureSampleLevel(gainTex, samp, p / u.size, 0.0).r * 255.0;
}
