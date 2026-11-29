// Stream G2 (G-X5): where a clip found by what's in it opens. The search results set each clip's
// matching moment (its view path → seconds); the loupe's player starts there. Cleared when the
// results go, so the same clip opened from its day starts at the beginning.
import { events } from "./bindings";

export const moments = new Map<string, number>();

/** "0:04", "1:02:03": a moment as a clock. */
export function clock(s: number): string {
  const t = Math.max(0, Math.floor(s)), h = Math.floor(t / 3600), m = Math.floor((t % 3600) / 60), sec = t % 60;
  return h ? `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}` : `${m}:${String(sec).padStart(2, "0")}`;
}

/** Bumped each time clips become findable (the `clips-indexed` event, listened to from the start, so
 *  none is missed): open searches read it and run again. */
export const clipsFound = $state({ n: 0 });
events.clipsIndexed.listen(() => { clipsFound.n++; }).catch(() => {});
