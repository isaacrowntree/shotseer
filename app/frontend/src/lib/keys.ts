// Every keyboard shortcut, in one table: the app's key handling, its hint bars, the help overlay
// (Ctrl/⌘+/) and the website's shortcuts page (site/shortcuts.html, written by
// scripts/shortcuts-page.ts) all come from here. Defaults follow Lightroom Classic.
//
// Plain data with no imports, so node can read it for the website page.
// Components supply what a shortcut does with `bind({ id: handler })`; App dispatches.

export type Scope = "video" | "global" | "grid" | "photo" | "loupe" | "compare" | "develop" | "import" | "tethered";

export const SCOPES: { id: Scope; title: string; note?: string }[] = [
  { id: "global", title: "Anywhere", note: "On the Mac, ⌘ is the modifier (Control-click is the context menu)." },
  { id: "grid", title: "Grid", note: "Click selects, Ctrl-click (⌘-click on the Mac) adds or removes one, Shift-click selects a range; double-click opens." },
  { id: "photo", title: "Flag, rate and label", note: "In the grid (every selected photo) and in the loupe. With Auto-advance on (the button in the day toolbar and the loupe) or Caps Lock on, each of these also goes to the next photo, as in Lightroom." },
  { id: "loupe", title: "Loupe" },
  { id: "compare", title: "Compare and Survey", note: "Choosing within a burst or a selection: the Select on the left, the Candidate on the right, zoom and position shared." },
  { id: "develop", title: "Edit (develop)" },
  { id: "video", title: "Video player", note: "While the player has focus. 0 – 5 rate the clip and Shift+0 – 5 rate it and go on, as for photos; ← → still go to the previous or next shot." },
  { id: "import", title: "Import" },
  { id: "tethered", title: "Tethered shooting", note: "While shotseer is receiving from a camera." },
];

/**
 * One key combination. `key` is `KeyboardEvent.key` lower-cased; `code` (layout-independent) wins if set.
 * `mod` is Ctrl on Windows and Linux and ⌘ on the Mac (never Control there: Control-click is the context
 * menu and Control+letters are text editing). `mac`: only on the Mac (true) or only elsewhere (false).
 * `native`: the browser does it: listed, never dispatched.
 */
export type Combo = { key?: string; code?: string; mod?: boolean; ctrl?: boolean; shift?: boolean | "any"; alt?: boolean; mac?: boolean; native?: boolean };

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
// handler takes the key wins (a focused player's keys first, then tethered Space before the loupe's).
export const SHORTCUTS: Shortcut[] = [
  // ---- video player (focused) ----
  { id: "video-play", scope: "video", label: "Play or pause", combos: [{ key: " " }, { key: "k" }] },
  { id: "video-back", scope: "video", label: "Back 5 seconds", combos: [{ key: "j" }] },
  { id: "video-forward", scope: "video", label: "Forward 5 seconds", combos: [{ key: "l" }] },
  { id: "video-frame-back", scope: "video", label: "One frame back", combos: [{ key: "," }] },
  { id: "video-frame-next", scope: "video", label: "One frame on", combos: [{ key: "." }] },
  { id: "video-slower", scope: "video", label: "Slower", combos: [{ code: "Comma", shift: true }] },
  { id: "video-faster", scope: "video", label: "Faster", combos: [{ code: "Period", shift: true }] },
  { id: "video-skip-back", scope: "video", label: "Back 10 seconds", combos: [{ key: "arrowleft", shift: true }] },
  { id: "video-skip-forward", scope: "video", label: "Forward 10 seconds", combos: [{ key: "arrowright", shift: true }] },
  { id: "video-start", scope: "video", label: "Start of the clip", combos: [{ key: "home" }] },
  { id: "video-end", scope: "video", label: "End of the clip", combos: [{ key: "end" }] },
  { id: "video-mute", scope: "video", label: "Sound off or on", combos: [{ key: "m" }] },
  { id: "video-louder", scope: "video", label: "Louder", combos: [{ key: "arrowup" }] },
  { id: "video-quieter", scope: "video", label: "Quieter", combos: [{ key: "arrowdown" }] },

  // ---- tethered ----
  { id: "new-segment", scope: "tethered", label: "Start a new segment (the next numbered sub-folder); Lightroom's Ctrl/⌘+Shift+T", hint: "new segment",
    combos: [{ key: " ", shift: "any" }, { key: "t", mod: true, shift: true }] },

  // ---- anywhere ----
  // Stream F (J13-09): F1 (Windows, Linux) and ? as well, where people look for help.
  { id: "help", scope: "global", label: "Show these keyboard shortcuts", hint: "shortcuts", combos: [{ key: "/", mod: true, shift: "any" }, { key: "f1", mac: false }, { key: "?", shift: "any" }] },
  { id: "undo", scope: "global", label: "Undo the last flag, rating, label or edit", hint: "undo", combos: [{ key: "z", mod: true }] },
  { id: "redo", scope: "global", label: "Redo what was undone", hint: "redo",
    combos: [{ key: "z", mod: true, shift: true, mac: true }, { key: "y", mod: true, mac: false }, { key: "z", mod: true, shift: true, mac: false }] },
  { id: "sidebar", scope: "global", label: "Hide or show the left panel (sidebar)", hint: "sidebar", combos: [{ key: "f7" }] },
  { id: "panels", scope: "global", label: "Hide or show the right panel (Edit, import details)", hint: "panel", combos: [{ key: "f8" }] },
  { id: "fullscreen", scope: "global", label: "Full screen on or off", hint: "full screen", combos: [{ key: "f" }] },
  { id: "grid", scope: "global", label: "Grid", hint: "grid", combos: [{ key: "g" }] },
  { id: "loupe", scope: "global", label: "Loupe: the selected photo large (from Edit: back to the plain loupe)", hint: "loupe", combos: [{ key: "e" }] },
  { id: "develop", scope: "global", label: "Edit (develop) the selected photo (again: back to the loupe)", hint: "edit", combos: [{ key: "d" }] },
  { id: "crop", scope: "global", label: "Crop and straighten (opens Edit; again: done)", hint: "crop", combos: [{ key: "r" }] },
  { id: "zoom", scope: "global", label: "Zoom: Fit and the chosen level (1:1 unless the zoom menu says otherwise) about the middle; or click the photo to zoom about that point", hint: "zoom", combos: [{ key: "z" }] },
  { id: "escape", scope: "global", label: "Step back: out of zoom, then crop or Edit, then the loupe, then full screen (an open dialog first)", hint: "back",
    combos: [{ key: "escape" }] },
  { id: "export", scope: "global", label: "Export the selected photos: size, name, metadata, where to (the Export sheet)", hint: "export", combos: [{ key: "e", mod: true, shift: true }] },
  { id: "reveal", scope: "global", label: "Show the selected photo's file (the RAW) in File Explorer / Finder", combos: [{ key: "r", mod: true }] },
  { id: "settings", scope: "global", label: "Settings", combos: [{ key: ",", mod: true }] },
  // Stream DESKUI: the phone library's badge (reachable from this network or from anywhere) and its on/off switch.
  { id: "phone-reach", scope: "global", label: "Phone library: show where it can be reached from, with its on/off switch", hint: "phone", combos: [{ key: "l", mod: true, shift: true }] },
  // Stream F (J13-06): the card toast's "Import it" and File ▸ Import from Card… (Lightroom's key).
  { id: "import", scope: "global", label: "Import from the camera card", hint: "import", combos: [{ key: "i", mod: true, shift: true }] },
  { id: "find", scope: "global", label: "Search the library (shows the sidebar if it's hidden)", hint: "search", combos: [{ key: "f", mod: true }] },
  { id: "keywords", scope: "global", label: "Keywords for the selected photos (add, remove, suggestions)", hint: "keywords", combos: [{ key: "k", mod: true }] },
  // Stream UICLUB (ADR 0028): the Looks sheet for the selection (Club, Club soft, Natural, yours), applied in the background.
  { id: "apply-look", scope: "global", label: "Apply a look to the selected photos (Club, Natural, yours; one undo step), or to the loupe's photo", hint: "look", combos: [{ key: "y", mod: true, shift: true }] },
  { id: "copy-image", scope: "global", label: "Copy the selected photo as a picture, with its edit (to paste into another app)", combos: [{ key: "c", mod: true, native: true }] },
  { id: "back", scope: "global", label: "Back", combos: [{ key: "arrowleft", alt: true, mac: false }, { key: "[", mod: true, mac: true }] },
  { id: "forward", scope: "global", label: "Forward", combos: [{ key: "arrowright", alt: true, mac: false }, { key: "]", mod: true, mac: true }] },

  // ---- while cropping (before the loupe's and the flags' keys, which they share) ----
  { id: "crop-done", scope: "develop", label: "Crop: done (keep it)", hint: "done", combos: [{ key: "enter" }] },
  { id: "rotate-left", scope: "develop", label: "Rotate the photo 90° left", hint: "rotate left", combos: [{ key: "[", mod: true, alt: true }] },
  { id: "rotate-right", scope: "develop", label: "Rotate the photo 90° right", hint: "rotate right", combos: [{ key: "]", mod: true, alt: true }] },
  { id: "crop-swap", scope: "develop", label: "Crop: swap the frame between landscape and portrait", hint: "swap", combos: [{ key: "x" }] },
  { id: "crop-nudge", scope: "develop", label: "Crop: move the frame a little (Shift: further)",
    combos: [{ key: "arrowleft", shift: "any" }, { key: "arrowright", shift: "any" }, { key: "arrowup", shift: "any" }, { key: "arrowdown", shift: "any" }], show: ["← → ↑ ↓"] },

  // ---- Subjects and suggested edits (stream AIEDIT; [ ] and Delete are the Spot tool's, acting on marks while Subjects is on) ----
  { id: "subject-tool", scope: "develop", label: "Subjects: click the photo to mark a subject, drag to size it, drag a mark to move it (again: off)", hint: "subjects", combos: [{ key: "o" }] },
  { id: "hdr", scope: "develop", label: "HDR: show the photo's light above white on an HDR screen (again: as SDR)", hint: "hdr", combos: [{ key: "h", shift: true }] },
  { id: "suggestion-show", scope: "develop", label: "Suggested edit: show it (again: back to the photo's edit)", hint: "suggestion", combos: [{ key: "y" }] },
  { id: "suggestion-apply", scope: "develop", label: "Suggested edit: apply it (one undo step; your crop stays)", hint: "apply", combos: [{ key: "y", shift: true }] },

  // ---- Spot tool (J5-11; before the star keys, which [ ] share; Lightroom's Q, H and [ ]) ----
  { id: "spot-tool", scope: "develop", label: "Spot tool: click the photo to take out a speck, drag a spot to move it, its source to choose where it heals from (again: off)", hint: "spots", combos: [{ key: "q" }] },
  { id: "spot-overlay", scope: "develop", label: "Spot tool: hide or show the spots' circles", hint: "hide spots", combos: [{ key: "h" }] },
  { id: "spot-smaller", scope: "develop", label: "Spot tool: smaller spot (the selected one, else the next one placed; or the scroll wheel). Subjects: the selected mark smaller", hint: "smaller", combos: [{ key: "[" }] },
  { id: "spot-bigger", scope: "develop", label: "Spot tool: bigger spot (the selected one, else the next one placed; or the scroll wheel). Subjects: the selected mark bigger", hint: "bigger", combos: [{ key: "]" }] },
  { id: "find-dust", scope: "develop", label: "Find dust spots: sensor dust on this photo found and healed (one undo step; also Photo › Find Dust Spots)", hint: "find dust", combos: [{ key: "q", shift: true }] },
  { id: "dust-visualize", scope: "develop", label: "Visualize spots: a high-contrast view in which dust stands out (again: back to the photo)", hint: "visualize", combos: [{ key: "a" }] },
  { id: "spot-delete", scope: "develop", label: "Spot tool: remove the selected spot; Subjects: the selected mark (never a photo)", hint: "remove spot", combos: [{ key: "delete" }, { key: "backspace" }] },

  // ---- grid ----
  { id: "move", scope: "grid", label: "Select the photo left, right, above or below", hint: "move",
    combos: [{ key: "arrowleft" }, { key: "arrowright" }, { key: "arrowup" }, { key: "arrowdown" }], show: ["← → ↑ ↓"] },
  { id: "extend", scope: "grid", label: "Add the photos left, right, above or below to the selection",
    combos: [{ key: "arrowleft", shift: true }, { key: "arrowright", shift: true }, { key: "arrowup", shift: true }, { key: "arrowdown", shift: true }], show: ["shift+← → ↑ ↓"] },
  { id: "first", scope: "grid", label: "Select the first photo", combos: [{ key: "home" }] },
  { id: "last", scope: "grid", label: "Select the last photo", combos: [{ key: "end" }] },
  { id: "select-all", scope: "grid", label: "Select every photo shown", combos: [{ key: "a", mod: true }] },
  { id: "select-none", scope: "grid", label: "Select none", combos: [{ key: "d", mod: true }] },
  { id: "open", scope: "grid", label: "Open the selected photo in the loupe (while tethered Space starts a segment instead)", hint: "view",
    combos: [{ key: " " }, { key: "enter" }] },
  { id: "bursts", scope: "grid", label: "Open or close the selected stack (a burst, a bracket, yours)", hint: "stack", combos: [{ key: "s" }] },
  { id: "bursts-all", scope: "grid", label: "Open every stack in the day, or close them all again", combos: [{ key: "s", shift: true }] },
  { id: "stack", scope: "grid", label: "Stack the selected photos (the focused one on top)", hint: "stack", combos: [{ key: "g", mod: true }] },
  { id: "unstack", scope: "grid", label: "Take the selected photos out of their stack", combos: [{ key: "g", mod: true, shift: true }] },
  { id: "compare", scope: "global", label: "Compare: the selected stack or photos side by side (Lightroom's C)", hint: "compare", combos: [{ key: "c" }] },
  { id: "survey", scope: "global", label: "Survey: every frame of the stack or selection at once (Lightroom's N)", hint: "survey", combos: [{ key: "n" }] },
  { id: "bigger", scope: "grid", label: "Bigger thumbnails", combos: [{ key: "=", mod: true, shift: "any" }, { key: "+", mod: true, shift: "any" }, { key: "=" }], show: ["mod+=", "="] },
  { id: "smaller", scope: "grid", label: "Smaller thumbnails", combos: [{ key: "-", mod: true }, { key: "-" }], show: ["mod+-", "-"] },

  // ---- compare and survey (stream E; before the mark keys: Shift+P here keeps only the candidate) ----
  { id: "compare-prev", scope: "compare", label: "Previous candidate", combos: [{ key: "arrowleft" }] },
  { id: "compare-next", scope: "compare", label: "Next candidate", combos: [{ key: "arrowright" }] },
  { id: "compare-lights", scope: "compare", label: "Lights: dim everything but the frames, then only the frames, then back (as in the loupe)", hint: "lights", combos: [{ key: "l" }] },
  { id: "compare-swap", scope: "compare", label: "Make the candidate the Select (the one to beat)", hint: "make select", combos: [{ key: "arrowup" }] },
  { id: "compare-flip", scope: "compare", label: "Before/after: the Select and the Candidate in one place, flipped (again: back)", hint: "flip", combos: [{ key: "\\" }] },
  { id: "compare-keep", scope: "compare", label: "Pick the candidate and reject the rest of the set (one undo step)", hint: "keep only this", combos: [{ key: "p", shift: true }] },
  { id: "compare-drop", scope: "compare", label: "Survey: leave the focused frame out of the survey", combos: [{ key: "delete" }] },

  // ---- flag, rate, label ----
  { id: "pick", scope: "photo", label: "Flag as a pick (U clears it)", hint: "pick", combos: [{ key: "p" }] },
  { id: "reject", scope: "photo", label: "Flag as a reject (U clears it)", hint: "reject", combos: [{ key: "x" }] },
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
  { id: "prev", scope: "loupe", label: "Previous photo", hint: "previous", combos: [{ key: "arrowleft" }] },
  { id: "next", scope: "loupe", label: "Next photo", hint: "next", combos: [{ key: "arrowright" }] },
  { id: "zoom-space", scope: "loupe", label: "Zoom between Fit and the chosen level (as Z); in Edit, hold Space and drag to move around the photo (while tethered Space starts a segment)", combos: [{ key: " " }] },
  // Stream DESKUI: Lightroom's Ctrl/⌘ + = and −, through Fit, Fill, 50%, 1:1, 2:1, 3:1 (in the grid they size the thumbnails).
  { id: "zoom-in", scope: "loupe", label: "Zoom in a level (Fit, Fill, 50%, 1:1, 2:1, 3:1); pinch or Ctrl/⌘-scroll zooms smoothly about the pointer", hint: "zoom in",
    combos: [{ key: "=", mod: true, shift: "any" }, { key: "+", mod: true, shift: "any" }], show: ["mod+="] },
  { id: "zoom-out", scope: "loupe", label: "Zoom out a level", hint: "zoom out", combos: [{ key: "-", mod: true }], show: ["mod+-"] },
  { id: "filmstrip", scope: "loupe", label: "Show or hide the filmstrip", hint: "filmstrip", combos: [{ key: "f6" }] },
  // Safelight: Lightroom's L and I (a focused player's L, forward 5 s, comes first: the video scope is above).
  { id: "loupe-lights", scope: "loupe", label: "Lights: dim everything but the photo (the sidebar and title bar too), then only the photo, then back (Lightroom's L); flags and stars still show briefly in the middle", hint: "lights", combos: [{ key: "l" }] },
  // Lightroom's Ctrl/⌘+0 (the Histogram panel) and J (clipping shown on the photo).
  { id: "histogram", scope: "loupe", label: "Show or hide the histogram (the top of the right panel, as Lightroom's; also View › Histogram)", hint: "histogram", combos: [{ code: "Digit0", mod: true }, { code: "Numpad0", mod: true }], show: ["mod+0"] },
  { id: "clipping", scope: "loupe", label: "Show clipping on the photo: highlights red, shadows blue (again: off)", hint: "clipping", combos: [{ key: "j" }] },
  { id: "loupe-info", scope: "loupe", label: "Info over the photo: file name, shutter, aperture, ISO, focal length (Lightroom's I)", hint: "info", combos: [{ key: "i" }] },

  // ---- develop ----
  { id: "before", scope: "develop", label: "Before: show the photo unedited (again: back to the edit)", hint: "before", combos: [{ key: "\\" }] },
  { id: "copy-settings", scope: "develop", label: "Copy the photo's edit, choosing which tools", hint: "copy", combos: [{ key: "c", mod: true, shift: true }] },
  { id: "paste-settings", scope: "develop", label: "Paste the copied tools onto this photo, or onto every selected photo", hint: "paste", combos: [{ key: "v", mod: true, shift: true }] },
  { id: "reset", scope: "develop", label: "Reset light, colour, crop and straighten (dust spots and the lens choice stay)", combos: [{ key: "r", mod: true, shift: true }] },

  // ---- import ----
  { id: "import-toggle", scope: "import", label: "Tick or untick the selected photos for import", hint: "untick", combos: [{ key: "x" }] },
];

const byId = new Map(SHORTCUTS.map((s) => [s.id, s]));

// ---------- matching ----------

/** The Mac: ⌘ is the modifier and the keys read ⌘/⌥/⇧. (Node, for the website page, is never a Mac.) */
export const MAC = typeof navigator !== "undefined" && /Mac/.test(navigator.userAgent ?? "") && !/Windows/.test(navigator.userAgent ?? "");

/**
 * WCAG 2.1.4: with single-key shortcuts off (Settings), every shortcut that is just a character key
 * (letters, digits, punctuation: no modifier) needs Alt (⌥) too. On by default (Lightroom's keys).
 */
let singleKeys = true;
export function setSingleKeys(on: boolean) { singleKeys = on; }
export function singleKeysOn() { return singleKeys; }

/** The physical key a one-character key name is on (US layout), for keys typed with Alt/⌥: ⌥P is "π". */
const PUNCT: Record<string, string> = {
  "\\": "Backslash", "[": "BracketLeft", "]": "BracketRight", "=": "Equal", "+": "Equal", "-": "Minus", "/": "Slash",
  ",": "Comma", ".": "Period", ";": "Semicolon", "'": "Quote", "`": "Backquote",
};
function codeOf(key: string): string | null {
  if (/^[a-z]$/.test(key)) return `Key${key.toUpperCase()}`;
  if (/^[0-9]$/.test(key)) return `Digit${key}`;
  return PUNCT[key] ?? null;
}
/** A character key: what WCAG 2.1.4 is about (not Space, arrows, Esc, Enter, F-keys). */
const isCharacter = (c: Combo) => c.code ? /^(Digit|Numpad|Key)|^Backquote$/.test(c.code) : !!c.key && c.key.length === 1 && c.key !== " ";
/** The combo as this platform and the single-key setting want it pressed. */
function effective(c: Combo): Combo {
  return !singleKeys && !c.mod && !c.ctrl && !c.alt && isCharacter(c) ? { ...c, alt: true } : c;
}

/** A punctuation key: its character matters (`[ ] \ =`), wherever the layout puts it. */
const isPunct = (k?: string) => !!k && k.length === 1 && !/[a-z0-9 ]/.test(k);

/**
 * Does the key press `e` match `c`? Digits and named codes match the physical key (`e.code`), so they
 * work with any layout and with Shift; letters match the character (`e.key`, so P is where the layout's P
 * is), or, with Alt/⌥ held, the physical key (⌥P types "π" on the Mac); punctuation matches the character
 * however it was typed: on German or Nordic layouts `[ ] \` need AltGr (Ctrl+Alt on Windows, ⌥ on the
 * Mac), which then doesn't count as a modifier.
 */
export function matches(c: Combo, e: KeyboardEvent, mac = MAC): boolean {
  if (c.mac !== undefined && c.mac !== mac) return false;
  c = effective(c);
  const k = e.key.toLowerCase();
  let typedWithAltGr = false;
  if (c.code) { if (c.code !== e.code) return false; }
  else if (c.key === k) {
    typedWithAltGr = isPunct(c.key) && !c.alt && !c.mod
      && (mac ? e.altKey && !e.metaKey : (e.ctrlKey && e.altKey) || !!e.getModifierState?.("AltGraph"));
  } else if (!(e.altKey && !!c.key && codeOf(c.key) === e.code)) return false;
  const shiftOk = c.shift === "any" || !!c.shift === e.shiftKey;
  if (typedWithAltGr) return shiftOk;
  // "mod" is ⌘ on the Mac and Ctrl elsewhere; the other one must be up (M23: Control isn't ⌘ on the Mac).
  const modKey = mac ? e.metaKey : e.ctrlKey, other = mac ? e.ctrlKey : e.metaKey;
  if (!!c.mod !== modKey || other !== (mac && !!c.ctrl) || !!c.alt !== e.altKey) return false;
  return shiftOk;
}

// ---------- display ----------

const NAMES: Record<string, [string, string]> = {
  " ": ["Space", "Space"], arrowleft: ["←", "←"], arrowright: ["→", "→"], arrowup: ["↑", "↑"], arrowdown: ["↓", "↓"],
  escape: ["Esc", "Esc"], backspace: ["Backspace", "⌫"], enter: ["Enter", "Return"], tab: ["Tab", "Tab"],
  Backquote: ["`", "`"], home: ["Home", "Home"], end: ["End", "End"], Comma: [",", ","], Period: [".", "."],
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

/** A shortcut's keys as people write them on this platform, e.g. ["G", "Esc"] (with Alt/⌥ added while
 *  single-key shortcuts are off). */
export function keysOf(s: Shortcut, mac: boolean): string[] {
  const combos = s.combos.filter((c) => c.mac === undefined || c.mac === mac);
  if (!s.show) return [...new Set(combos.map((c) => comboText(effective(c), mac)))];
  const alt = combos.some((c) => effective(c).alt && !c.alt);
  return s.show.map((t) => {
    const m = /^((?:mod\+|shift\+|alt\+)*)(.*)$/.exec(t)!;
    const has = (p: string) => m[1].includes(p) || (p === "alt" && alt);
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

/**
 * Do what a shortcut does, as if its first key on this platform had been pressed: for menu items
 * (Edit ▸ Undo / Redo on the Mac call `perform("undo")`, M8) and buttons. False when nothing took it.
 */
export function perform(id: string): boolean {
  const s = byId.get(id);
  const c = s?.combos.find((x) => x.mac === undefined || x.mac === MAC);
  if (!s || !c) return false;
  const key = c.key ?? (c.code?.replace(/^(Digit|Numpad|Key)/, "").toLowerCase() ?? "");
  const e = new KeyboardEvent("keydown", {
    key: key.length === 1 ? key : key.replace(/^./, (x) => x.toUpperCase()).replace(/^Arrow(.)/, (_, x) => `Arrow${x.toUpperCase()}`),
    code: c.code ?? "", shiftKey: c.shift === true, altKey: !!c.alt, ctrlKey: MAC ? !!c.ctrl : !!c.mod, metaKey: MAC && !!c.mod, cancelable: true,
  });
  return run(id, e);
}
