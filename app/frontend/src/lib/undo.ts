// Ctrl/⌘+Z and redo (Ctrl+Y, ⇧⌘Z): the last flags, ratings, labels and edits, newest first (this
// session only). Marks applied to a whole selection are one step. The Edit menu (Stream G) labels its
// items from `undo.top()` / `undo.next()` and calls `perform("undo")` / `perform("redo")` in lib/keys.ts.

type Step = { what: string; undo: () => unknown; redo?: () => unknown };
const done: Step[] = [];
const undone: Step[] = [];
/** Steps pushed while `group` runs: one step for all of them. */
let collecting: Step[] | null = null;
const listeners = new Set<() => void>();
const changed = () => { for (const f of listeners) f(); };

function add(s: Step) {
  done.push(s);
  if (done.length > 200) done.shift();
  undone.length = 0;
  changed();
}

export const undo = {
  /** Remember how to take back a change just made (and, if it can be, how to make it again). The
   *  step is returned: its `what` may be refined once known (an edit's words come from the save). */
  push(what: string, fn: () => unknown, redo?: () => unknown): { what: string } {
    const s = { what, undo: fn, redo };
    if (collecting) collecting.push(s);
    else add(s);
    return s;
  },
  /** Everything `fn` pushes (synchronously) becomes one step, described as `what`. */
  group(what: (n: number) => string, fn: () => void) {
    if (collecting) { fn(); return; }
    const steps: Step[] = [];
    collecting = steps;
    try { fn(); } finally { collecting = null; }
    if (steps.length === 1) add(steps[0]);
    else if (steps.length) {
      add({
        what: what(steps.length),
        undo: () => Promise.all([...steps].reverse().map((s) => s.undo())),
        redo: steps.every((s) => s.redo) ? () => Promise.all(steps.map((s) => s.redo!())) : undefined,
      });
    }
  },
  /** Take back the newest change; its description, or null when there's nothing to undo. */
  async pop(): Promise<string | null> {
    const s = done.pop();
    if (!s) return null;
    if (s.redo) undone.push(s);
    changed();
    await s.undo();
    return s.what;
  },
  /** Make the newest undone change again; its description, or null when there's nothing to redo. */
  async redo(): Promise<string | null> {
    const s = undone.pop();
    if (!s?.redo) return null;
    done.push(s);
    changed();
    await s.redo();
    return s.what;
  },
  /** What Undo would take back ("Undo flag pick (DSC0001.ARW)"), for menus; null when nothing. */
  top: (): string | null => done.at(-1)?.what ?? null,
  /** What Redo would make again; null when nothing. */
  next: (): string | null => undone.at(-1)?.what ?? null,
  /** Called whenever either stack changes (menus enable and relabel their items). */
  subscribe(f: () => void): () => void { listeners.add(f); return () => listeners.delete(f); },
};
