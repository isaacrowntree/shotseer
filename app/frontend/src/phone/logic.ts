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
