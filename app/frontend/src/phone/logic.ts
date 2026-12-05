// The phone library's logic that doesn't touch the page (tested by scripts/phone-test.mjs).

/** Share at most this many files at once (iOS's share sheet and Instagram's carousel take ten comfortably). */
export const MAX_SHARE = 10;
/** A clip bigger than this is fetched into the phone's memory only after asking. */
export const BIG_CLIP = 300 * 1024 * 1024;
/** Tiles rendered per step of the infinite grid. */
export const STEP = 60;

export type Size = "2048" | "full";
export interface ShareOptions {
  size: Size;
  watermark: boolean;
}

/** A code as the computer compares it: upper case, no spaces or dashes, O→0 and I/L→1. */
export function normaliseCode(s: string): string {
  return s
    .replace(/[\s-]/g, "")
    .toUpperCase()
    .replace(/O/g, "0")
    .replace(/[IL]/g, "1");
}

/** The pairing code in an address's fragment (`#code=7KQ2MX9D4R`), if there is one. */
export function codeFromHash(hash: string): string | null {
  const m = /(?:^#|&)code=([A-Za-z0-9-]{4,20})/.exec(hash);
  return m ? normaliseCode(m[1]) : null;
}

/** The address of a shot's picture to share with these options (clips are their file). */
export function shareUrl(base: string, video: boolean, o: ShareOptions): string {
  if (video) return base;
  return `${base}${base.includes("?") ? "&" : "?"}size=${o.size}&wm=${o.watermark ? 1 : 0}`;
}

/** The MIME type for a shared file's name. */
export function mimeOf(name: string): string {
  const ext = name.split(".").pop()?.toLowerCase() ?? "";
  return ({ jpg: "image/jpeg", jpeg: "image/jpeg", mp4: "video/mp4", mov: "video/quicktime" } as Record<string, string>)[ext] ?? "application/octet-stream";
}

/** Which way a finished touch moved: a swipe to the next or previous photo, or nothing. */
export function swipe(dx: number, dy: number, ms: number): "next" | "prev" | null {
  if (Math.abs(dx) < 50 || Math.abs(dx) < Math.abs(dy) * 1.5 || ms > 800) return null;
  return dx < 0 ? "next" : "prev";
}

/** Pinch zoom kept between whole picture and 6×. */
export function clampZoom(z: number): number {
  return Math.min(6, Math.max(1, z));
}

/** "2.4 GB", "830 MB". */
export function bytes(n: number): string {
  const u = ["B", "KB", "MB", "GB"];
  let i = 0;
  while (n >= 1000 && i < u.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n >= 10 || i === 0 ? Math.round(n) : n.toFixed(1)} ${u[i]}`;
}

/** Can this browser share files at all (Web Share Level 2)? */
export function canShareFiles(nav: { canShare?: (d: { files: File[] }) => boolean } | undefined, files: File[]): boolean {
  try {
    return !!nav?.canShare && nav.canShare({ files });
  } catch {
    return false;
  }
}

/** A day's title as the app shows it ("2026-11-08 Fiesta del Sol" → "Fiesta del Sol", date "8 Nov 2026"). */
export function dayTitle(name: string): { title: string; date: string } {
  const m = /^(\d{4})-(\d{2})-(\d{2})\s*(.*)$/.exec(name);
  if (!m) return { title: name, date: "" };
  const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  const date = `${Number(m[3])} ${months[Number(m[2]) - 1] ?? ""} ${m[1]}`;
  return { title: m[4] || date, date: m[4] ? date : "" };
}

/** What a screen reader says for a tile: "DSC01019, photo, Pick, 3 stars, edited". */
export function shotWords(s: { name: string; video: boolean; flag: string | null; rating: number; label: string | null; edited: boolean }): string {
  const parts = [s.name, s.video ? "clip" : "photo"];
  if (s.flag === "pick") parts.push("Pick");
  if (s.flag === "reject") parts.push("Rejected");
  if (s.rating) parts.push(`${s.rating} star${s.rating > 1 ? "s" : ""}`);
  if (s.label) parts.push(`${s.label} label`);
  if (s.edited) parts.push("edited");
  return parts.join(", ");
}

// ---------- the timeline (Library tab) ----------

/** Columns of the timeline grid: pinch changes them, as in Apple Photos. */
export const MIN_COLS = 2;
export const MAX_COLS = 7;
export const DEFAULT_COLS = 4;
/** Height of a day's header row, in CSS pixels. */
export const DAY_HEADER = 40;

export type Row =
  | { kind: "day"; day: string; start: number; y: number; h: number }
  | { kind: "tiles"; day: string; start: number; count: number; y: number; h: number };

export interface Layout {
  rows: Row[];
  height: number;
  total: number;
  /** Each day's first position in the timeline, newest day first. */
  days: { day: string; start: number; count: number }[];
}

export function clampCols(n: number): number {
  return Math.min(MAX_COLS, Math.max(MIN_COLS, Math.round(n)));
}

/** The whole timeline laid out from the computer's day counts (`/api/timeline/days`), before a
 * single shot is fetched: a header row per day, then rows of `cols` square tiles across `width`. */
export function layout(days: [string, number][], cols: number, width: number): Layout {
  const tile = width / cols;
  const rows: Row[] = [];
  const out: Layout["days"] = [];
  let y = 0;
  let start = 0;
  for (const [day, count] of days) {
    out.push({ day, start, count });
    rows.push({ kind: "day", day, start, y, h: DAY_HEADER });
    y += DAY_HEADER;
    for (let i = 0; i < count; i += cols) {
      rows.push({ kind: "tiles", day, start: start + i, count: Math.min(cols, count - i), y, h: tile });
      y += tile;
    }
    start += count;
  }
  return { rows, height: y, total: start, days: out };
}

/** The first row whose bottom is below `y` (binary search: a library of 100 000 shots is ~25 000 rows). */
export function rowAt(l: Layout, y: number): number {
  let lo = 0;
  let hi = l.rows.length - 1;
  if (hi < 0) return 0;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    const r = l.rows[mid];
    if (r.y + r.h <= y) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** The rows drawn for a viewport from `top` to `bottom` (with `over` pixels either side). */
export function visible(l: Layout, top: number, bottom: number, over = 600): [number, number] {
  if (!l.rows.length) return [0, -1];
  return [rowAt(l, top - over), rowAt(l, bottom + over)];
}

/** Where the row holding shot `pos` starts (to keep the same shot on top when columns change). */
export function yOf(l: Layout, pos: number): number {
  let lo = 0;
  let hi = l.rows.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (l.rows[mid].start <= pos) lo = mid;
    else hi = mid - 1;
  }
  // A day's header and its first tiles share a start: land on the header.
  while (lo > 0 && l.rows[lo - 1].start === l.rows[lo].start && l.rows[lo - 1].kind === "day") lo--;
  return l.rows[lo]?.y ?? 0;
}

/** The day holding shot `pos`. */
export function dayOf(l: Layout, pos: number): Layout["days"][number] | undefined {
  let lo = 0;
  let hi = l.days.length - 1;
  if (hi < 0) return undefined;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (l.days[mid].start <= pos) lo = mid;
    else hi = mid - 1;
  }
  return l.days[lo];
}

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/** "Sat 8 Nov 2026" for "2026-11-08" (a day header). */
export function dayLabel(day: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);
  if (!m || day === "0000-00-00") return "Unknown date";
  const d = new Date(Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3])));
  return `${DAYS[d.getUTCDay()]} ${Number(m[3])} ${MONTHS[Number(m[2]) - 1].slice(0, 3)} ${m[1]}`;
}

/** "November 2026" for "2026-11-08" (the scrubber and the sticky header). */
export function monthLabel(day: string): string {
  const m = /^(\d{4})-(\d{2})/.exec(day);
  if (!m || day.startsWith("0000")) return "Unknown date";
  return `${MONTHS[Number(m[2]) - 1]} ${m[1]}`;
}

/** The months of a layout with where each starts, newest first (the scrubber's marks). */
export function months(l: Layout): { month: string; label: string; y: number }[] {
  const out: { month: string; label: string; y: number }[] = [];
  for (const r of l.rows) {
    if (r.kind !== "day") continue;
    const month = r.day.slice(0, 7);
    if (out[out.length - 1]?.month !== month) out.push({ month, label: monthLabel(r.day), y: r.y });
  }
  return out;
}

/** The scroll position for a finger at `frac` (0 top … 1 bottom) of the scrubber's track. */
export function scrubY(frac: number, height: number, viewport: number): number {
  return Math.round(Math.min(1, Math.max(0, frac)) * Math.max(0, height - viewport));
}

/** Columns after a pinch that has scaled by `scale` since it began at `start` columns (spread
 * fingers: bigger tiles, fewer columns). */
export function pinchCols(start: number, scale: number): number {
  if (!(scale > 0)) return clampCols(start);
  return clampCols(start / scale);
}

/** Drag-select: the positions from where the finger went down to where it is, at most `max`
 * of them, counted from the start (so dragging on never selects more than can be shared). */
export function dragRange(anchor: number, current: number, max: number): number[] {
  const step = current >= anchor ? 1 : -1;
  const out: number[] = [];
  for (let i = anchor; out.length < max; i += step) {
    out.push(i);
    if (i === current) break;
  }
  return out;
}

/** The pages to ask for so positions `from`..`to` are on the phone: start at the nearest known
 * cursor at or before `from` inside its day (else the day's start), and stop once `to` is covered. */
export function nextFetch(
  l: Layout,
  have: (pos: number) => boolean,
  cursors: Map<number, string>,
  from: number,
  to: number,
): { pos: number; at?: string; after?: string } | null {
  let first = -1;
  for (let p = Math.max(0, from); p <= Math.min(to, l.total - 1); p++) {
    if (!have(p)) {
      first = p;
      break;
    }
  }
  if (first < 0) return null;
  const day = dayOf(l, first);
  if (!day) return null;
  let best = day.start;
  for (const p of cursors.keys()) if (p > best && p <= first && p < day.start + day.count) best = p;
  // Everything from `best` to `first` is already here when it came from a cursor; from a day's start
  // we fetch the day from its top (the server has no offsets, only positions).
  return best === day.start ? { pos: best, at: day.day } : { pos: best, after: cursors.get(best) };
}

/** Where "picks only" is remembered: per paired phone, so a re-pair starts from the default. */
export function picksKey(device: string): string {
  return `shotseer.picks.${device}`;
}

/** Read the remembered choice: picks only unless this phone chose All. */
export function picksFrom(stored: string | null): boolean {
  return stored !== "all";
}

// ---------- the installed app ----------

/** Back with a swipe from the left edge (a Home Screen app has no browser back gesture). */
export const EDGE = 28;
export function swipeBack(dx: number, v: number, width: number): boolean {
  return dx > width / 3 || (v > 0.5 && dx > 20);
}

export type InstallRoute = "prompt" | "ios" | "in-app-ios" | "in-app-android" | null;

/** How this browser adds the app to the home screen (or null: installed, or no way). From
 * Rampset's install card: Chromium hands over a prompt; iOS is Share › Add to Home Screen in
 * Safari (and the other iOS browsers since 16.4); an app's built-in browser can't install at all. */
export function installRoute(env: { userAgent: string; maxTouchPoints: number; canPrompt: boolean; standalone: boolean }): InstallRoute {
  if (env.standalone) return null;
  const ua = env.userAgent;
  const inApp = /FBAN|FBAV|FB_IAB|Instagram|Line\/|LinkedInApp|Snapchat|TikTok|musical_ly|Bytedance|Twitter|MicroMessenger|Pinterest|GSA\//;
  const ios = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && env.maxTouchPoints > 1);
  const android = /Android/.test(ua);
  if (ios && (inApp.test(ua) || !/Safari\//.test(ua))) return "in-app-ios";
  if (android && (inApp.test(ua) || /; wv\)/.test(ua))) return "in-app-android";
  if (env.canPrompt) return "prompt";
  if (ios) return "ios";
  return null;
}

/** After the app comes back from the background: check the pairing again (a revoke shows at
 * once) after a few minutes away, and fetch the listings again once their signed picture
 * addresses are near their end (they last until the end of the next day, UTC). */
export const RECHECK_AFTER = 5 * 60_000;
export const RELOAD_AFTER = 12 * 3600_000;
export function onResume(hiddenFor: number, loadedFor: number): "nothing" | "check" | "reload" {
  if (loadedFor >= RELOAD_AFTER) return "reload";
  if (hiddenFor >= RECHECK_AFTER) return "check";
  return "nothing";
}
