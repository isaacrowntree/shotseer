// develop::retouch::skin_test: how much a display colour can be facial skin (reddish-orange hues,
// some saturation but not a lot, not near black).
fn skinTest(c: vec3<f32>) -> f32 {
  let mx = max(c.r, max(c.g, c.b));
  let mn = min(c.r, min(c.g, c.b));
  let d = mx - mn + 1e-9;
  var h = 0.0;
  if (mx == c.r) { h = fmod((c.g - c.b) / d, 6.0); }
  else if (mx == c.g) { h = (c.b - c.r) / d + 2.0; }
  else { h = (c.r - c.g) / d + 4.0; }
  h = h * 60.0;
  var s = 0.0;
  if (mx > 0.0) { s = (mx - mn) / (mx + 1e-9); }
  let dh = abs(fmod(h - 22.0 + 180.0, 360.0) - 180.0);
  let hue = smoothstep(0.0, 0.4, clamp(1.0 - dh / 40.0, 0.0, 1.0));
  return hue * smoothstep(0.05, 0.15, s) * (1.0 - smoothstep(0.75, 0.9, s)) * smoothstep(0.06, 0.18, mx);
}
