// Every keyboard shortcut, in one table: the app's key handling, its hint bars, the help overlay
// (Ctrl/⌘+/) and the website's shortcuts page (site/shortcuts.html, written by
// scripts/shortcuts-page.ts) all come from here. Defaults follow Lightroom Classic.
//
// Plain data with no imports, so node can read it for the website page.
// Components supply what a shortcut does with `bind({ id: handler })`; App dispatches.

export type Scope = "global" | "grid" | "photo" | "loupe" | "develop" | "import" | "tethered";

export const SCOPES: { id: Scope; title: string; note?: string }[] = [
  { id: "global", title: "Anywhere" },
  { id: "grid", title: "Grid" },
  { id: "photo", title: "Flag, rate and label", note: "In the grid (the selected photo) and in the loupe. With Caps Lock on, each of these also goes to the next photo, as in Lightroom." },
  { id: "loupe", title: "Loupe" },
  { id: "develop", title: "Edit (develop)" },
  { id: "import", title: "Import" },
  { id: "tethered", title: "Tethered shooting", note: "While siftshot is receiving from a camera." },
];

/**
 * One key combination. `key` is `KeyboardEvent.key` lower-cased; `code` (layout-independent) wins if set.
 * `native`: the browser does it (a focused tile's Space): listed, never dispatched.
 */
export type Combo = { key?: string; code?: string; mod?: boolean; shift?: boolean | "any"; alt?: boolean; native?: boolean };

export type Shortcut = {
  id: string;
  scope: Scope;
  /** What it does, for the help overlay and the website. */
  label: string;
  /** A word or two for hint bars. */
  hint?: string;
  combos: Combo[];
  /** Shown instead of the combos (a range like "0 – 5"); `mod+`, `shift+`, `alt+` prefixes are formatted per platform. */
  show?: string[];
};

const digits = (from: number, to: number, shift = false, numpad = !shift): Combo[] =>
  Array.from({ length: to - from + 1 }, (_, i) => from + i).flatMap((n) => [
    { code: `Digit${n}`, shift },
    ...(numpad ? [{ code: `Numpad${n}`, shift }] : []),
  ]);

// Order matters only where two entries share keys: the first whose scope is active and whose
// handler takes the key wins (tethered Space before the grid's).
export const SHORTCUTS: Shortcut[] = [
  // ---- tethered ----
  { id: "new-segment", scope: "tethered", label: "Start a new segment (the next numbered sub-folder); Lightroom's Ctrl/⌘+Shift+T", hint: "new segment",
    combos: [{ key: " ", shift: "any" }, { key: "t", mod: true, shift: true }] },

  // ---- anywhere ----
  { id: "help", scope: "global", label: "Show these keyboard shortcuts", hint: "shortcuts", combos: [{ key: "/", mod: true, shift: "any" }] },
  { id: "undo", scope: "global", label: "Undo the last flag, rating, label or edit", hint: "undo", combos: [{ key: "z", mod: true }] },
  { id: "panels", scope: "global", label: "Hide or show the side panels", hint: "panels", combos: [{ key: "tab" }] },
  { id: "fullscreen", scope: "global", label: "Full screen on or off", hint: "full screen", combos: [{ key: "f" }] },
  { id: "export", scope: "global", label: "Export the selected photo (JPEG, to your exports folder)", hint: "export", combos: [{ key: "e", mod: true, shift: true }] },
  { id: "settings", scope: "global", label: "Settings", combos: [{ key: ",", mod: true }] },
  { id: "back", scope: "global", label: "Back", combos: [{ key: "arrowleft", alt: true }, { key: "backspace" }] },
  { id: "forward", scope: "global", label: "Forward", combos: [{ key: "arrowright", alt: true }] },

  // ---- grid ----
  { id: "move", scope: "grid", label: "Select the photo left, right, above or below", hint: "move",
    combos: [{ key: "arrowleft" }, { key: "arrowright" }, { key: "arrowup" }, { key: "arrowdown" }], show: ["← → ↑ ↓"] },
  { id: "loupe", scope: "grid", label: "Open the selected photo in the loupe (while tethered Space starts a segment instead)", hint: "view",
    combos: [{ key: " ", native: true }, { key: "enter" }, { key: "e" }] },
  { id: "bursts", scope: "grid", label: "Show every frame of every burst, or collapse them again", hint: "bursts", combos: [{ key: "s" }] },
  { id: "bigger", scope: "grid", label: "Bigger thumbnails", combos: [{ key: "=", mod: true, shift: "any" }, { key: "+", mod: true, shift: "any" }, { key: "=" }], show: ["mod+=", "="] },
  { id: "smaller", scope: "grid", label: "Smaller thumbnails", combos: [{ key: "-", mod: true }, { key: "-" }], show: ["mod+-", "-"] },

  // ---- flag, rate, label ----
  { id: "pick", scope: "photo", label: "Flag as a pick (again: clear it)", hint: "pick", combos: [{ key: "p" }] },
  { id: "reject", scope: "photo", label: "Flag as a reject (again: clear it)", hint: "reject", combos: [{ key: "x" }] },
  { id: "unflag", scope: "photo", label: "Remove the flag", hint: "clear", combos: [{ key: "u" }] },
  { id: "pick-next", scope: "photo", label: "Pick and go to the next photo", combos: [{ key: "p", shift: true }] },
  { id: "reject-next", scope: "photo", label: "Reject and go to the next photo", combos: [{ key: "x", shift: true }] },
  { id: "unflag-next", scope: "photo", label: "Remove the flag and go to the next photo", combos: [{ key: "u", shift: true }] },
  { id: "flag-toggle", scope: "photo", label: "Pick, or remove the flag", combos: [{ code: "Backquote" }] },
  { id: "flag-up", scope: "photo", label: "Raise the flag (reject → none → pick)", combos: [{ key: "arrowup", mod: true }] },
  { id: "flag-down", scope: "photo", label: "Lower the flag (pick → none → reject)", combos: [{ key: "arrowdown", mod: true }] },
  { id: "rate", scope: "photo", label: "Set the star rating (0 removes it)", hint: "stars", combos: digits(0, 5), show: ["0 – 5"] },
  { id: "rate-next", scope: "photo", label: "Set the star rating and go to the next photo", combos: digits(0, 5, true), show: ["shift+0 – 5"] },
  { id: "rate-up", scope: "photo", label: "One star more", combos: [{ key: "]" }] },
  { id: "rate-down", scope: "photo", label: "One star less", combos: [{ key: "[" }] },
  { id: "label", scope: "photo", label: "Colour label: 6 red, 7 yellow, 8 green, 9 blue (again: remove it)", hint: "label", combos: digits(6, 9), show: ["6 – 9"] },
  { id: "label-next", scope: "photo", label: "Colour label and go to the next photo", combos: digits(6, 9, true), show: ["shift+6 – 9"] },

  // ---- loupe ----
  { id: "grid", scope: "loupe", label: "Back to the grid (Esc first leaves zoom, crop or Edit)", hint: "grid", combos: [{ key: "g" }, { key: "escape" }] },
  { id: "prev", scope: "loupe", label: "Previous photo", combos: [{ key: "arrowleft" }] },
  { id: "next", scope: "loupe", label: "Next photo", combos: [{ key: "arrowright" }] },
  { id: "zoom", scope: "loupe", label: "Zoom to 100% and back (or click the photo)", hint: "zoom", combos: [{ key: "z" }] },
  { id: "develop", scope: "loupe", label: "Edit (develop) panel on or off", hint: "edit", combos: [{ key: "d" }, { key: "e" }] },
  { id: "filmstrip", scope: "loupe", label: "Show or hide the filmstrip", hint: "filmstrip", combos: [{ key: "f6" }] },

  // ---- develop ----
  { id: "crop", scope: "develop", label: "Crop and straighten (opens Edit)", hint: "crop", combos: [{ key: "r" }] },
  { id: "before", scope: "develop", label: "Before: show the photo unedited (again: back to the edit)", hint: "before", combos: [{ key: "\\" }] },
  { id: "copy-settings", scope: "develop", label: "Copy the photo's develop settings (light and colour)", hint: "copy", combos: [{ key: "c", mod: true, shift: true }] },
  { id: "paste-settings", scope: "develop", label: "Paste them onto this photo (its crop stays)", hint: "paste", combos: [{ key: "v", mod: true, shift: true }] },

  // ---- import ----
  { id: "import-toggle", scope: "import", label: "Tick or untick the photo for import", hint: "untick", combos: [{ key: "x" }] },
];

const byId = new Map(SHORTCUTS.map((s) => [s.id, s]));

// ---------- matching ----------

export function matches(c: Combo, e: KeyboardEvent): boolean {
  if (c.code ? c.code !== e.code : c.key !== e.key.toLowerCase()) return false;
  if (!!c.mod !== (e.ctrlKey || e.metaKey) || !!c.alt !== e.altKey) return false;
  return c.shift === "any" || !!c.shift === e.shiftKey;
}

// ---------- display ----------

const NAMES: Record<string, [string, string]> = {
  " ": ["Space", "Space"], arrowleft: ["←", "←"], arrowright: ["→", "→"], arrowup: ["↑", "↑"], arrowdown: ["↓", "↓"],
  escape: ["Esc", "Esc"], backspace: ["Backspace", "⌫"], enter: ["Enter", "Return"], tab: ["Tab", "Tab"],
  Backquote: ["`", "`"],
};

function part(k: string, mac: boolean) {
  const n = NAMES[k];
  if (n) return n[mac ? 1 : 0];
  const d = /^(?:Digit|Numpad)(\d)$/.exec(k);
  if (d) return d[1];
  return k.length === 1 ? k.toUpperCase() : k.toUpperCase().replace(/^F(\d+)$/, "F$1");
}

/** One combination as people write it: "Ctrl+Shift+T" / "⇧⌘T". */
export function comboText(c: Combo, mac: boolean): string {
  const key = part(c.code ?? c.key ?? "", mac);
  if (mac) return `${c.alt ? "⌥" : ""}${c.shift === true ? "⇧" : ""}${c.mod ? "⌘" : ""}${key}`;
  return [c.mod && "Ctrl", c.alt && "Alt", c.shift === true && "Shift", key].filter(Boolean).join("+");
}

/** A shortcut's keys as people write them, e.g. ["G", "Esc"]. */
export function keysOf(s: Shortcut, mac: boolean): string[] {
  if (!s.show) return [...new Set(s.combos.map((c) => comboText(c, mac)))];
  return s.show.map((t) => {
    const m = /^((?:mod\+|shift\+|alt\+)*)(.*)$/.exec(t)!;
    const has = (p: string) => m[1].includes(p);
    return mac
      ? `${has("alt") ? "⌥" : ""}${has("shift") ? "⇧" : ""}${has("mod") ? "⌘" : ""}${m[2]}`
      : [has("mod") && "Ctrl", has("alt") && "Alt", has("shift") && "Shift", m[2]].filter(Boolean).join("+");
  });
}

/** The first key of a shortcut, for buttons and menus ("G", "Ctrl+,"). */
export function keyOf(id: string, mac: boolean): string {
  const s = byId.get(id);
  return s ? keysOf(s, mac)[0] : "";
}

export function shortcut(id: string): Shortcut | undefined {
  return byId.get(id);
}

// ---------- what the keys do ----------

/** Return `false` to pass the key on (nothing to act on here). */
export type Handler = (e: KeyboardEvent) => boolean | void;
const handlers = new Map<string, Handler[]>();

/** Supply handlers by shortcut id; returns the unbind function (use as a `$effect`/`onMount` cleanup). */
export function bind(map: Record<string, Handler>): () => void {
  for (const [id, h] of Object.entries(map)) {
    if (!byId.has(id)) throw new Error(`no shortcut "${id}" in keys.ts`);
    handlers.set(id, [...(handlers.get(id) ?? []), h]);
  }
  return () => { for (const [id, h] of Object.entries(map)) handlers.set(id, (handlers.get(id) ?? []).filter((x) => x !== h)); };
}

/** Run a shortcut's handlers (newest first) until one takes it. */
export function run(id: string, e: KeyboardEvent): boolean {
  for (const h of [...(handlers.get(id) ?? [])].reverse()) if (h(e) !== false) return true;
  return false;
}

/** Act on a key press: the first shortcut that matches, is active and is taken. */
export function dispatch(e: KeyboardEvent, active: (s: Scope) => boolean): boolean {
  for (const s of SHORTCUTS) {
    if (!active(s.scope) || !s.combos.some((c) => !c.native && matches(c, e))) continue;
    if (run(s.id, e)) { e.preventDefault(); return true; }
  }
  return false;
}
