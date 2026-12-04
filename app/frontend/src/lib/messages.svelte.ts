// Every message the app shows or speaks, in one place (ADR 0030): what kinds there are, how long each
// stays, how a failure is worded, and what a screen reader hears. Components never build a toast or an
// error sentence themselves; they call `say`:
//
//   say.note("Segment 02 started")                         a quiet confirmation, goes by itself
//   say.done("Rejected 9 photos", undoFlags, "undo")      a change you can take back: Undo + its key
//   say.offer("Studio Mac is on this network.", "Send new shots", push)   an offer that waits for you
//   say.fail("save the flag", e, { retry })               a failure: stays until dismissed, Details, Try again
//   say.problem("From the camera: card full")             a trouble already in words, stays until dismissed
//   say.clear()                                            a Moment replaced what the message was about
//
// Failures come from Rust as a `Problem` (src/problem.rs): its kind ("space", "offline", "missing"…) is
// worded here, with the action that failed, so "No space left on device (os error 28)" reads
// "Couldn't save the flag. The disk is full: free some space, then Try again." The raw error stays
// behind Details and goes in bug reports. `scripts/a11y-check.mjs` fails on `String(e)` and on a
// toast built anywhere but here.

import { announce } from "./announce";
import { wordsOf } from "./problems";

export { problemOf, problemText, wordsOf, type Problem, type ProblemKind } from "./problems";

/** What a message is: its tone decides its look, how long it stays and how it's spoken. */
export type Tone = "note" | "done" | "offer" | "problem";

export type Action = {
  label: string;
  run: () => void | Promise<unknown>;
  /** A key from lib/keys.ts that does the same ("undo"): shown beside the label. */
  key?: string;
};

export type Message = {
  id: number;
  tone: Tone;
  /** The sentence ("Couldn't save the flag."). */
  text: string;
  /** What to do about it ("Free some space, then Try again."). */
  todo?: string;
  /** The raw detail, behind Details (problems only). */
  detail?: string;
  action?: Action;
};

// ---------- the one message on screen ----------

/** How long each tone stays when nothing holds it (ms); problems and offers stay until dismissed. */
const STAY: Record<Tone, number | null> = { note: 5_000, done: 10_000, offer: null, problem: null };

class Messages {
  /** The message on screen (Toast.svelte shows it). */
  current = $state<Message | null>(null);
  /** Pointer or focus on the message: it stays, and goes a moment after they leave. */
  held = $state(false);
  /** Every problem this run, newest last (Help › Report a Problem… adds the last few). */
  readonly history: Message[] = [];
  private seq = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  /** How a key is shown ("⌘Z", "Ctrl+Z"): set by the app, which knows the platform and the key table. */
  keyLabel: (id: string) => string = (id) => id;

  /** A quiet confirmation: "Segment 02 started", "Copied". */
  note(text: string, action?: Action) {
    return this.show({ tone: "note", text, action });
  }

  /** A change that can be taken back: "Rejected 9 photos" with Undo (`key`: its shortcut's id). */
  done(text: string, undo?: () => void, key = "undo") {
    return this.show({ tone: "done", text, action: undo ? { label: "Undo", run: undo, key } : undefined });
  }

  /** An offer that waits for an answer: "Studio Mac is on this network." · Send new shots. */
  offer(text: string, label: string, run: Action["run"], key?: string) {
    return this.show({ tone: "offer", text, action: { label, run, key } });
  }

  /** A trouble already in words (the camera's own error, an import with failures): stays until
   *  dismissed, like `fail`, with at most one action. */
  problem(text: string, action?: Action) {
    this.history.push({ tone: "problem", text, action, id: ++this.seq });
    return this.show({ tone: "problem", text, action });
  }

  /** A failure: "Couldn't save the flag. The disk is full." · Try again · Details. Stays until dismissed.
   *  Returns the words, for a sheet that shows them inline instead (`inline: true`: nothing on screen). */
  fail(action: string, e: unknown, o: { retry?: Action["run"]; inline?: boolean } = {}) {
    const w = wordsOf(action, e);
    const m: Omit<Message, "id"> = { tone: "problem", text: w.text, todo: w.todo, detail: w.detail,
      action: o.retry ? { label: "Try again", run: o.retry } : undefined };
    if (w.kind === "cancelled") return w; // cancelling isn't a failure to report
    this.history.push({ ...m, id: ++this.seq });
    if (this.history.length > 20) this.history.shift();
    if (o.inline) { announce(w.todo ? `${w.text} ${w.todo}` : w.text, true); return w; }
    this.show(m);
    return w;
  }

  /** Take the message away (a Moment now says it, or the view it was about went). `tone`: only that kind. */
  clear(tone?: Tone) {
    if (!this.current || (tone && this.current.tone !== tone)) return;
    this.current = null;
    this.held = false;
    clearTimeout(this.timer);
  }

  hold(on: boolean) {
    this.held = on;
    if (!on) this.arm(2_000);
  }

  private show(m: Omit<Message, "id">): Message {
    const msg = { ...m, id: ++this.seq };
    this.current = msg;
    this.held = false;
    const key = msg.action?.key ? this.keyLabel(msg.action.key) : "";
    const spoken = [msg.text, msg.todo, msg.action ? `${msg.action.label}${key ? `: ${key}` : ""}.` : ""].filter(Boolean).join(" ");
    announce(spoken, msg.tone === "problem");
    this.arm();
    return msg;
  }

  private arm(ms?: number) {
    clearTimeout(this.timer);
    const m = this.current;
    const stay = m && STAY[m.tone];
    if (!m || stay == null) return;
    this.timer = setTimeout(() => {
      if (this.current !== m) return;
      if (this.held) this.arm(1_000);
      else this.current = null;
    }, ms ?? stay);
  }
}

/** The app's messages. */
export const say = new Messages();
