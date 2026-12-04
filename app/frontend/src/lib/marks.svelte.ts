// Your marks (flag, stars, colour label), shared by every view: day, month, search and the loupe
// (ADR 0010, decision D2). Marks arrive with the shots (`browse::shots_in`); a change shows at once,
// is saved in order per file through the app's ordered writer, and can be undone (Ctrl/⌘+Z).
// Keyed by the file the marks are stored for (`Shot.thumb`: the RAW, else the JPEG; the clip), which
// is unique across days, unlike `Shot.id`.
import { SvelteMap } from "svelte/reactivity";
import { commands } from "./bindings";
import { run, type Handler } from "./keys";
import { grid } from "./selection.svelte";
import { undo } from "./undo";
import { announce } from "./announce"; // stream F
import { cull } from "./cull.svelte"; // stream E: the Auto-advance toggle
import { app } from "./state.svelte";
import { say } from "./messages.svelte";
import type { Shot } from "./types";
import { FLAG_WORDS } from "./format";

export type Flag = "pick" | "reject" | null;
export type Marks = { flag: Flag; rating: number; label: string | null };

/** Lightroom's colour labels on keys 6–9 (Purple has no key). */
export const LABELS = ["Red", "Yellow", "Green", "Blue"];

const fromShot = (s: Shot): Marks => ({ flag: (s.flag ?? null) as Flag, rating: s.rating ?? 0, label: s.label ?? null });
const same = (a: Marks, b: Marks) => a.flag === b.flag && a.rating === b.rating && a.label === b.label;
const describe = (m: Partial<Marks>) => m.flag !== undefined ? (m.flag ? `flag ${m.flag}` : "flag cleared")
  : m.rating !== undefined ? (m.rating ? `${m.rating} ★` : "stars cleared") : m.label ? `label ${m.label}` : "label cleared";
const fileName = (p: string) => p.split(/[\\/]/).pop();

class MarksStore {
  /** What each file's marks are now (saved or being saved). One entry per file: marking one shot
   *  updates only the views of that shot. */
  private now = new SvelteMap<string, Marks>();
  /** Writes still running per file, and when the last one finished (for `settle`). */
  private pending = new Map<string, number>();
  private done = new Map<string, number>();
  private clock = 0;
  /** Saves for one file run in order (quick P/X/U, 1…5): the last key pressed is what's stored. */
  private chain = new Map<string, Promise<void>>();

  /** A shot's marks as they are now. */
  of(s: Shot): Marks {
    return this.now.get(s.thumb) ?? fromShot(s);
  }

  /** Before reading shots from disk: pass the stamp to `settle` with what came back. */
  stamp() { return this.clock; }

  /** Shots just read from disk: their marks are the truth, unless a change was made since the read began. */
  settle(shots: Shot[], stamp: number) {
    for (const s of shots) {
      const k = s.thumb;
      if (this.pending.get(k) || (this.done.get(k) ?? -1) > stamp) continue;
      const disk = fromShot(s);
      const cur = this.now.get(k);
      if (!cur || !same(cur, disk)) this.now.set(k, disk);
    }
  }

  /** Change a shot's marks: shown at once, saved in order, undoable with Ctrl/⌘+Z. */
  async set(s: Shot, m: Partial<Marks>, undoable = true) {
    const k = s.thumb;
    const cur = this.of(s);
    const keys = Object.keys(m) as (keyof Marks)[];
    if (keys.every((x) => cur[x] === m[x])) return;
    const before = Object.fromEntries(keys.map((x) => [x, cur[x]])) as Partial<Marks>;
    this.now.set(k, { ...cur, ...m });
    if (undoable) undo.push(`${describe(m)} (${fileName(k)})`, () => this.set(s, before, false), () => this.set(s, m, false));
    this.pending.set(k, (this.pending.get(k) ?? 0) + 1);
    const write = (this.chain.get(k) ?? Promise.resolve()).then(async () => {
      if (m.flag !== undefined) await commands.setFlag(k, m.flag);
      if (m.rating !== undefined) await commands.setRating(k, m.rating);
      if (m.label !== undefined) await commands.setLabel(k, m.label);
    });
    const tail = write.catch(() => {});
    this.chain.set(k, tail);
    try { await write; } catch (e) {
      // Not stored: show what is (unless a later key already changed it again).
      const now = this.of(s);
      if (keys.every((x) => now[x] === m[x])) this.now.set(k, { ...now, ...before });
      say.fail(`save the mark on ${fileName(k)}`, e);
    } finally {
      this.pending.set(k, (this.pending.get(k) ?? 1) - 1);
      this.done.set(k, ++this.clock);
      if (this.chain.get(k) === tail) this.chain.delete(k);
    }
  }
}

export const marks = new MarksStore();

/** Shift, the Auto-advance toggle (stream E, J3-10) or Caps Lock (Lightroom's auto advance, mirrored by
 *  the toggle): on to the next photo afterwards. */
function advance(e: KeyboardEvent, always = false) {
  if (!always && !cull.autoAdvance && !e.getModifierState?.("CapsLock")) return;
  if (app.compare) { run("compare-next", e); return; }
  if (app.viewer) { run("next", e); return; }
  grid.sel?.move("arrowright", false);
}

/** The shots the keys act on: the loupe's photo, or the grid's selection (D1; shown in `list`, in order). */
export function targetIn(list: () => Shot[]): () => Shot[] {
  return () => {
    // stream E: in Compare/Survey the keys act on the Candidate.
    if (app.compare) { const c = app.compare; const s = c.list[c.candidate]; return s ? [s] : []; }
    if (app.viewer) { const s = app.viewer.list[app.viewer.index]; return s ? [s] : []; }
    const sel = grid.sel;
    if (!sel) return [];
    const shots = list();
    return sel.list() === shots ? sel.targets() : shots.filter((s) => sel.has(s));
  };
}

const VERBS: Record<string, string> = { pick: "Picked", reject: "Rejected" };
/** Stream F: what a screen reader hears for one photo's mark. */
function said(m: Partial<Marks>) {
  if (m.flag !== undefined) return FLAG_WORDS[m.flag ?? "none"];
  if (m.rating !== undefined) return m.rating ? `${m.rating} star${m.rating === 1 ? "" : "s"}` : "No stars";
  return m.label ? `${m.label} label` : "No label";
}
/** "Rejected 140 photos", "3 stars on 12 photos": what one key did to a selection. */
function summary(m: Partial<Marks>, n: number) {
  const what = `${n} ${n === 1 ? "photo" : "photos"}`;
  if (m.flag !== undefined) return m.flag ? `${VERBS[m.flag]} ${what}` : `Flag removed from ${what}`;
  if (m.rating !== undefined) return m.rating ? `${m.rating} ★ on ${what}` : `Stars removed from ${what}`;
  return m.label ? `${m.label} label on ${what}` : `Label removed from ${what}`;
}

/**
 * The flag, star and label keys (lib/keys.ts) acting on `target` (the selection: every shot in it, one
 * undo step); a view binds them (`bind(markKeys(…))`). As in Lightroom, P and X set the flag (U clears
 * it) and a held key changes nothing more than one press (key repeat is ignored, and never advances).
 */
export function markKeys(target: () => Shot[] | Shot | null): Record<string, Handler> {
  const shots = () => { const t = target(); return !t ? [] : Array.isArray(t) ? t : [t]; };
  const on = (fn: (s: Shot, e: KeyboardEvent) => Partial<Marks> | null, next = false): Handler => (e) => {
    const list = shots();
    if (!list.length) return false;
    // A held key is one press: key repeat neither marks again nor moves on, so holding P with
    // Auto-advance never walks past photos it didn't flag.
    if (e.repeat) return;
    let shown: Partial<Marks> | null = null;
    undo.group((n) => summary(shown ?? {}, n), () => {
      for (const s of list) {
        const m = fn(s, e);
        if (!m) continue;
        shown = m;
        marks.set(s, m).catch(() => {}); // set says its own failure
      }
    });
    if (!shown) return;
    if (list.length > 1) {
      say.done(summary(shown, list.length), () => { run("undo", e); });
    } else announce(said(shown)); // stream F (J13-02): "Pick", "3 stars", "Yellow label"
    advance(e, next);
  };
  const digit = (e: KeyboardEvent) => +e.code.slice(-1);
  const FLAGS = ["reject", null, "pick"] as const;
  const stepFlag = (s: Shot, d: number) => {
    const i = FLAGS.indexOf(marks.of(s).flag);
    return { flag: FLAGS[Math.max(0, Math.min(2, (i < 0 ? 1 : i) + d))] };
  };
  /** 6–9 on a photo with that label already: remove it (Lightroom). */
  const label = (s: Shot, e: KeyboardEvent) => { const l = LABELS[digit(e) - 6]; return { label: marks.of(s).label === l ? null : l }; };
  return {
    pick: on(() => ({ flag: "pick" })),
    reject: on(() => ({ flag: "reject" })),
    unflag: on(() => ({ flag: null })),
    "pick-next": on(() => ({ flag: "pick" }), true),
    "reject-next": on(() => ({ flag: "reject" }), true),
    "unflag-next": on(() => ({ flag: null }), true),
    "flag-toggle": on((s) => ({ flag: marks.of(s).flag ? null : "pick" })),
    "flag-up": on((s) => stepFlag(s, 1)),
    "flag-down": on((s) => stepFlag(s, -1)),
    rate: on((_, e) => ({ rating: digit(e) })),
    "rate-next": on((_, e) => ({ rating: digit(e) }), true),
    "rate-up": on((s) => ({ rating: Math.min(5, marks.of(s).rating + 1) })),
    "rate-down": on((s) => ({ rating: Math.max(0, marks.of(s).rating - 1) })),
    label: on(label),
    "label-next": on(label, true),
  };
}
