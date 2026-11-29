// Unit tests for the key table's matching (src/lib/keys.ts): US, German and Mac ⌥ key events, the Mac's
// ⌘-only "mod" (M23), AltGr punctuation, the single-key switch (WCAG 2.1.4) and table sanity (no two
// shortcuts of one scope on the same key). Run by `cargo xtask check` (with the shortcuts page check).
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import ts from "typescript";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
const src = readFileSync(here("../src/lib/keys.ts"), "utf8");
const js = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText;
const K = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

/** A keydown as a browser reports it. */
const ev = (key, code, m = {}) => ({
  key, code, ctrlKey: !!m.ctrl, metaKey: !!m.meta, altKey: !!m.alt, shiftKey: !!m.shift, repeat: false,
  getModifierState: (s) => (s === "AltGraph" ? !!m.altGraph : false),
});
/** The ids that key press would reach in `scopes` (first match per scope order, as dispatch does). */
function hits(e, mac, scopes = ["global", "grid", "photo"]) {
  return K.SHORTCUTS.filter((s) => scopes.includes(s.scope) && s.combos.some((c) => !c.native && K.matches(c, e, mac))).map((s) => s.id);
}
let n = 0;
const t = (name, fn) => { fn(); n++; void name; };

t("US letters, digits and punctuation", () => {
  assert.deepEqual(hits(ev("p", "KeyP"), false), ["pick"]);
  assert.deepEqual(hits(ev("3", "Digit3"), false), ["rate"]);
  assert.deepEqual(hits(ev("#", "Digit3", { shift: true }), false), ["rate-next"]);
  assert.deepEqual(hits(ev("]", "BracketRight"), false), ["rate-up"]);
  assert.deepEqual(hits(ev("\\", "Backslash"), false, ["develop"]), ["before"]);
});

t("German layout: [ ] \\ come with AltGr (Ctrl+Alt on Windows), letters where the layout puts them", () => {
  assert.deepEqual(hits(ev("]", "Digit9", { ctrl: true, alt: true }), false), ["rate-up"]);
  assert.deepEqual(hits(ev("[", "Digit8", { altGraph: true, ctrl: true, alt: true }), false), ["rate-down"]);
  assert.deepEqual(hits(ev("\\", "Minus", { ctrl: true, alt: true }), false, ["develop"]), ["before"]);
  assert.deepEqual(hits(ev("z", "KeyY", { ctrl: true }), false), ["undo"], "QWERTZ: Ctrl+Z is on the Y key");
  assert.deepEqual(hits(ev("y", "KeyZ", { ctrl: true }), false), ["redo"]);
  // A German Mac: [ is ⌥5, ] is ⌥6.
  assert.deepEqual(hits(ev("[", "Digit5", { alt: true }), true), ["rate-down"]);
});

t("Mac: mod is ⌘ only; Control is never ⌘ (M23)", () => {
  assert.deepEqual(hits(ev("z", "KeyZ", { meta: true }), true), ["undo"]);
  assert.deepEqual(hits(ev("z", "KeyZ", { ctrl: true }), true), []);
  assert.deepEqual(hits(ev("z", "KeyZ", { meta: true, shift: true }), true), ["redo"]);
  assert.deepEqual(hits(ev("y", "KeyY", { meta: true }), true), [], "⌘Y isn't redo on the Mac");
  assert.deepEqual(hits(ev("ArrowUp", "ArrowUp", { ctrl: true }), true), [], "⌃↑ is Mission Control, not a flag");
  assert.deepEqual(hits(ev("[", "BracketLeft", { meta: true }), true), ["back"]);
  assert.deepEqual(hits(ev("ArrowLeft", "ArrowLeft", { alt: true }), true), [], "Alt+← is Windows' Back");
  // Windows: Ctrl is mod, the Windows key never.
  assert.deepEqual(hits(ev("z", "KeyZ", { ctrl: true }), false), ["undo"]);
  assert.deepEqual(hits(ev("z", "KeyZ", { meta: true }), false), []);
  assert.deepEqual(hits(ev("ArrowLeft", "ArrowLeft", { alt: true }), false), ["back"]);
});

t("Tab is never a shortcut; Backspace only removes a hand spot or subject mark in Edit, never a photo (R12, D4, J5-11, AIEDIT)", () => {
  for (const mac of [false, true]) {
    assert.deepEqual(hits(ev("Tab", "Tab"), mac, K.SCOPES.map((s) => s.id)), []);
    assert.deepEqual(hits(ev("Backspace", "Backspace"), mac, K.SCOPES.map((s) => s.id)), ["spot-delete"]);
    assert.deepEqual(hits(ev("Delete", "Delete"), mac, K.SCOPES.filter((s) => s.id !== "compare").map((s) => s.id)), ["spot-delete"]);
  }
});

t("Subject and Spot tool keys come before the star keys they share (Lightroom's [ ] size the mark or spot in Edit)", () => {
  assert.deepEqual(hits(ev("[", "BracketLeft"), false, ["develop", "photo"]), ["spot-smaller", "rate-down"]);
  assert.deepEqual(hits(ev("]", "BracketRight"), false, ["develop", "photo"]), ["spot-bigger", "rate-up"]);
  assert.deepEqual(hits(ev("o", "KeyO"), false, K.SCOPES.map((s) => s.id)), ["subject-tool"]);
  assert.deepEqual(hits(ev("y", "KeyY"), false, K.SCOPES.map((s) => s.id)), ["suggestion-show"]);
  assert.deepEqual(hits(ev("Y", "KeyY", { shift: true }), false, K.SCOPES.map((s) => s.id)), ["suggestion-apply"]);
  assert.deepEqual(hits(ev("q", "KeyQ"), false, K.SCOPES.map((s) => s.id)), ["spot-tool"]);
  assert.deepEqual(hits(ev("h", "KeyH"), false, K.SCOPES.map((s) => s.id)), ["spot-overlay"]);
});

t("Single-key shortcuts off (WCAG 2.1.4): character keys need Alt/⌥, others don't", () => {
  K.setSingleKeys(false);
  try {
    assert.deepEqual(hits(ev("p", "KeyP"), false), []);
    assert.deepEqual(hits(ev("p", "KeyP", { alt: true }), false), ["pick"]);
    assert.deepEqual(hits(ev("π", "KeyP", { alt: true }), true), ["pick"], "⌥P types π on the Mac");
    assert.deepEqual(hits(ev("3", "Digit3", { alt: true }), false), ["rate"]);
    assert.deepEqual(hits(ev("z", "KeyZ", { meta: true }), true), ["undo"], "modified keys are unchanged");
    assert.deepEqual(hits(ev("F7", "F7"), false), ["sidebar"]);
    assert.deepEqual(K.keysOf(K.shortcut("pick"), true), ["⌥P"]);
    assert.deepEqual(K.keysOf(K.shortcut("pick"), false), ["Alt+P"]);
  } finally { K.setSingleKeys(true); }
  assert.deepEqual(K.keysOf(K.shortcut("pick"), false), ["P"]);
});

t("Per-platform keys are listed per platform", () => {
  assert.deepEqual(K.keysOf(K.shortcut("redo"), true), ["⇧⌘Z"]);
  assert.deepEqual(K.keysOf(K.shortcut("redo"), false), ["Ctrl+Y", "Ctrl+Shift+Z"]);
  assert.deepEqual(K.keysOf(K.shortcut("back"), true), ["⌘["]);
  assert.deepEqual(K.keysOf(K.shortcut("back"), false), ["Alt+←"]);
});

t("No two shortcuts of one scope share a key on either platform", () => {
  for (const mac of [false, true]) {
    for (const sc of K.SCOPES) {
      const seen = new Map();
      for (const s of K.SHORTCUTS.filter((x) => x.scope === sc.id)) {
        for (const c of s.combos.filter((x) => x.mac === undefined || x.mac === mac)) {
          const k = `${c.code ?? c.key}|${!!c.mod}|${!!c.alt}|${c.shift}`;
          assert.ok(!seen.has(k) || seen.get(k) === s.id, `${sc.id}: ${s.id} and ${seen.get(k)} share ${k}`);
          seen.set(k, s.id);
        }
      }
    }
  }
});

console.log(`keys: ${n} tests passed`);
