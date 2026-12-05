// A failure in words (ADR 0030): the `Problem` a command throws (src/problem.rs), worded with the action
// that failed. Pure, so scripts/messages-test.mjs tests it; lib/messages.svelte.ts shows it.

import type { Problem, ProblemKind } from "./bindings";

export type { Problem, ProblemKind };

/** Each kind of trouble in words: what it means, and what to do. `Said` and `Other` aren't here:
 *  a said problem is its own sentence; another one is the action that failed, with Details. */
const KIND_WORDS: Partial<Record<ProblemKind, { why: string; todo: string }>> = {
  offline: { why: "Shotseer couldn't reach the network.", todo: "Check the connection, then Try again." },
  stalled: { why: "It stopped: nothing arrived for a while.", todo: "Check the connection, then Try again." },
  space: { why: "The disk is full.", todo: "Free some space, then Try again." },
  denied: { why: "Shotseer wasn't allowed to do it (permissions, a read-only drive or security software).", todo: "Check the drive and your security software, then Try again." },
  missing: { why: "A file or drive it needs isn't there any more.", todo: "Reconnect the drive, or Try again if it moved." },
  busy: { why: "Something else is using the file.", todo: "Close the other app, then Try again." },
  damaged: { why: "The data was damaged on the way.", todo: "Try again." },
};

/** Whatever was thrown, as a Problem: a command's Problem as it is, anything else kept as its detail. */
export function problemOf(e: unknown): Problem {
  if (e && typeof e === "object" && "kind" in e && "detail" in e) return e as Problem;
  const detail = e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
  // A string from an older path or the webview is treated as already said (it's all we have).
  return { kind: typeof e === "string" ? "said" : "other", sentence: typeof e === "string" ? e : "", todo: "", detail };
}

/** A failure in words. `action` is what was being done, as "save the flag" / "export 12 photos". */
export function wordsOf(action: string, e: unknown): { text: string; todo: string; detail: string; kind: ProblemKind } {
  const p = problemOf(e);
  const couldnt = action ? `Couldn't ${action}.` : "";
  if (p.kind === "cancelled") return { text: "Cancelled.", todo: "", detail: p.detail, kind: p.kind };
  if (p.sentence) {
    // Rust said it in words: say that, after the action when the words don't already name it.
    const text = p.kind === "said" || !couldnt ? p.sentence : `${couldnt} ${p.sentence}`;
    return { text, todo: p.todo, detail: p.detail, kind: p.kind };
  }
  const k = KIND_WORDS[p.kind];
  if (k) return { text: couldnt ? `${couldnt} ${k.why}` : k.why, todo: k.todo, detail: p.detail, kind: p.kind };
  return { text: couldnt || "Something went wrong.", todo: "Try again, or see Details.", detail: p.detail, kind: p.kind };
}

/** A failure as one line, for places with room for nothing more (a row's status, a tooltip). */
export function problemText(e: unknown, action = ""): string {
  const w = wordsOf(action, e);
  return w.todo ? `${w.text} ${w.todo}` : w.text;
}
