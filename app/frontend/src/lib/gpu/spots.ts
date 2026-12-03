// Dust spots in the GPU preview: where they go on the upright source (the shader's maths is
// src/develop/gpu/shaders/spots.wgsl, as src/dust/remove.rs `place`, `correct` renders exports).
// Spots are stored in sensor coordinates; the preview's image is upright. scripts/gldust-check.mjs pins
// placement to Rust's values and scripts/glparity.mjs renders edits through both renderers and compares
// (see docs/research/dust/README.md).
import type { Spot_Serialize as Spot } from "../bindings";
import { fillScale } from "./geometry";

export const MAX_SPOTS = 256;

/** Sensor fractions → the upright photo's fractions (dust::to_upright). */
export function toUpright(x: number, y: number, o: number): [number, number] {
  switch (o) {
    case 2: return [1 - x, y];
    case 3: return [1 - x, 1 - y];
    case 4: return [x, 1 - y];
    case 5: return [y, x];
    case 6: return [1 - y, x];
    case 7: return [1 - y, 1 - x];
    case 8: return [y, 1 - x];
    default: return [x, y];
  }
}

/** Upright fractions → sensor fractions (toUpright backwards). */
export function fromUpright(ux: number, uy: number, o: number): [number, number] {
  switch (o) {
    case 2: return [1 - ux, uy];
    case 3: return [1 - ux, 1 - uy];
    case 4: return [ux, 1 - uy];
    case 5: return [uy, ux];
    case 6: return [uy, 1 - ux];
    case 7: return [1 - uy, 1 - ux];
    case 8: return [1 - uy, ux];
    default: return [ux, uy];
  }
}

/** A sensor vector → the upright one (dust::remove::vec_upright). */
export function vecUpright(x: number, y: number, o: number): [number, number] {
  switch (o) {
    case 2: return [-x, y];
    case 3: return [-x, -y];
    case 4: return [x, -y];
    case 5: return [y, x];
    case 6: return [-y, x];
    case 7: return [-y, -x];
    case 8: return [y, -x];
    default: return [x, y];
  }
}

const f32 = Math.fround;
const clamp = (v: number, lo: number, hi: number, d: number) => (Number.isFinite(v) ? Math.min(Math.max(v, lo), hi) : d);

/** Radii within which a·P(ρ) ≥ 1e-3 (dust::remove::cutoff). */
export function cutoff(a: number, hard: number) {
  const t = Math.log(1000 * a);
  return t <= 0 ? 0 : (t / Math.LN2) ** (1 / (2 * hard));
}

/** The spots placed on a w×h upright image (px, pixel centres at i + 0.5), packed as 4 RGBA texels
 *  each: (cx, cy, r, a), (hard, rc, reach, 0), (offX, offY, gradX, gradY), (gainR, gainG, gainB, 0).
 *  Sanitised as Spot::sanitize does. */
export function spotTexels(spots: readonly Spot[], w: number, h: number, orientation: number) {
  const out: number[] = [];
  const long = Math.max(w, h);
  for (const s of spots) {
    if (out.length >= MAX_SPOTS * 16) break;
    if (!(Number.isFinite(s.x) && Number.isFinite(s.y) && Number.isFinite(s.r) && s.r > 0)) continue;
    const x = Math.min(Math.max(s.x, 0), 1), y = Math.min(Math.max(s.y, 0), 1);
    const rr = Math.min(Math.max(s.r, 1e-4), 0.1);
    const hard = clamp(s.hard, 0.5, 6, 1), depth = clamp(s.depth, 0, 0.98, 0);
    const [ux, uy] = toUpright(x, y, orientation);
    const r = Math.max(rr * long, 0.25), a = -Math.log(1 - depth);
    let reach = 0, off = [0, 0], grad = [0, 0], gain = [0, 0, 0];
    const hl = s.heal;
    if (hl) {
      const dx = clamp(hl.dx, -0.5, 0.5, 0), dy = clamp(hl.dy, -0.5, 0.5, 0), re = clamp(hl.reach, 0, 4, 0);
      if (re > 0 && (dx !== 0 || dy !== 0)) {
        reach = re;
        off = vecUpright(dx * long, dy * long, orientation);
        grad = vecUpright(clamp(hl.grad[0], -2, 2, 0), clamp(hl.grad[1], -2, 2, 0), orientation);
        gain = hl.gain.map((g) => clamp(g, -2, 2, 0));
      }
    }
    out.push(ux * w, uy * h, r, a, hard, cutoff(a, hard), reach, 0, off[0], off[1], grad[0], grad[1], gain[0], gain[1], gain[2], 0);
  }
  return { data: new Float32Array(out.map(f32)), count: out.length / 16 };
}

/** A speck to ring in the "Visualize spots" view (upright fractions, radius of the long edge). */
export type Mark = { x: number; y: number; r: number; seen: boolean };

/** Marks as the shader's `marks` uniform (px of a w×h source), at most 64. */
export function markVecs(marks: readonly Mark[], w: number, h: number) {
  const m = marks.slice(0, 64), long = Math.max(w, h), out = new Float32Array(64 * 4);
  m.forEach((k, i) => out.set([k.x * w, k.y * h, k.r * long, k.seen ? 1 : 0], i * 4));
  return { data: out, count: m.length };
}


// ---------- placing spots by hand (J5-11): the view's pixels ⇄ the sensor ----------


/** What the develop view draws, for placing spots: the upright source (any w × h of its shape),
 *  its EXIF orientation, the straighten angle, the crop shown (null: the whole frame, as while
 *  cropping) and the lens correction when it is on (`commands.lensCorrection`'s table and centre).
 *  The render's order is dust, lens, straighten + crop (develop::render), so a point on the view
 *  goes back through each of them to the sensor, where spots are kept. */
export type SpotView = {
  w: number; h: number; orientation: number; angle: number;
  crop: readonly number[] | null;
  lens: { lut: readonly (readonly number[])[]; center: readonly number[] } | null;
};

/** The lens's magnification (green) at a corrected point `off` px from the centre (lens.wgsl `lensAt`). */
function lensM(v: SpotView, off: number) {
  const L = v.lens!, cx = L.center[0] * v.w, cy = L.center[1] * v.h;
  const far = Math.hypot(Math.max(cx, v.w - cx), Math.max(cy, v.h - cy));
  const t = Math.min(Math.max(off / far, 0), 1) * 63, i = Math.min(Math.floor(t), 62);
  return L.lut[i][1] + (L.lut[i + 1][1] - L.lut[i][1]) * (t - i);
}

/** A point on the view (fractions of the output shown) → sensor fractions. */
export function viewToSensor(v: SpotView, u: number, q: number): [number, number] {
  const { w, h } = v, [cx, cy, cw, ch] = v.crop ?? [0, 0, 1, 1];
  const k = fillScale(w, h, v.angle), a = (-v.angle * Math.PI) / 180, sn = Math.sin(a), cs = Math.cos(a);
  const fx = (cx * w + u * w * cw - w / 2) / k, fy = (cy * h + q * h * ch - h / 2) / k;
  let sx = fx * cs - fy * sn + w / 2, sy = fx * sn + fy * cs + h / 2;
  if (v.lens?.lut.length === 64) {
    const ox = v.lens.center[0] * w, oy = v.lens.center[1] * h, m = lensM(v, Math.hypot(sx - ox, sy - oy));
    sx = ox + (sx - ox) * m; sy = oy + (sy - oy) * m;
  }
  return fromUpright(sx / w, sy / h, v.orientation);
}

/** Sensor fractions → the point on the view (fractions of the output shown; outside 0…1: cropped away). */
export function sensorToView(v: SpotView, x: number, y: number): [number, number] {
  const { w, h } = v, [cx, cy, cw, ch] = v.crop ?? [0, 0, 1, 1];
  const [ux, uy] = toUpright(x, y, v.orientation);
  let sx = ux * w, sy = uy * h;
  if (v.lens?.lut.length === 64) {
    // The lens moves points along the radius: solve r_out · m(r_out) = r_src (m stays near 1).
    const ox = v.lens.center[0] * w, oy = v.lens.center[1] * h, rs = Math.hypot(sx - ox, sy - oy);
    if (rs > 1e-9) {
      let r = rs;
      for (let i = 0; i < 12; i++) r = rs / lensM(v, r);
      sx = ox + (sx - ox) * (r / rs); sy = oy + (sy - oy) * (r / rs);
    }
  }
  const k = fillScale(w, h, v.angle), a = (-v.angle * Math.PI) / 180, sn = Math.sin(a), cs = Math.cos(a);
  const dx = sx - w / 2, dy = sy - h / 2;
  const fx = dx * cs + dy * sn, fy = -dx * sn + dy * cs;
  return [(fx * k + w / 2 - cx * w) / (w * cw), (fy * k + h / 2 - cy * h) / (h * ch)];
}

/** A spot's radius (fraction of the long edge) as a fraction of the view's width. */
export function radiusInView(v: SpotView, r: number) {
  const cw = (v.crop ?? [0, 0, 1, 1])[2];
  return (r * Math.max(v.w, v.h) * fillScale(v.w, v.h, v.angle)) / (v.w * cw);
}

/** A source offset (fractions of the long edge, sensor axes) for a source at sensor point (`sx`, `sy`)
 *  of a spot at (`x`, `y`) on a sensor of aspect `wOverH` (dust::Heal's dx, dy). */
export function sourceOffset(x: number, y: number, sx: number, sy: number, wOverH: number): [number, number] {
  const fw = wOverH >= 1 ? 1 : wOverH, fh = wOverH >= 1 ? 1 / wOverH : 1;
  return [(sx - x) * fw, (sy - y) * fh];
}
