// presence::Level::sample (and mist's, halation's grids): bilinear on grid TEX (size g) at output pixel
// centre px, edges clamped. One copy per grid texture (develop::gpu::grid_fn names it grid_TEX).
fn grid_TEX(g: vec2<i32>, px: vec2<f32>) -> f32 {
  let gm = g - vec2<i32>(1);
  let gu = px * vec2<f32>(g) / u.outSize - 0.5;
  let gfl = floor(gu);
  let gf = gu - gfl;
  let gi = vec2<i32>(gfl);
  let a = unpackL(textureLoad(TEX, clamp(gi, vec2<i32>(0), gm), 0));
  let b = unpackL(textureLoad(TEX, clamp(gi + vec2<i32>(1, 0), vec2<i32>(0), gm), 0));
  let c = unpackL(textureLoad(TEX, clamp(gi + vec2<i32>(0, 1), vec2<i32>(0), gm), 0));
  let d = unpackL(textureLoad(TEX, clamp(gi + vec2<i32>(1, 1), vec2<i32>(0), gm), 0));
  let top = a + (b - a) * gf.x;
  let bot = c + (d - c) * gf.x;
  return top + (bot - top) * gf.y;
}
