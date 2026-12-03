// The develop view's geometry helpers (no maths of the render itself: that is the WGSL in
// src/develop/gpu, and its uniforms in ./uniforms.ts): the crop as develop::clamp_crop, the fill scale,
// EXIF orientations turned by quarter turns, face keep-outs mapped into the output.

/** The crop clamped inside the frame, as develop::clamp_crop: x, y in 0..1, w, h > 0, x + w <= 1,
 *  y + h <= 1; anything not a finite number, or nothing left, means no crop. */
export function clampCrop(c: readonly number[] | null | undefined): [number, number, number, number] | null {
  if (!c || c.length !== 4 || c.some((v) => !Number.isFinite(v))) return null;
  const x = Math.min(Math.max(c[0], 0), 1), y = Math.min(Math.max(c[1], 0), 1);
  const w = Math.min(c[2], 1 - x), h = Math.min(c[3], 1 - y);
  return w > 0 && h > 0 ? [x, y, w, h] : null;
}

/** Scale that makes a W×H image rotated by `deg` still fill a W×H frame (develop::fill_scale). */
export function fillScale(w: number, h: number, deg: number) {
  const t = (Math.abs(deg) * Math.PI) / 180, c = Math.cos(t), s = Math.sin(t);
  return Math.max((w * c + h * s) / w, (w * s + h * c) / h);
}

/** The EXIF orientation that shows a photo stored with orientation `o` turned `quarter` quarters clockwise
 *  (as `preview::turn` in Rust): a rotation (clockwise quarters) then an optional horizontal flip. */
export function turn(o: number, quarter: number): number {
  const codes: [number, boolean][] = [[0, false], [0, true], [2, false], [2, true], [1, true], [1, false], [3, true], [3, false]];
  const [r, f] = codes[Math.min(Math.max(o || 1, 1), 8) - 1];
  const q = ((quarter % 4) + 4) % 4;
  const r2 = f ? (r + 4 - q) % 4 : (r + q) % 4;
  return codes.findIndex(([a, b]) => a === r2 && b === f) + 1;
}

export type Ell = { cx: number; cy: number; rx: number; ry: number; feather?: number; angle?: number };

/** grade::wrap_deg: an angle in degrees as −180…180. */
export function wrapDeg(a: number) {
  if (!Number.isFinite(a)) return 0;
  const w = ((((a + 180) % 360) + 360) % 360) - 180;
  return w === -180 ? 180 : w;
}

/** develop::keepout::to_output: a face keep-out kept in the upright photo (`Mask.keepouts`) into the
 *  output of an edit turned `quarter` quarters, straightened `angle`° and cropped `crop`, for a photo of
 *  upright `aspect` (width / height). */
export function keepoutToOutput(k: Ell, quarter: number, angle: number, crop: readonly number[] | null | undefined, aspect: number): Ell {
  const q = ((quarter % 4) + 4) % 4;
  let t = { ...k };
  for (let i = 0; i < q; i++) t = { ...t, cx: 1 - t.cy, cy: t.cx, rx: t.ry, ry: t.rx };
  const w = Math.max(q % 2 ? 1 / Math.max(aspect, 1e-3) : aspect, 1e-3), h = 1;
  const kk = fillScale(w, h, angle);
  const [cx, cy, cw, ch] = clampCrop(crop) || [0, 0, 1, 1];
  const a = (-angle * Math.PI) / 180, sn = Math.sin(a), cs = Math.cos(a);
  const dx = t.cx * w - w / 2, dy = t.cy * h - h / 2;
  const fx = (dx * cs + dy * sn) * kk, fy = (-dx * sn + dy * cs) * kk;
  const share = Math.max(cw * w, ch * h) / Math.max(w, h), sc = kk / Math.max(share, 1e-6);
  return { cx: (fx + w / 2 - cx * w) / (cw * w), cy: (fy + h / 2 - cy * h) / (ch * h), rx: t.rx * sc, ry: t.ry * sc, feather: t.feather ?? 0.6, angle: wrapDeg((t.angle ?? 0) + angle) };
}

/** develop::keepout::in_output: the mask's old output-frame keep-outs, then its upright ones mapped
 *  (those that can reach the output), at most 8. */
export function keepoutsInOutput(m: { faces?: Ell[]; keepouts?: Ell[] }, quarter: number, angle: number, crop: readonly number[] | null | undefined, aspect: number): Ell[] {
  const mapped = (m.keepouts ?? [])
    .map((k) => keepoutToOutput(k, quarter, angle, crop, aspect))
    .filter((k) => { const r = Math.max(k.rx, k.ry) * (1 + (k.feather ?? 0.6)) * 2; return k.cx > -r && k.cx < 1 + r && k.cy > -r && k.cy < 1 + r; });
  return [...(m.faces ?? []), ...mapped].slice(0, 8);
}
