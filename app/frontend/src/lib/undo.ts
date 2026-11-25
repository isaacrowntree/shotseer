// Ctrl/⌘+Z: the last flags, ratings, labels and edits, newest first (this session only).

type Step = { what: string; undo: () => unknown };
const steps: Step[] = [];

export const undo = {
  /** Remember how to take back a change just made. */
  push(what: string, fn: () => unknown) {
    steps.push({ what, undo: fn });
    if (steps.length > 200) steps.shift();
  },
  /** Take back the newest change; its description, or null when there's nothing to undo. */
  async pop(): Promise<string | null> {
    const s = steps.pop();
    if (!s) return null;
    await s.undo();
    return s.what;
  },
};
