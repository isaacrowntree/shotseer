import type { Segment } from "./types";

/** A segment's folder name, as Rust makes it: "02", "02 Portraits", "02 Portraits - Garden", "02 Garden". */
export function segmentFolder(s: Segment): string {
  const clean = (v: string | null) => (v ?? "").replace(/[<>:"/\\|?*\u0000-\u001f]/g, "").trim().replace(/\.+$/, "");
  const n = String(s.number).padStart(2, "0");
  const a = clean(s.name), b = clean(s.place);
  return a && b ? `${n} ${a} - ${b}` : a || b ? `${n} ${a || b}` : n;
}

/** Empty text → null (the API's "not set"). */
export const orNull = (v: string) => (v.trim() ? v.trim() : null);
