// The histogram window's maths (loupe and Edit): what is drawn on screen, counted. A port of
// LightCraft's `raster::histogram` (256 bins per channel and luma, luma weights 54/183/19 of 256,
// clipping as the worst channel's share at 0 and 255) and its panel's tonal zones (Lightroom
// Classic's: hover names a Light slider, a sideways drag moves it, a double-click resets it).
// Counted here, not in Rust: the Edit preview lives in the webview's GPU canvas, and a slider drag
// changes it every frame. Plain data, no imports, so node tests it (scripts/histogram-test.mjs).

export const BINS = 256;

export type Hist = {
  r: Uint32Array; g: Uint32Array; b: Uint32Array; luma: Uint32Array; total: number;
  /** Which channels clip at black and at white: at 0 / 255 in that channel in more than `CLIP_SHARE`
   *  of the pixels (one stray pixel doesn't light a warning). */
  lowCh: { r: boolean; g: boolean; b: boolean };
  highCh: { r: boolean; g: boolean; b: boolean };
};

/** The share of pixels at 0 or 255 in a channel before its clip warning lights: 0.01%. */
export const CLIP_SHARE = 0.0001;

const luma8 = (r: number, g: number, b: number) => Math.min(255, (r * 54 + g * 183 + b * 19) >> 8);

/** Count RGBA8 pixels (row-major, alpha ignored). */
export function count(data: ArrayLike<number>): Hist {
  const r = new Uint32Array(BINS), g = new Uint32Array(BINS), b = new Uint32Array(BINS), luma = new Uint32Array(BINS);
  let total = 0;
  for (let i = 0; i + 3 < data.length; i += 4) {
    const R = data[i], G = data[i + 1], B = data[i + 2];
    r[R]++; g[G]++; b[B]++; luma[luma8(R, G, B)]++;
    total++;
  }
  const min = Math.max(1, total * CLIP_SHARE);
  const over = (n: number) => n > 0 && n >= min;
  return {
    r, g, b, luma, total,
    lowCh: { r: over(r[0]), g: over(g[0]), b: over(b[0]) },
    highCh: { r: over(r[255]), g: over(g[255]), b: over(b[255]) },
  };
}

/** Share of pixels clipped at black and at white (LightCraft's `clipping`: the worst channel's). */
export function clipping(h: Hist): { low: number; high: number } {
  if (!h.total) return { low: 0, high: 0 };
  return { low: Math.max(h.r[0], h.g[0], h.b[0]) / h.total, high: Math.max(h.r[255], h.g[255], h.b[255]) / h.total };
}

/** A clip warning's colour, as Lightroom's triangles: none clipped → null, all three → white, else
 *  the clipped channels mixed (red + green = yellow). */
export function warnColour(ch: { r: boolean; g: boolean; b: boolean }): [number, number, number] | null {
  if (!ch.r && !ch.g && !ch.b) return null;
  return [ch.r ? 255 : 0, ch.g ? 255 : 0, ch.b ? 255 : 0];
}

/** The clipping overlay over the photo, as Lightroom's J: pixels at white in any channel red,
 *  at black in any channel blue, the rest clear. Writes RGBA8 into `out` (same length as `data`). */
export function clipMask(data: ArrayLike<number>, out: Uint8ClampedArray, shadows: boolean, highlights: boolean) {
  for (let i = 0; i + 3 < data.length; i += 4) {
    const R = data[i], G = data[i + 1], B = data[i + 2];
    if (highlights && (R === 255 || G === 255 || B === 255)) { out[i] = 255; out[i + 1] = 0; out[i + 2] = 0; out[i + 3] = 255; }
    else if (shadows && (R === 0 || G === 0 || B === 0)) { out[i] = 0; out[i + 1] = 90; out[i + 2] = 255; out[i + 3] = 255; }
    else out[i + 3] = 0;
  }
}

/** Which channels a warning is for, in words: "all three channels", "red", "red and green". */
export function clipWords(ch: { r: boolean; g: boolean; b: boolean }): string {
  const on = (["red", "green", "blue"] as const).filter((_, i) => [ch.r, ch.g, ch.b][i]);
  return on.length === 3 ? "all three channels" : on.join(" and ");
}

/** Bar heights 0..1 per bin for drawing, as Lightroom draws them: each channel softened (a 5-tap
 *  binomial, so 8-bit combing and nearest-sample noise don't show as spikes), linear, scaled together
 *  against the tallest softened bin away from the two ends (a heap of clipped pixels would flatten the
 *  rest; the ends are capped at full height and the clip warnings say it). */
export function heights(channels: Uint32Array[]): Float32Array[] {
  const soft = channels.map((bins) => {
    const out = new Float32Array(BINS);
    for (let i = 0; i < BINS; i++) {
      let sum = 0, wsum = 0;
      for (let k = -2; k <= 2; k++) {
        const j = i + k;
        if (j < 0 || j >= BINS) continue;
        const w = [1, 4, 6, 4, 1][k + 2];
        sum += bins[j] * w; wsum += w;
      }
      out[i] = sum / wsum;
    }
    return out;
  });
  let top = 1e-9;
  for (const c of soft) for (let i = 3; i < BINS - 3; i++) top = Math.max(top, c[i]);
  return soft.map((c) => c.map((v) => Math.min(1, v / (top * 1.05))));
}

/** Lightroom's colours for a column of the plot: from the baseline up, grey where all three channels
 *  are, then the colour of the two still there (yellow, cyan, magenta), then the one channel alone.
 *  Returns the three bands as [from, to, colour] (heights 0..1, empty bands left out). */
export type Band = [number, number, string];
export const SHADES = {
  all: "rgb(152 152 152)",
  r: "rgb(208 64 64)", g: "rgb(72 172 84)", b: "rgb(64 112 224)",
  rg: "rgb(204 188 64)", gb: "rgb(64 172 196)", rb: "rgb(180 84 196)",
} as const;
export function bands(r: number, g: number, b: number): Band[] {
  const ch = ([["r", r], ["g", g], ["b", b]] as [string, number][]).sort((x, y) => x[1] - y[1]);
  const [lo, mid, hi] = ch;
  const two = SHADES[({ bg: "gb", br: "rb", gr: "rg" } as const)[[mid[0], hi[0]].sort().join("") as "bg" | "br" | "gr"]];
  const out: Band[] = [];
  if (lo[1] > 0) out.push([0, lo[1], SHADES.all]);
  if (mid[1] > lo[1]) out.push([lo[1], mid[1], two]);
  if (hi[1] > mid[1]) out.push([mid[1], hi[1], SHADES[hi[0] as "r" | "g" | "b"]]);
  return out;
}

// ---- Tonal zones (LightCraft's `panels::histogram`, Lightroom Classic's regions) ----
// Shotseer has no Whites slider: Highlights takes Lightroom's Whites band too.

export type ZoneId = "blacks" | "shadows" | "exposure" | "highlights";
export type Zone = { id: ZoneId; from: number; to: number };
export const ZONES: Zone[] = [
  { id: "blacks", from: 0, to: 0.15 },
  { id: "shadows", from: 0.15, to: 0.35 },
  { id: "exposure", from: 0.35, to: 0.65 },
  { id: "highlights", from: 0.65, to: 1 },
];

/** The zone at `fx` across the plot (0 left … 1 right); null off it. */
export function zoneAt(fx: number): Zone | null {
  if (!(fx >= 0 && fx <= 1)) return null;
  return ZONES.find((z) => fx >= z.from && fx < z.to) ?? ZONES[ZONES.length - 1];
}

export type Spec = { min: number; max: number; step: number };

/** `base` moved by a sideways drag of `dx` over a plot `width` wide: the whole plot is the slider's
 *  whole range (as dragging its thumb), Shift a tenth; clamped. A drag that can't be measured keeps `base`. */
export function dragged(spec: Spec, base: number, dx: number, width: number, fine: boolean): number {
  if (!Number.isFinite(width) || width <= 0) return base;
  const v = base + (dx / width) * (fine ? 0.1 : 1) * (spec.max - spec.min);
  return Number.isFinite(v) ? Math.min(spec.max, Math.max(spec.min, v)) : base;
}

/** `v` on the slider's steps and inside its range (0, the default, for anything not a number). */
export function quantized(spec: Spec, v: number): number {
  if (!Number.isFinite(v)) return 0;
  const step = Math.max(spec.step, 1e-9);
  const q = Math.round(v / step) * step;
  return +Math.min(spec.max, Math.max(spec.min, q)).toFixed(6);
}
