// What each GPU pass is given for an edit: the TypeScript copy of develop::gpu::uniforms (Rust is the
// source; the preview can't ask it at 60 frames a second). scripts/gpu-vectors-check.mjs, run by
// `cargo xtask check`, asserts this gives the values src/develop/gpu writes to vectors.gen.json.
// Wiring only: every constant comes from the generated PROCESSES and CONSTANTS.
import type { Edit_Serialize as Edit } from "../bindings";
import { PROCESSES, SLIDERS } from "../bindings";
import { CONSTANTS } from "./shaders.gen";
import { clampCrop, fillScale, keepoutsInOutput, wrapDeg, type Ell } from "./geometry";

/** develop::gpu::Source: what the preview has loaded for the photo it develops. */
export type Source = {
  w: number;
  h: number;
  with_crop: boolean;
  lens: [number, number] | null;
  matte: boolean;
  hdr: { plane_max: number; headroom: number } | null;
  /** The facial-skin map is loaded (develop::skin::SkinWire): its main face's width over the photo's long edge. */
  skin?: number | null;
};
export type Values = Record<string, number[]>;
export type Level = { name: string; what: number; grid: [number, number]; sigma: number; r: number; n: number };
export type Effect = { knee: number; levels: Level[]; pass: Values };
export type Plan = { frame: [number, number]; out: [number, number]; develop: Values; presence: Level[]; mist: Effect | null; halation: Effect | null; retouch: Effect | null };
type Process = (typeof PROCESSES)[number];

const f32 = Math.fround;

/** develop::process: unknown → the newest known, 0 → the first. */
export function processOf(v: number | undefined): Process {
  return PROCESSES[Math.min(Math.max(v ?? 1, 1), PROCESSES.length) - 1];
}

/** develop::presence::grid_dims */
export function gridDims(w: number, h: number, grid: number): [number, number] {
  const l = Math.max(w, h, 1), g = Math.max(1, Math.min(grid, l));
  const d = (v: number) => Math.max(1, Math.ceil((v * g) / l));
  return [d(w), d(h)];
}

type Mask = NonNullable<Edit["mask"]>;
/** grade::Mask::sanitize_keep, the parts a render reads. */
function cleanMask(m: Mask | null | undefined, flat: boolean): Mask | null {
  if (!m) return null;
  const f = (v: number | undefined, lo: number, hi: number, d: number) => (Number.isFinite(v) ? Math.min(Math.max(v as number, lo), hi) : d);
  const clean = (list: readonly Ell[] | undefined) => (list ?? [])
    .filter((e) => [e.cx, e.cy, e.rx, e.ry].every(Number.isFinite)).slice(0, 8)
    .map((e) => ({ cx: f(e.cx, -0.5, 1.5, 0.5), cy: f(e.cy, -0.5, 1.5, 0.5), rx: f(e.rx, 0.01, 2, 0.3), ry: f(e.ry, 0.01, 2, 0.3), feather: f(e.feather ?? 0.6, 0, 1, 0.6), angle: wrapDeg(e.angle ?? 0) }));
  const ellipses = clean(m.ellipses), ev = f(m.ev, -2, 4, 0);
  return ellipses.length && (ev !== 0 || flat) ? { ...m, ellipses, ev, faces: clean(m.faces), keepouts: clean(m.keepouts) } : null;
}

/** develop::Edit::sanitize, the parts a render reads: sliders in range, the crop in the frame, the mask
 *  cleaned, the process a tool needs. */
export function sanitize(e: Edit): Edit {
  const s: Record<string, unknown> = { ...e };
  for (const x of SLIDERS) {
    const v = (e as Record<string, unknown>)[x.id];
    if (typeof v === "number") s[x.id] = Number.isFinite(v) ? Math.min(Math.max(v, x.min), x.max) : 0;
  }
  const o = s as Edit & { hdr?: number };
  o.crop = clampCrop(e.crop);
  o.quarter = (((e.quarter ?? 0) % 4) + 4) % 4;
  const presence = !!(o.pop || o.sheen);
  o.mask = cleanMask(e.mask, presence) ?? undefined;
  let p = Math.min(Math.max(e.process ?? 1, 1), PROCESSES.length);
  const grade = !!(o.blacks || o.rolloff || o.purple_sat || o.purple_lum || o.skin_lum || o.skin_sat || o.skin_hue || o.mask);
  const first = (k: (q: Process) => boolean) => PROCESSES.find(k)?.version ?? p;
  if (grade) p = Math.max(p, first((q) => q.grade));
  if (presence) p = Math.max(p, first((q) => q.pop_radius > 0));
  if (o.mist) p = Math.max(p, first((q) => q.mist_glow > 0));
  if (o.halation) p = Math.max(p, first((q) => q.halation_gain > 0));
  if (o.retouch || o.retouch_eyes) p = Math.max(p, first((q) => q.retouch_coarse > 0));
  o.process = p;
  return o;
}

function level(name: string, what: number, grid: [number, number], radius: number, out: [number, number]): Level {
  const sigma = f32(radius * Math.max(grid[0], grid[1]));
  const cells = Math.max(out[0] / grid[0], out[1] / grid[1]);
  return { name, what, grid, sigma, r: Math.min(Math.max(Math.ceil(3 * sigma), 1), 32), n: Math.min(Math.ceil(cells) + 1, 96) };
}

function ellipses(list: readonly Ell[]): [number[], number[]] {
  const a = new Array(32).fill(0), b = new Array(32).fill(0);
  list.slice(0, 8).forEach((e, i) => {
    a.splice(i * 4, 4, e.cx, e.cy, Math.max(e.rx, 0.01), Math.max(e.ry, 0.01));
    b.splice(i * 4, 2, e.feather ?? 0.6, e.angle ?? 0);
  });
  return [a, b];
}

/** develop::retouch::grid_for: a grid giving about `cells` cells of sigma for a blur of `radius`. */
function retouchGrid(w: number, h: number, radius: number, cells: number): [number, number] {
  const long = Math.max(w, h, 1);
  const g = radius > 0 ? Math.min(Math.max(Math.ceil(f32(f32(cells / radius) - 1e-3)), 1), long) : long;
  return gridDims(w, h, g);
}

/** develop::skin::output_face: the main face's width over the output's long edge. */
function outputFace(face: number, q: number, angle: number, crop: readonly number[] | null | undefined, upright: number): number {
  const a = q % 2 ? 1 / Math.max(upright, 1e-3) : Math.max(upright, 1e-3);
  const k = fillScale(a, 1, angle);
  const [, , cw, ch] = crop ?? [0, 0, 1, 1];
  const share = Math.max(cw * a, ch) / Math.max(a, 1);
  return f32((face * k) / Math.max(share, 1e-3));
}

/** develop::gpu::hdr_scale: the share of an HDR rendition's stops a screen of `headroom` shows. */
export function hdrScale(e: Edit & { hdr?: number }, p: Process, h: { plane_max: number; headroom: number }) {
  const w = 1 + Math.min(Math.max(e.hdr ?? 0, -100), 100) / 100;
  const plane = (h.plane_max / 255) * CONSTANTS.GAIN_STOPS;
  const graded = p.grade && !!(e.blacks || e.rolloff || e.purple_sat || e.purple_lum || e.skin_lum || e.skin_sat || e.skin_hue || e.mask);
  const rolls = graded && e.rolloff ? Math.log2(CONSTANTS.HDR_ROOM) : 0;
  const peak = Math.min(Math.max(plane, rolls) * w, CONSTANTS.HDR_MAX_STOPS);
  return peak <= 0 ? 1 : Math.min(Math.log2(Math.max(h.headroom, 1)) / peak, 1);
}

const clampTo = (x: number, lo: number, hi: number) => Math.min(Math.max(x, lo), hi);
/** develop::vignette::Vignette::new (Lightroom's shape; Midpoint and Feather −100…100 are Lightroom's
 *  0…100 around 50) as the GPU's uniforms; zeros without an Amount. */
function vignetteOf(e: Edit, out: [number, number]): number[] {
  if (!e.vignette) return new Array(12).fill(0);
  const lr = (x: number | undefined) => 50 + clampTo(x ?? 0, -100, 100) / 2;
  const mid = lr(e.vignette_mid) / 100, feather = lr(e.vignette_feather) / 100;
  const round = clampTo(e.vignette_round ?? 0, -100, 100) / 100;
  const cx = Math.max(out[0], 1) / 2, cy = Math.max(out[1], 1) / 2;
  const power = 2 + Math.max(-round, 0) * 6;
  const corner = Math.pow(2, 1 / power);
  let ax = cx * corner, ay = cy * corner;
  if (round > 0) { const d = Math.hypot(cx, cy); ax += (d - ax) * round; ay += (d - ay) * round; }
  const centre = 0.3 + 0.8 * mid, half = 0.04 + 0.52 * feather;
  return [clampTo(e.vignette, -100, 100) / 100, clampTo(e.vignette_highlights ?? 0, 0, 100) / 100, power, 0,
    cx, cy, ax, ay, Math.max(centre - half, 0), centre + half, 0, 0];
}
/** develop::gpu::uniforms: what every pass is given for edit `edit` on `src`. */
export function plan(edit: Edit, src: Source): Plan {
  const e = sanitize(edit) as Edit & { hdr?: number };
  if (!src.with_crop) e.crop = null;
  const p = processOf(e.process);
  const w = Math.max(src.w, 1), h = Math.max(src.h, 1);
  const q = e.quarter ?? 0;
  const [fw, fh] = q % 2 ? [h, w] : [w, h];
  const [cx, cy, cw, ch] = e.crop ?? [0, 0, 1, 1];
  const out: [number, number] = [Math.max(1, Math.round(f32(fw * cw))), Math.max(1, Math.round(f32(fh * ch)))];
  const v: Values = {};
  const a = (-e.angle * Math.PI) / 180;
  Object.assign(v, {
    size: [w, h], fsize: [fw, fh], outSize: out, quarter: [q], crop: [cx, cy, cw, ch],
    k: [fillScale(fw, fh, e.angle)], sn: [Math.sin(a)], cs: [Math.cos(a)], gain: [2 ** e.exposure],
    wb: [1 + p.wb * e.temp, 1 - p.wb * e.tint, 1 - p.wb * e.temp], toneK: [p.tone],
    con: [e.contrast / 100], hi: [e.highlights / 100], sh: [e.shadows / 100], sat: [e.saturation / 100], vib: [e.vibrance / 100],
  });
  // Process 2's grading; the ellipses also say where Pop and Sheen act; the face keep-outs in this output.
  const graded = p.grade && !!(e.blacks || e.rolloff || e.purple_sat || e.purple_lum || e.skin_lum || e.skin_sat || e.skin_hue || e.mask);
  const mask = p.grade ? e.mask ?? null : null;
  const [ell, ellx] = ellipses(mask?.ellipses ?? []);
  const faces = mask ? keepoutsInOutput(mask, q, e.angle, e.crop, w / h) : [];
  const [face, facex] = ellipses(faces);
  Object.assign(v, {
    grade: [graded ? 1 : 0], nEll: [Math.min(mask?.ellipses.length ?? 0, 8)], ell, ellx, nFace: [Math.min(faces.length, 8)], face, facex,
    maskEv: [mask?.ev ?? 0], people: [mask?.subject === "people" && src.matte ? 1 : 0],
    skinP: [mask && src.matte && (e.skin_sat || e.skin_hue) ? 1 : 0],
    blacks: [(e.blacks ?? 0) / 100], rolloff: [(e.rolloff ?? 0) / 100], knee: [p.knee], floorL: [p.floor],
    psat: [(e.purple_sat ?? 0) / 100], plum: [(e.purple_lum ?? 0) / 100], slum: [(e.skin_lum ?? 0) / 100],
    ssat: [(e.skin_sat ?? 0) / 100], shue: [(e.skin_hue ?? 0) / 100],
  });
  // Process 3's presence: the Pop grid is also Sheen's backdrop, so it's built for either.
  const on = p.pop_radius > 0;
  const pop = on ? (e.pop ?? 0) / 100 : 0, sheen = on ? (e.sheen ?? 0) / 100 : 0;
  const presence: Level[] = [];
  if (pop || sheen) presence.push(level("pop", 0, gridDims(out[0], out[1], p.pop_grid), p.pop_radius, out));
  if (sheen) presence.push(level("sheen", 0, gridDims(out[0], out[1], p.sheen_grid), p.sheen_radius, out));
  const sizeOf = (n: string) => presence.find((l) => l.name === n)?.grid ?? [1, 1];
  Object.assign(v, {
    popSz: sizeOf("pop"), sheenSz: sizeOf("sheen"), popA: [pop], sheenA: [sheen],
    popGain: [p.pop_gain], sheenGain: [p.sheen_gain], sheenLift: [p.sheen_lift], halo: [p.halo > 0 ? p.halo : 1],
  });
  const lens = e.lens !== "off" ? src.lens : null;
  v.lensOn = [lens ? 1 : 0];
  v.lensC = lens ? [...lens] : [0.5, 0.5];
  // HDR (ADR 0029): the edit's amount and the share of it the screen can show.
  const hdrW = 1 + Math.min(Math.max(e.hdr ?? 0, -100), 100) / 100;
  const hdr = src.hdr && src.hdr.headroom > 1 && hdrW > 0 ? src.hdr : null;
  const scale = hdr ? hdrScale(e, p, hdr) : 0;
  Object.assign(v, { hdr: [hdr ? 1 : 0], hdrW: [hdrW], hdrScale: [scale] });
  // The vignette: craft-develop's shape for this output (develop::vignette::Vignette::uniforms).
  const vig = vignetteOf(e, out);
  Object.assign(v, { vig: vig.slice(0, 4), vigShape: vig.slice(4, 8), vigEdges: vig.slice(8, 12) });
  // Process 4's Mist.
  const mistK = p.mist_glow > 0 ? Math.min(Math.max((e.mist ?? 0) / 100, 0), 1) : 0;
  let mist: Effect | null = null;
  if (mistK > 0) {
    const micro = gridDims(out[0], out[1], p.mist_micro_grid), glow = gridDims(out[0], out[1], p.mist_glow_grid);
    const levels = [level("micro", 0, micro, p.mist_micro_radius, out),
      ...["nr", "ng", "nb"].map((n, i) => level(n, i + 1, glow, p.mist_near_radius, out)),
      ...["fr", "fg", "fb"].map((n, i) => level(n, i + 1, glow, p.mist_far_radius, out))];
    mist = { knee: p.mist_knee, levels, pass: {
      microSz: micro, glowSz: glow, outSize: out, soft: [p.mist_micro * mistK], add: [p.mist_glow * mistK],
      squash: [p.mist_compress * mistK], veil: [p.mist_veil], share: [p.mist_near_share], hdrScale: [scale] } };
  }
  // Process 5's Halation, after Mist.
  const halK = Math.min(Math.max((e.halation ?? 0) / 100, 0), 1) * p.halation_gain;
  let halation: Effect | null = null;
  if (halK > 0) {
    const g = gridDims(out[0], out[1], p.halation_grid);
    halation = { knee: p.halation_knee, levels: [level("near", 0, g, p.halation_near_radius, out), level("far", 0, g, p.halation_far_radius, out)], pass: {
      halSz: g, outSize: out, tint: p.halation_tint.map((t) => t * halK), knee: [p.halation_knee], share: [p.halation_near_share],
      core: [p.halation_core], hdrScale: [scale] } };
  }
  // Process 6's Face retouch, before Mist; only with the skin map loaded.
  const ra = Math.min(Math.max((e.retouch ?? 0) / 100, 0), 1), re = Math.min(Math.max((e.retouch_eyes ?? 0) / 100, 0), 1);
  let retouch: Effect | null = null;
  if (src.skin != null && p.retouch_coarse > 0 && (ra > 0 || re > 0)) {
    const face = outputFace(src.skin, q, e.angle, e.crop, w / h);
    const rf = f32(p.retouch_fine * face), rc = f32(p.retouch_coarse * face);
    const df = retouchGrid(out[0], out[1], rf, p.retouch_cells), dc = retouchGrid(out[0], out[1], rc, p.retouch_cells);
    retouch = { knee: 0, levels: [level("fa", 0, df, rf, out), level("fm", 1, df, rf, out), level("ca", 0, dc, rc, out), level("cm", 1, dc, rc, out)], pass: {
      fineSz: df, coarseSz: dc, outSize: out, amount: [ra], eyes: [re], fill: [p.retouch_fill], flatten: [p.retouch_flatten],
      core: [p.retouch_core], hdrScale: [scale] } };
  }
  return { frame: [fw, fh], out, develop: v, presence, mist, halation, retouch };
}
