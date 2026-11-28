// The loupe filmstrip's window (stream E2): a long day draws only the frames around the one shown.
// Plain code with no imports, so `scripts/cull-test.mjs` can test it under node.

/** At most this many frames either side of the current one are in the filmstrip. */
export const FILM_HALF = 100;

/**
 * The filmstrip's window over `n` frames around `i`: [start, end). It moves in steps of half its
 * size, so stepping one frame at a time redraws the strip only now and then.
 */
export function filmWindow(n: number, i: number, half = FILM_HALF): [number, number] {
  if (n <= 2 * half + 1) return [0, n];
  const step = Math.max(1, Math.floor(half / 2));
  const start = Math.max(0, Math.min(n - 2 * half - 1, Math.floor((i - half) / step) * step));
  return [start, Math.min(n, start + 2 * half + 1 + step)];
}
