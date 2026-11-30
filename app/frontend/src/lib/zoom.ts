// The loupe's and Edit's zoom, as Lightroom's (stream DESKUI): Fit by default; a click (Z, Space)
// toggles between Fit and the chosen level (1:1 unless the picker says otherwise) about the point
// clicked; pinch and Ctrl/⌘-scroll zoom smoothly about the pointer; Ctrl/⌘ + = and − step through the
// levels. A zoom `k` is image pixels to *screen* (device) pixels: 1 is 1:1, one photo pixel per screen
// pixel, as Lightroom shows it on a Retina screen. The picture zoomed is always the photo as edited
// (cropped, straightened, turned), so its fractions are the fit view's fractions.
//
// Plain data with no imports, so node can test it (scripts/cull-test.mjs).

export type Level = "fit" | "fill" | number;

/** The Navigator's levels, in order. */
export const LEVELS: Level[] = ["fit", "fill", 0.5, 1, 2, 3];

/** How a level reads: "Fit", "Fill", "50%", "1:1", "2:1". */
export function levelLabel(l: Level): string {
  if (l === "fit") return "Fit";
  if (l === "fill") return "Fill";
  return l >= 1 ? `${l}:1` : `${Math.round(l * 100)}%`;
}

/** A zoom as a percentage ("100%" at 1:1). */
export const percent = (k: number) => `${Math.round(k * 100)}%`;

export type Size = { w: number; h: number };

/** `k` that shows the whole picture (`img`, full-size pixels) in `view` (CSS px) at `dpr`. */
export function fitK(img: Size, view: Size, dpr: number): number {
  return Math.min(view.w / img.w, view.h / img.h) * dpr;
}

/** `k` that fills `view` with the picture (cropping its overflow). */
export function fillK(img: Size, view: Size, dpr: number): number {
  return Math.max(view.w / img.w, view.h / img.h) * dpr;
}

/** A level's `k` for this picture and view. */
export function kOf(l: Level, fit: number, fill: number): number {
  return l === "fit" ? fit : l === "fill" ? fill : l;
}

/** The level `k` is at (within 1%), if any. */
export function levelAt(k: number, fit: number, fill: number): Level | null {
  for (const l of LEVELS) if (Math.abs(kOf(l, fit, fill) - k) <= 0.01 * k) return l;
  return null;
}

/** Ctrl/⌘ + = (dir 1) or − (dir −1): the next level up or down from `k` (Fit at the bottom). */
export function stepLevel(k: number, dir: 1 | -1, fit: number, fill: number): Level {
  const ks = LEVELS.map((l) => ({ l, k: kOf(l, fit, fill) })).sort((a, b) => a.k - b.k);
  if (dir > 0) return (ks.find((x) => x.k > k * 1.01) ?? ks[ks.length - 1]).l;
  return ([...ks].reverse().find((x) => x.k < k * 0.99) ?? ks[0]).l;
}

/** The most a pinch zooms in to. */
export const MAX_K = 4;

/** Where a picture `size` (CSS px) sits in a scrolling view `view` (CSS px), centred while smaller. */
export function offset(size: number, view: number): number {
  return Math.max(0, (view - size) / 2);
}

/**
 * The scroll that puts the picture's point at fractions `f` under the view point `at` (CSS px from the
 * view's top left), for a picture `size` (CSS px) in a view `view`: clamped to what can be scrolled.
 */
export function scrollFor(f: [number, number], at: [number, number], size: Size, view: Size): [number, number] {
  const one = (fr: number, a: number, s: number, v: number) => {
    const max = Math.max(0, s - v);
    return Math.min(max, Math.max(0, fr * s + offset(s, v) - a));
  };
  return [one(f[0], at[0], size.w, view.w), one(f[1], at[1], size.h, view.h)];
}

/** The picture's fractions under the view point `at`, for a picture `size` scrolled by `scroll`. */
export function fractionAt(at: [number, number], scroll: [number, number], size: Size, view: Size): [number, number] {
  const one = (a: number, sc: number, s: number, v: number) => Math.min(1, Math.max(0, (a + sc - offset(s, v)) / s));
  return [one(at[0], scroll[0], size.w, view.w), one(at[1], scroll[1], size.h, view.h)];
}

/** Where a picture of aspect `aspect` (w / h) is drawn inside `box` with object-fit: contain. */
export function contained(box: { left: number; top: number; width: number; height: number }, aspect: number) {
  const w = Math.min(box.width, box.height * aspect), h = w / aspect;
  return { left: box.left + (box.width - w) / 2, top: box.top + (box.height - h) / 2, width: w, height: h };
}

/**
 * The full-size picture's size before it has loaded: the shown one's (`shown`, asked for at `rung` px)
 * scaled by how much larger the last full-size picture was than its render at that rung (`ratio`):
 * a picture smaller than the rung was never scaled down, so it is its full size already.
 */
export function estimateFull(shown: Size, ratio: number, rung = 2560): Size {
  const r = Math.max(shown.w, shown.h) < rung - 1 ? 1 : Math.max(1, ratio);
  return { w: Math.round(shown.w * r), h: Math.round(shown.h * r) };
}
