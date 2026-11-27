// Your marks (flag, stars, colour label), shared by every view: day, month, search and the loupe
// (ADR 0010, decision D2). Marks arrive with the shots (`browse::shots_in`); a change shows at once,
// is saved in order per file through the app's ordered writer, and can be undone (Ctrl/⌘+Z).
// Keyed by the file the marks are stored for (`Shot.thumb`: the RAW, else the JPEG; the clip), which
// is unique across days, unlike `Shot.id`.
import { SvelteMap } from "svelte/reactivity";
import { commands } from "./bindings";
import { run, type Handler } from "./keys";
import { undo } from "./undo";
import { app } from "./state.svelte";
import type { Shot } from "./types";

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
    if (undoable) undo.push(`${describe(m)} (${fileName(k)})`, () => this.set(s, before, false));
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
      app.showToast(`Couldn't save the mark on ${fileName(k)}. ${e}`, true);
    } finally {
      this.pending.set(k, (this.pending.get(k) ?? 1) - 1);
      this.done.set(k, ++this.clock);
      if (this.chain.get(k) === tail) this.chain.delete(k);
    }
  }
}

export const marks = new MarksStore();

/** Shift (or Caps Lock, Lightroom's auto advance): on to the next photo afterwards. */
function advance(e: KeyboardEvent, always = false) {
  if (!always && !e.getModifierState?.("CapsLock")) return;
  if (app.viewer) { run("next", e); return; }
  const tiles = [...document.querySelectorAll("#main .tile")] as HTMLElement[];
  const i = tiles.indexOf((document.activeElement as HTMLElement | null)?.closest?.(".tile") as HTMLElement);
  tiles[i + 1]?.focus();
  tiles[i + 1]?.scrollIntoView({ block: "nearest" });
}

/** The shot the keys act on: the loupe's, or the focused tile's in `list` (the grid's shots, in order). */
export function targetIn(list: () => Shot[]): () => Shot | null {
  return () => {
    if (app.viewer) return app.viewer.list[app.viewer.index] ?? null;
    const tile = (document.activeElement as HTMLElement | null)?.closest?.("#main .tile") as HTMLElement | null;
    if (!tile) return null;
    const shots = list();
    const i = [...document.querySelectorAll("#main .tile")].indexOf(tile);
    const id = tile.dataset.id;
    return shots[i]?.id === id ? shots[i] : shots.find((s) => s.id === id) ?? null;
  };
}

/** The flag, star and label keys (lib/keys.ts) acting on `target`; a view binds them (`bind(markKeys(…))`). */
export function markKeys(target: () => Shot | null): Record<string, Handler> {
  const on = (fn: (s: Shot, e: KeyboardEvent) => void, next = false): Handler => (e) => {
    const s = target();
    if (!s) return false;
    fn(s, e);
    advance(e, next);
  };
  const set = (s: Shot, m: Partial<Marks>) => { marks.set(s, m).catch((err) => app.showToast(String(err), true)); };
  const digit = (e: KeyboardEvent) => +e.code.slice(-1);
  const FLAGS = ["reject", null, "pick"] as const;
  /** P / X: pressing the same key again clears the flag. */
  const flag = (s: Shot, f: Flag) => set(s, { flag: marks.of(s).flag === f ? null : f });
  const stepFlag = (s: Shot, d: number) => {
    const i = FLAGS.indexOf(marks.of(s).flag);
    set(s, { flag: FLAGS[Math.max(0, Math.min(2, (i < 0 ? 1 : i) + d))] });
  };
  const label = (s: Shot, e: KeyboardEvent) => { const l = LABELS[digit(e) - 6]; set(s, { label: marks.of(s).label === l ? null : l }); };
  return {
    pick: on((s) => flag(s, "pick")),
    reject: on((s) => flag(s, "reject")),
    unflag: on((s) => set(s, { flag: null })),
    "pick-next": on((s) => set(s, { flag: "pick" }), true),
    "reject-next": on((s) => set(s, { flag: "reject" }), true),
    "unflag-next": on((s) => set(s, { flag: null }), true),
    "flag-toggle": on((s) => set(s, { flag: marks.of(s).flag ? null : "pick" })),
    "flag-up": on((s) => stepFlag(s, 1)),
    "flag-down": on((s) => stepFlag(s, -1)),
    rate: on((s, e) => set(s, { rating: digit(e) })),
    "rate-next": on((s, e) => set(s, { rating: digit(e) }), true),
    "rate-up": on((s) => set(s, { rating: Math.min(5, marks.of(s).rating + 1) })),
    "rate-down": on((s) => set(s, { rating: Math.max(0, marks.of(s).rating - 1) })),
    label: on(label),
    "label-next": on(label, true),
  };
}
