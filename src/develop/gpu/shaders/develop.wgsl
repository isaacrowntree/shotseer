// Output pixel centre px → the upright source (develop::geometry, then preview::turn backwards).
fn srcPos(px: vec2<f32>) -> vec2<f32> {
  // Output pixel centre -> frame coords -> centred -> un-zoom -> un-rotate -> source (as develop::geometry).
  let f = (u.crop.xy * u.fsize + px - u.fsize / 2.0) / u.k;
  var s = vec2<f32>(f.x * u.cs - f.y * u.sn, f.x * u.sn + f.y * u.cs) + u.fsize / 2.0;
  // The turned frame -> the upright source (develop::render turns the orientation: preview::turn).
  if (u.quarter == 1) { s = vec2<f32>(s.y, u.fsize.x - s.x); }
  else if (u.quarter == 2) { s = u.fsize - s; }
  else if (u.quarter == 3) { s = vec2<f32>(u.fsize.y - s.y, s.x); }
  return s;
}
// A point in an ellipse's own axes over its radii (grade::outside): its x axis turned a degrees clockwise.
fn ellD(px: vec2<f32>, e: vec4<f32>, a: f32, l: f32) -> vec2<f32> {
  var p = px - e.xy * u.outSize;
  if (a != 0.0) {
    let t = radians(a);
    let c = cos(t);
    let s = sin(t);
    p = vec2<f32>(p.x * c + p.y * s, -p.x * s + p.y * c);
  }
  return p / (e.zw * l);
}
// develop::matte: (person, surroundings' darkness, brightness) at output pixel px, through the crop,
// straighten and turns (matte::Placed::all; matte::Matte::person's smoothstep).
fn matteAt(px: vec2<f32>) -> vec3<f32> {
  let m = textureSampleLevel(matteTex, samp, srcPos(px) / u.size, 0.0).rgb;
  return vec3<f32>(smoothstep(0.3, 0.7, m.x), m.y, m.z);
}
// matte::ease: the share of the falloff left where the surroundings are lit (EASE = 0.25).
fn easeAt(px: vec2<f32>) -> f32 {
  if (u.people == 1) { return 0.25 + 0.75 * matteAt(px).y; }
  return 1.0;
}
// matte::pop_hold: Pop held back on the outline's band where the surroundings are lit.
fn popHold(px: vec2<f32>) -> f32 {
  if (u.people != 1) { return 1.0; }
  let m = matteAt(px);
  return 1.0 - 4.0 * m.x * (1.0 - m.x) * (1.0 - m.y);
}
// matte::tame: how far (EV) a lifted person is darkened for being bright already (0: the whole lift).
fn tame(m: vec3<f32>) -> f32 {
  if (u.maskEv <= 0.0 || m.z <= 0.0) { return 0.0; }
  return clamp(m.z * 8.0 - 8.0 + log2(u.gain) - log2(max(u.knee, 1e-3)), 0.0, u.maskEv);
}
// grade::outside over the mask's ellipses: 0 on a subject, 1 outside them all.
fn ellW(px: vec2<f32>) -> f32 {
  let l = max(u.outSize.x, u.outSize.y);
  var m = 1.0;
  for (var i = 0; i < min(u.nEll, 8); i++) {
    let d = ellD(px, u.ell[i], u.ellx[i].y, l);
    let r = length(d);
    let f = u.ellx[i].x;
    var t = 0.0;
    if (f > 0.0) { t = clamp((r - 1.0) / f + 1.0, 0.0, 1.0); } else if (r > 1.0) { t = 1.0; }
    m = min(m, t * t * (3.0 - 2.0 * t));
  }
  return m;
}
// grade::Mask::weight: the falloff's share, 0 on a subject (an ellipse, a lifted person).
fn maskW(px: vec2<f32>) -> f32 {
  let m = ellW(px);
  if (u.people == 1) { return m * (1.0 - matteAt(px).x); }
  return m;
}
// grade::Mask::darkening: the falloff, and where the lift is what is taken back for the people being bright.
fn darkening(px: vec2<f32>) -> f32 {
  let w = maskW(px);
  let d = u.maskEv * easeAt(px) * w;
  if (u.people != 1) { return d; }
  return d + (1.0 - w) * tame(matteAt(px));
}
// grade::band
fn band(h: f32, c: f32, w: f32) -> f32 {
  let d = abs(fmod(h - c + 180.0, 360.0) - 180.0);
  return clamp(1.0 - d / w, 0.0, 1.0);
}
// The HSV hue (degrees) and saturation of a display colour (grade::skin_weight, grade::hsv_adjust).
fn hueSat(c: vec3<f32>) -> vec2<f32> {
  let mx = max(c.r, max(c.g, c.b));
  let mn = min(c.r, min(c.g, c.b));
  let d = mx - mn + 1e-9;
  var h = 0.0;
  if (mx == c.r) { h = fmod((c.g - c.b) / d, 6.0); }
  else if (mx == c.g) { h = (c.b - c.r) / d + 2.0; }
  else { h = (c.r - c.g) / d + 4.0; }
  var s = 0.0;
  if (mx > 0.0) { s = (mx - mn) / (mx + 1e-9); }
  return vec2<f32>(h * 60.0, s);
}
// develop::grade::hsv_adjust: purple saturation/value and skin value, the hue held.
fn hsvAdjust(c: vec3<f32>) -> vec3<f32> {
  let mx = max(c.r, max(c.g, c.b));
  let hs = hueSat(c);
  let h = hs.x;
  let s = hs.y;
  let purple = max(band(h, 275.0, 40.0), band(h, 310.0, 35.0));
  let skin = band(h, 25.0, 25.0) * clamp((s - 0.12) / 0.2, 0.0, 1.0);
  let s2 = clamp(s * (1.0 + u.psat * purple), 0.0, 1.0);
  let v2 = clamp(mx * (1.0 + u.plum * purple) * (1.0 + u.slum * skin), 0.0, 1.0);
  let vs = mx * s;
  if (vs <= 1e-9) { return vec3<f32>(v2); }
  return v2 - (v2 * s2 / vs) * (mx - c);
}
// develop::grade::skin_tone: skin saturation and hue (grade::skin_tone_weight), the value kept.
// develop::grade::skin_locus: 1 from −4 to +14 across skin's line in BT.601 YCbCr, 0 past −7.5 or +20.
fn skinLocus(c: vec3<f32>) -> f32 {
  let k = c * 255.0;
  let cb = 128.0 - 0.168736 * k.r - 0.331264 * k.g + 0.5 * k.b;
  let cr = 128.0 + 0.5 * k.r - 0.418688 * k.g - 0.081312 * k.b;
  let across = (cb - 112.0 + cr - 149.0) / 1.4142135;
  if (across >= 0.0) { return clamp((20.0 - across) / 6.0, 0.0, 1.0); }
  return clamp((7.5 + across) / 3.5, 0.0, 1.0);
}
// On the people the matte outlines, evenly over each (skinP), else by colour on skin's locus
// (grade::Grade::display).
fn skinTone(c: vec3<f32>, px: vec2<f32>) -> vec3<f32> {
  var on = 0.0;
  if (u.skinP == 1) { on = matteAt(px).x; } else { on = skinLocus(c); }
  if (on <= 0.0) { return c; }
  let mx = max(c.r, max(c.g, c.b));
  let hs = hueSat(c);
  let w = band(hs.x, 18.0, 30.0) * clamp((hs.y - 0.2) / 0.2, 0.0, 1.0) * clamp((mx - 0.15) / 0.2, 0.0, 1.0) * on;
  if (w <= 0.0) { return c; }
  let s2 = clamp(hs.y * (1.0 + u.ssat * w), 0.0, 1.0);
  let h2 = fmod(hs.x + u.shue * 15.0 * w, 360.0) / 60.0;
  let ch = mx * s2;
  let x = ch * (1.0 - abs(fmod(h2, 2.0) - 1.0));
  let m = mx - ch;
  let i = i32(floor(h2)) % 6;
  var o = vec3<f32>(ch, 0.0, x);
  if (i == 0) { o = vec3<f32>(ch, x, 0.0); }
  else if (i == 1) { o = vec3<f32>(x, ch, 0.0); }
  else if (i == 2) { o = vec3<f32>(0.0, ch, x); }
  else if (i == 3) { o = vec3<f32>(0.0, x, ch); }
  else if (i == 4) { o = vec3<f32>(x, 0.0, ch); }
  return o + m;
}
// Everything up to contrast (display space; develop::tone_hdr's base_g) from the source's linear light
// after the lens, exposure and white balance, at output pixel centre px. `room` 1 is the SDR rendition;
// HDR_ROOM the HDR one (grade::Grade::linear_in's roll-off eases into it; highlights and shadows act
// on luminance up to white and the light over it moves with white).
fn toneFrom(l0: vec3<f32>, px: vec2<f32>, room: f32) -> vec3<f32> {
  var l3 = l0;
  if (u.grade == 1) {
    if (u.nEll > 0) { l3 *= exp2(-darkening(px)); }
    if (u.blacks != 0.0) { l3 *= 1.0 + u.blacks * clamp(1.0 - (l3.r + l3.g + l3.b) / 3.0 / u.floorL, 0.0, 1.0); }
    if (u.rolloff != 0.0) {
      let knee = u.knee * room;
      let kk = u.rolloff * 3.0 / ((1.0 - u.knee) * room);
      let ov = max(l3 - knee, vec3<f32>(0.0));
      l3 = mix(l3, knee + ov / (1.0 + kk * ov), step(vec3<f32>(knee), l3));
    }
  }
  // Tone (as develop::tone).
  var l = max(dot(l3, LUM), 1e-6);
  if (room > 1.0) { l = min(l, 1.0); }
  let ld = srgb(l);
  let ws = pow(clamp(1.0 - ld / 0.5, 0.0, 1.0), 2.0);
  let wh = pow(clamp((ld - 0.5) / 0.5, 0.0, 1.0), 2.0);
  let ld2 = clamp(ld + u.sh * u.toneK * ws + u.hi * u.toneK * wh, 0.0, 1.0);
  l3 *= lin(ld2) / l;
  let c = srgb3(l3);
  return (c - 0.5) * (1.0 + u.con) + 0.5;
}
fn lumaOf(c: vec3<f32>) -> f32 { return clamp(dot(c, LUM), 0.0, 1.0); }
// grade::Mask::face_weight: 0 inside a face keep-out (feathered), 1 clear of them all.
fn faceW(px: vec2<f32>) -> f32 {
  let l = max(u.outSize.x, u.outSize.y);
  var m = 1.0;
  for (var i = 0; i < min(u.nFace, 8); i++) {
    let d = ellD(px, u.face[i], u.facex[i].y, l);
    let r = length(d);
    let f = u.facex[i].x;
    var t = 0.0;
    if (f > 0.0) { t = clamp((r - 1.0) / f + 1.0, 0.0, 1.0); } else if (r > 1.0) { t = 1.0; }
    m = min(m, t * t * (3.0 - 2.0 * t));
  }
  return m;
}
// grade::skin_weight: (skin, HSV saturation).
fn skinW(c: vec3<f32>) -> vec2<f32> {
  let hs = hueSat(c);
  return vec2<f32>(band(hs.x, 25.0, 25.0) * clamp((hs.y - 0.12) / 0.2, 0.0, 1.0), hs.y);
}
// presence::Presence::not_face: Pop never reaches faces or skin.
fn notFaceW(c: vec3<f32>, px: vec2<f32>) -> f32 {
  var f = 1.0;
  if (u.nFace > 0) { f = faceW(px); }
  if (f <= 0.0) { return 0.0; }
  let k = skinW(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)));
  return f * (1.0 - smoothstep(0.05, 0.3, k.x));
}
// presence::Presence::hair: long hair for Sheen, never faces, skin or saturated colour.
fn hairW(c: vec3<f32>, px: vec2<f32>) -> f32 {
  var f = 1.0;
  if (u.nFace > 0) { f = faceW(px); }
  if (f <= 0.0) { return 0.0; }
  let k = skinW(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)));
  return f * (1.0 - smoothstep(0.05, 0.3, k.x)) * (1.0 - smoothstep(0.5, 0.8, k.y));
}
// presence::Presence::apply: Pop and Sheen on luminance, every channel scaled by one factor.
fn presence(c: vec3<f32>, px: vec2<f32>) -> vec3<f32> {
  var inside = 1.0;
  if (u.nEll > 0) { inside = 1.0 - maskW(px); }
  if (inside <= 0.0) { return c; }
  let l = lumaOf(c);
  if (l <= 1e-4) { return c; }
  var l2 = l;
  if (u.popA != 0.0) {
    let d = l - grid_popTex(u.popSz, px);
    l2 += u.popA * u.popGain * inside * popHold(px) * notFaceW(c, px) * 4.0 * l * (1.0 - l) * (d / (1.0 + abs(d) / u.halo));
  }
  if (u.sheenA != 0.0) {
    let hair = hairW(c, px);
    if (hair > 0.0) {
      let b = grid_sheenTex(u.sheenSz, px);
      let d = l - b;
      let up = smoothstep(0.0, 0.02, d);
      let bnd = smoothstep(0.01, 0.04, l) * (1.0 - smoothstep(0.18, 0.3, l));
      // presence::BACKDROP: only hair against a dark backdrop (the Pop grid, built whenever Sheen is on).
      let backdrop = 1.0 - smoothstep(0.05, 0.12, grid_popTex(u.popSz, px));
      let w = u.sheenA * inside * hair * up * backdrop;
      let dark = 1.0 - smoothstep(0.1, 0.5, b);
      l2 = l2 * exp2(u.sheenLift * w * bnd) + u.sheenGain * w * dark * (d / (1.0 + abs(d) / u.halo));
    }
  }
  var kf = clamp(l2, 0.0, 1.0) / l;
  let mx = max(c.r, max(c.g, c.b));
  if (kf > 1.0 && mx > 0.0) { kf = min(kf, max(1.0 / mx, 1.0)); }
  return c * kf;
}
// The HDR rendition's gain over the SDR one at a pixel, in stops with the edit's HDR amount
// (develop::tone_hdr's per-pixel gain, then develop::hdr_gain): the same edit on the source brightened
// by its gain plane (rawdev::gain_of), its roll-off in HDR_ROOM, against the SDR base clipped at white.
fn hdrStops(px: vec2<f32>, s: vec2<f32>, l3: vec3<f32>, sdr: vec3<f32>) -> f32 {
  let code = planeAt(s);
  let over = any(sdr > vec3<f32>(1.0));
  let rolls = u.grade == 1 && u.rolloff != 0.0;
  if (code <= 0.0 && !over && !rolls) { return 0.0; }
  let ys = dot(lin3(clamp(sdr, vec3<f32>(0.0), vec3<f32>(1.0))), LUM);
  let h = toneFrom(l3 * exp2(code / 255.0 * GAIN_STOPS), px, HDR_ROOM);
  let yh = dot(lin3(max(h, vec3<f32>(0.0))), LUM);
  let g = max((yh + HDR_OFFSET) / (ys + HDR_OFFSET), 1.0);
  return clamp(log2(g) * u.hdrW, 0.0, HDR_MAX_STOPS);
}
// develop::vignette::Vignette::apply (craft-develop's Highlight Priority vignette): a gain on the display
// values by the superellipse mask, bright areas let through a darkening by its Highlights.
fn vignette(c: vec3<f32>, px: vec2<f32>) -> vec3<f32> {
  let d = max(abs((px - u.vigShape.xy) / u.vigShape.zw), vec2<f32>(1e-6));
  let pw = u.vig.z;
  let r = pow(pow(d.x, pw) + pow(d.y, pw), 1.0 / pw);
  let m = smoothstep(u.vigEdges.x, u.vigEdges.y, r);
  if (m <= 0.0) { return c; }
  let amt = u.vig.x;
  var k = exp2(amt * 2.0 * m);
  if (amt < 0.0 && u.vig.y > 0.0) {
    k = k + (1.0 - k) * smoothstep(0.6, 1.0, clamp(dot(c, LUM), 0.0, 1.0)) * u.vig.y;
  }
  return clamp(c * k, vec3<f32>(0.0), vec3<f32>(1.0));
}
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
  if (u.mode == 2) {
    // skin::Placed::at: the map at the upright source point under this output pixel.
    return vec4<f32>(textureSampleLevel(skinTex, samp, srcPos(pos.xy) / u.size, 0.0).rg, 0.0, 1.0);
  }
  if (u.mode == 1) {
    // The luminance presence works on, one output pixel per texel (texel row j = output row j from the top).
    return packL(lumaOf(toneFrom(lensSample(srcPos(pos.xy)) * u.gain * u.wb, pos.xy, 1.0)));
  }
  var px = pos.xy;
  if (u.flip == 1) { px.y = u.outSize.y - px.y; }
  let s = srcPos(px);
  if (u.viz == 1) { return vec4<f32>(vizView(s), 1.0); }
  // Dust (inside srcAt), then the lens, in linear light: as develop::render.
  let l3 = lensSample(s) * u.gain * u.wb;
  let base = toneFrom(l3, px, 1.0);
  var c = base;
  if (u.popA != 0.0 || u.sheenA != 0.0) { c = presence(c, px); }
  if (u.grade == 1 && (u.psat != 0.0 || u.plum != 0.0 || u.slum != 0.0)) { c = hsvAdjust(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0))); }
  if (u.grade == 1 && (u.ssat != 0.0 || u.shue != 0.0)) { c = skinTone(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), px); }
  // Vibrance boosts muted colours more; saturation boosts all.
  let y = dot(c, LUM);
  let mx = max(c.r, max(c.g, c.b));
  let mn = min(c.r, min(c.g, c.b));
  var sNow = 0.0;
  if (mx > 0.0) { sNow = (mx - mn) / mx; }
  let amt = 1.0 + u.sat + u.vib * (1.0 - sNow);
  var o = clamp(y + (c - y) * amt, vec3<f32>(0.0), vec3<f32>(1.0));
  if (u.vig.x != 0.0) { o = vignette(o, px); }
  if (u.hdr == 0) { return vec4<f32>(o, 1.0); }
  let stops = hdrStops(px, s, l3, base);
  if (u.hdr == 2) { return vec4<f32>(o, stops / HDR_MAX_STOPS); }
  return vec4<f32>(hdrOut(o, stops, u.hdrScale), 1.0);
}
