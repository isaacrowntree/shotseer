// The grid's selection (ADR 0010, decision D1): state, never DOM focus, so it works the same where
// WebKit doesn't focus a clicked button (macOS, R13) and survives filters hiding shots (R14).
//
// One selection per grid view (`useSelection` in the view's script): `ids` (keyed by the shot's file,
// `Shot.thumb`, unique across days like the marks store), `anchor` (where Shift ranges start) and `focus`
// (the shot the keys move from; the loupe's photo, and the grid's one tab stop: roving tabindex).
// Marks apply to every selected shot that is shown (`targets`).
import { SvelteSet } from "svelte/reactivity";
import { tick, untrack } from "svelte";
import { app } from "./state.svelte";
import { MAC } from "./keys";
import type { Shot } from "./types";

export const keyOf = (s: Shot) => s.thumb;

/** The grid view on screen (one at a time), for App's keys and the mark keys. */
export const grid = $state<{ sel: Selection | null }>({ sel: null });

export type Direction = "arrowleft" | "arrowright" | "arrowup" | "arrowdown";

export class Selection {
  readonly ids = new SvelteSet<string>();
  anchor = $state<string | null>(null);
  focus = $state<string | null>(null);
  /** The shown shots' keys when last seen (R14: the shot after a hidden focus takes its place). */
  private prev: string[] = [];

  /** `list`: the shots the grid shows, in order (filters and collapsed bursts applied). */
  /** `loupe`: what the loupe steps through when opened from here (stream E: every frame of every stack,
   *  J3-03); the shown shots by default. */
  constructor(readonly list: () => Shot[], readonly loupe: () => Shot[] = list) {}

  has(s: Shot) { return this.ids.has(keyOf(s)); }
  isFocus(s: Shot) { return this.focus === keyOf(s); }
  /** The one tile Tab reaches: the focus, else the first shot. */
  tabStop(s: Shot) {
    const k = keyOf(s);
    if (this.focus != null) return this.focus === k;
    const first = this.list()[0];
    return !!first && keyOf(first) === k;
  }
  focusShot(): Shot | null {
    const f = this.focus;
    return f == null ? null : this.list().find((s) => keyOf(s) === f) ?? null;
  }
  /** The selected shots that are shown, in grid order: what P, X, stars and labels act on. */
  targets(): Shot[] {
    return this.ids.size ? this.list().filter((s) => this.ids.has(keyOf(s))) : [];
  }

  // ---- changes ----
  only(s: Shot) {
    const k = keyOf(s);
    if (this.ids.size !== 1 || !this.ids.has(k)) { this.ids.clear(); this.ids.add(k); }
    this.anchor = this.focus = k;
  }
  toggle(s: Shot) {
    const k = keyOf(s);
    if (this.ids.has(k)) this.ids.delete(k); else this.ids.add(k);
    this.anchor = this.focus = k;
  }
  /** Shift: everything from the anchor to `s` (`add`: on top of what's selected, else instead of it). */
  extendTo(s: Shot, add = false) {
    const list = this.list(), keys = list.map(keyOf);
    const a = this.anchor == null ? -1 : keys.indexOf(this.anchor), b = keys.indexOf(keyOf(s));
    if (a < 0 || b < 0) { this.only(s); return; }
    if (!add) this.ids.clear();
    for (let i = Math.min(a, b); i <= Math.max(a, b); i++) this.ids.add(keys[i]);
    this.focus = keys[b];
  }
  all() {
    for (const s of this.list()) this.ids.add(keyOf(s));
    if (this.focus == null) { const f = this.list()[0]; if (f) this.anchor = this.focus = keyOf(f); }
  }
  none() { this.ids.clear(); }

  /** A click on a tile: select it; Ctrl-click (⌘-click on the Mac, M23) adds or removes it; Shift-click a range. */
  click(s: Shot, e: MouseEvent) {
    const add = MAC ? e.metaKey : e.ctrlKey;
    if (e.shiftKey) this.extendTo(s, add);
    else if (add) this.toggle(s);
    else this.only(s);
    this.syncDom(false);
  }
  /** A tile got focus some other way (Tab, a screen reader, a test's focus()): it becomes the focus. */
  focused(s: Shot) {
    if (this.isFocus(s) && this.has(s)) return;
    if (this.has(s)) { this.anchor = this.focus = keyOf(s); } else this.only(s);
  }
  /** Right-click (Control-click on the Mac): the menu acts on the selection, so an unselected tile joins it alone. */
  context(s: Shot) { if (!this.has(s)) this.only(s); }

  /** Arrow keys: the shot left/right, or the nearest one in the row above/below (`extend`: Shift). */
  move(dir: Direction, extend: boolean): boolean {
    const list = this.list();
    if (!list.length) return false;
    const i = this.index();
    let j: number;
    if (i < 0) j = 0;
    else if (dir === "arrowleft") j = Math.max(0, i - 1);
    else if (dir === "arrowright") j = Math.min(list.length - 1, i + 1);
    else j = this.rowNeighbour(i, dir === "arrowdown");
    this.go(list[j], extend);
    return true;
  }
  /** Home/End: the first or last shot. */
  edge(last: boolean, extend: boolean): boolean {
    const list = this.list();
    if (!list.length) return false;
    this.go(list[last ? list.length - 1 : 0], extend);
    return true;
  }
  private go(s: Shot, extend: boolean) {
    if (extend) { if (this.anchor == null) this.anchor = this.focus; this.extendTo(s, false); } else this.only(s);
    this.syncDom(true);
  }
  private index() {
    const f = this.focus;
    return f == null ? -1 : this.list().findIndex((s) => keyOf(s) === f);
  }
  /** The tile in the next row up/down whose centre is nearest this one's (rows of a justified grid). */
  private rowNeighbour(i: number, down: boolean): number {
    const tiles = [...document.querySelectorAll("#main .tile")] as HTMLElement[];
    const cur = tiles[i];
    if (!cur) return i;
    const r = cur.getBoundingClientRect(), cx = r.left + r.width / 2;
    const cand = tiles.map((t, j) => ({ j, b: t.getBoundingClientRect() })).filter(({ b }) => down ? b.top > r.bottom - 2 : b.bottom < r.top + 2);
    if (!cand.length) return i;
    const edge = down ? Math.min(...cand.map((c) => c.b.top)) : Math.max(...cand.map((c) => c.b.top));
    const row = cand.filter((c) => Math.abs(c.b.top - edge) < 4);
    row.sort((a, b) => Math.abs(a.b.left + a.b.width / 2 - cx) - Math.abs(b.b.left + b.b.width / 2 - cx));
    return row[0].j;
  }

  /** Open the loupe on `s` (default: the focus) with the grid's shots. */
  open(s?: Shot | null): boolean {
    const list = this.loupe();
    const shot = s ?? this.focusShot() ?? (this.ids.size ? this.targets()[0] : null);
    if (!shot) return false;
    if (!this.has(shot)) this.only(shot); else this.anchor = this.focus = keyOf(shot);
    app.viewer = { list, index: list.indexOf(shot) };
    return true;
  }

  /**
   * The shown shots changed (a filter, a mark under a filter, new shots). If the focus is no longer shown,
   * the shot now in its place takes over (R14): the selection stays on what's shown and the next key
   * acts there.
   */
  reconcile(list: Shot[]) {
    const keys = list.map(keyOf);
    const prev = this.prev;
    this.prev = keys;
    if (this.focus == null || !keys.length || keys.includes(this.focus)) return;
    // The shot that followed the focus (or, at the end, preceded it) and is still shown.
    const now = new Set(keys);
    const i = prev.indexOf(this.focus);
    const after = i < 0 ? undefined : prev.slice(i + 1).find((k) => now.has(k)) ?? prev.slice(0, i).reverse().find((k) => now.has(k));
    const next = after ?? keys[0];
    const shown = keys.filter((k) => this.ids.has(k));
    if (shown.length) {
      // Others in the selection are still shown: the focus moves to the nearest of them.
      const j = keys.indexOf(next);
      shown.sort((x, y) => Math.abs(keys.indexOf(x) - j) - Math.abs(keys.indexOf(y) - j));
      this.anchor = this.focus = shown[0];
    } else {
      this.ids.clear();
      this.ids.add(next);
      this.anchor = this.focus = next;
    }
    this.syncDom(true);
  }

  /**
   * Keep DOM focus on the focus tile while the grid has it (or nothing has it: a click on macOS focuses
   * nothing), so Tab continues from there and screen readers follow. Never takes focus from a field,
   * a button elsewhere or the loupe.
   */
  syncDom(scroll: boolean) {
    tick().then(() => {
      if (app.viewer || this.focus == null) return;
      const el = tileEl(this.focus);
      if (!el) return;
      const a = document.activeElement as HTMLElement | null;
      if (!a || a === document.body || a.id === "main" || a.closest?.("#main .tile")) {
        if (a !== el) el.focus({ preventScroll: true });
      }
      if (scroll) el.scrollIntoView({ block: "nearest" });
    });
  }
}

export function tileEl(key: string): HTMLElement | null {
  return document.querySelector(`#main .tile[data-key="${CSS.escape(key)}"]`);
}

/**
 * A grid view's selection: call in the view's script with the shots it shows, in order. It becomes the
 * current one while the view is mounted (App's keys, the mark keys), follows the list (R14) and the
 * loupe (its photo is the focus).
 */
export function useSelection(list: () => Shot[], loupe?: () => Shot[]): Selection {
  const sel = new Selection(list, loupe);
  $effect(() => {
    grid.sel = sel;
    return () => { if (grid.sel === sel) grid.sel = null; };
  });
  $effect(() => {
    const l = list();
    untrack(() => sel.reconcile(l));
  });
  // The loupe's photo is the selection's focus: stepping in the loupe selects that photo.
  $effect(() => {
    const v = app.viewer;
    const s = v?.list[v.index];
    if (!s) return;
    untrack(() => {
      if (sel.isFocus(s) || !sel.list().some((x) => keyOf(x) === keyOf(s))) return;
      sel.only(s);
    });
  });
  return sel;
}
