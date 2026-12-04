import { keyOf } from "./keys";

export const fmtN =(n: number) => n.toLocaleString();
export const plural = (n: number, word: string) => `${fmtN(n)} ${word}${n === 1 ? "" : "s"}`;
export const fmtBytes = (b: number) =>
  b >= 1e12 ? `${(b / 1e12).toFixed(2)} TB` : b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`;
export const clone = <T>(o: T): T => JSON.parse(JSON.stringify(o));

/** "2026-11-08 Fiesta del Sol" → { date: "Sunday 8 November 2026", event: "Fiesta del Sol", iso } */
export function dayName(folder: string, long = true) {
  const m = /^(\d{4}-\d{2}-\d{2})[ _-]*(.*)$/.exec(folder);
  if (!m) return { date: folder, event: "", iso: "" };
  const d = new Date(m[1] + "T00:00:00");
  const date = d.toLocaleDateString(undefined, long
    ? { weekday: "long", day: "numeric", month: "long", year: "numeric" }
    : { weekday: "short", day: "numeric", month: "short" });
  return { date, event: m[2], iso: m[1] };
}

/** "C:\\Users\\me\\Pictures\\Siftshot" → "…\\Pictures\\Siftshot" */
export function shortPath(p: string) {
  const sep = p.includes("\\") ? "\\" : "/";
  const parts = p.split(/[\\/]/).filter(Boolean);
  return parts.length <= 3 ? p : `…${sep}${parts.slice(-2).join(sep)}`;
}

export function chipPath(base: string, name: string | undefined) {
  const n = (name || "").replace(/[<>:"/\\|?*]/g, "").trim();
  return n ? `${base} ${n}` : base;
}

export const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

export function groupBy<T, K>(arr: T[], f: (x: T) => K) {
  const m = new Map<K, T[]>();
  for (const x of arr) { const k = f(x); if (!m.has(k)) m.set(k, []); m.get(k)!.push(x); }
  return m;
}

export const LAYOUTS: [string, string][] = [
  ["{year}/{date}", "2026 / 2026-11-08"],
  ["{date}", "2026-11-08"],
  ["{year}/{month}/{date}", "2026 / 11 / 2026-11-08"],
  ["{year}/{month}", "2026 / 11"],
];

export const store = {
  get<T>(k: string, d: T): T { try { const v = localStorage.getItem(k); return v == null ? d : JSON.parse(v); } catch { return d; } },
  set(k: string, v: unknown) { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* private mode */ } },
};

const PLATFORMS = [["Windows", "windows"], ["Mac", "mac"]] as const;
export const platform: "windows" | "mac" | "linux" = PLATFORMS.find(([ua]) => navigator.userAgent.includes(ua))?.[1] ?? "linux";

/** Every word that differs by OS, in one table (M11): add a word here, never a `platform ===` in a view. */
const OS_WORDS = {
  mac: {
    reveal: "Show in Finder", fileManager: "Finder", share: true, alt: "⌥", trash: "Trash", tray: "menu bar", thisComputer: "this Mac", mod: "⌘",
    openAtLogin: "Open at login", openAtLoginLong: "Open at login",
    loginNeedsInstall: "Move Siftshot to Applications first: only an installed copy can open at login.",
    quitHint: "Quit any time with ⌘Q or from the menu bar icon.",
  },
  windows: {
    reveal: "Show in File Explorer", fileManager: "File Explorer", share: true, alt: "Alt", trash: "Recycle Bin", tray: "tray", thisComputer: "this PC", mod: "Ctrl",
    openAtLogin: "Start with Windows", openAtLoginLong: "Start with Windows (in the tray)",
    loginNeedsInstall: "Only the installed Siftshot can start with your computer.",
    quitHint: "Quit any time from the icon's menu or File › Quit Siftshot.",
  },
  linux: {
    reveal: "Show in folder", fileManager: "the file manager", share: false, alt: "Alt", trash: "Trash", tray: "tray", thisComputer: "this computer", mod: "Ctrl",
    openAtLogin: "Start at login", openAtLoginLong: "Start at login (in the tray)",
    loginNeedsInstall: "Only the installed Siftshot can start with your computer.",
    quitHint: "Quit any time from the icon's menu or File › Quit Siftshot.",
  },
} as const;
export const os = OS_WORDS[platform];

/** What a flag is called, on screen and to a screen reader. */
export const FLAG_WORDS: Record<"pick" | "reject" | "none", string> = { pick: "Pick", reject: "Rejected", none: "Unflagged" };

/** "No spots", "1 spot", "3 spots": a count's sentence from its three forms. */
export const countSentence = (n: number, none: string, one: string, many: (n: string) => string) => (n === 0 ? none : n === 1 ? one : many(fmtN(n)));

/** Lightroom's colour labels, as shown on tiles and in the loupe. */
export const LABEL_COLORS: Record<string, string> = {
  Red: "oklch(0.62 0.2 25)", Yellow: "oklch(0.85 0.16 95)", Green: "oklch(0.7 0.17 145)", Blue: "oklch(0.62 0.15 250)", Purple: "oklch(0.6 0.17 305)",
};
export const stars = (n: number) => "★".repeat(n);

/** A shortcut's key as this platform writes it ("Ctrl+," / "⌘,"), from the table in keys.ts. */
export const kbd = (id: string) => keyOf(id, platform === "mac");
