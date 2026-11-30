// What a grid shows by your marks (the day's and the month's "Show" toolbar, FlagFilter.svelte):
// All, Picks, Rejects, Unflagged, Rated, Edited, and (in a day, from its analysis) Suggested rejects.
import type { Marks } from "./marks.svelte";
import type { Shot } from "./types";

export type Filter = "all" | "picks" | "rejects" | "unflagged" | "rated" | "edited" | "suggested";

export const FILTERS: [Filter, string][] = [
  ["all", "All"], ["picks", "Picks"], ["rejects", "Rejects"], ["unflagged", "Unflagged"], ["rated", "Rated"], ["edited", "Edited"],
  ["suggested", "Suggested rejects"],
];

/** Does `s` (with marks `m`) show under `f`? `suggested`: the analysis calls it a reject (a day's only). */
export function passes(f: Filter, s: Shot, m: Marks, suggested = false): boolean {
  switch (f) {
    case "all": return true;
    case "picks": return m.flag === "pick";
    case "rejects": return m.flag === "reject";
    case "unflagged": return !m.flag;
    case "rated": return m.rating > 0;
    case "edited": return s.edited; // stream D (J5-09)
    case "suggested": return !m.flag && suggested;
  }
}

/** The month view's choice per month, for this session: back from a day, the month shows what it showed. */
const months = new Map<string, Filter>();
export const monthFilter = {
  get: (key: string): Filter => months.get(key) ?? "all",
  set: (key: string, f: Filter) => { months.set(key, f); },
};
