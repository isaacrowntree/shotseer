// What a screen reader hears (stream F, J13-02): one polite and one assertive live region, always in the
// page (Toast.svelte renders them, empty), so a message is spoken without moving focus. Never spam:
// messages within a moment of each other are spoken as one ("Pick. DSC09814, 4 of 15"; at most the last
// three), and progress says itself at most every few seconds per kind.

import { FLAG_WORDS } from "./format";

const SETTLE_MS = 120;
let pending: { polite: string[]; alert: string[] } = { polite: [], alert: [] };
let timer: ReturnType<typeof setTimeout> | undefined;
const lastSaid = new Map<string, number>();
/** What was said, newest last (the UI test reads it: `window.__announced`). */
const said: string[] = [];
(globalThis as unknown as { __announced: string[] }).__announced = said;

function flush() {
  timer = undefined;
  for (const [id, parts] of [["sr-polite", pending.polite], ["sr-alert", pending.alert]] as const) {
    if (!parts.length) continue;
    const text = parts.slice(-3).map((p) => (/[.!?:]$/.test(p) ? p : `${p}.`)).join(" ");
    const el = typeof document !== "undefined" ? document.getElementById(id) : null;
    if (!el) continue;
    // Empty first, then the text: the same sentence twice in a row is spoken twice.
    el.textContent = "";
    requestAnimationFrame(() => { el.textContent = text; });
    said.push(text);
    if (said.length > 50) said.shift();
  }
  pending = { polite: [], alert: [] };
}

/** Say `text` (politely: after what the reader is saying; `urgent`: now, for errors). */
export function announce(text: string, urgent = false) {
  const t = text.trim();
  if (!t) return;
  const q = urgent ? pending.alert : pending.polite;
  if (q[q.length - 1] !== t) q.push(t);
  clearTimeout(timer);
  timer = setTimeout(flush, SETTLE_MS);
}

/** Progress (`kind`: "import", "analysis", "export"…): said at most once every `every` ms, so a long
 *  copy reads "Copying, 40 of 312" now and then instead of every file. `force` (start, done) always. */
export function announceProgress(kind: string, text: string, force = false, every = 10_000) {
  const now = Date.now();
  if (!force && now - (lastSaid.get(kind) ?? 0) < every) return;
  lastSaid.set(kind, now);
  announce(text);
}

/** One shot in words, for its tile's accessible name and the loupe's step (J13-02, J13-10):
 *  "DSC09811, clip, Pick, 3 stars, Yellow label, Soft, burst of 5". Every state a tile shows by colour or
 *  a chip is here, so nothing is told by colour alone. */
export function shotWords(s: { name: string; kind: string; edited?: boolean; exported?: boolean; made_by?: string | null },
  o: {
    marks?: { flag: "pick" | "reject" | null; rating: number; label: string | null } | null;
    verdicts?: { text: string; bad: boolean }[];
    suggested?: boolean;
    /** "Burst of 5, 1 pick", "Burst of 5, open". */
    stack?: string | null;
    /** Import: ticked or not (null: not a new shot), or why it isn't new. */
    ticked?: boolean | null;
    reason?: string | null;
    position?: [number, number];
  } = {}): string {
  const m = o.marks;
  const w = [
    s.name,
    s.kind === "video" ? "clip" : null,
    o.position ? `${o.position[0]} of ${o.position[1]}` : null,
    o.ticked === true ? "ticked for import" : o.ticked === false ? "not ticked" : null,
    o.reason ?? null,
    m?.flag ? FLAG_WORDS[m.flag] : null,
    m?.rating ? `${m.rating} star${m.rating === 1 ? "" : "s"}` : null,
    m?.label ? `${m.label} label` : null,
    ...(o.verdicts ?? []).filter((v) => v.bad).map((v) => v.text),
    o.suggested ? "Suggested" : null,
    o.stack ?? null,
    s.edited ? "Edited" : null,
    s.exported ? "Exported" : null,
    s.made_by ? `made by ${s.made_by}` : null,
  ];
  return w.filter(Boolean).join(", ");
}

/** The kind most of `shots` are ("raw+jpeg", "raw", "jpeg", "video"): a tile shows its format badge only
 *  when it differs (stream F: the tile overlay shows what's unusual, not the same badge 300 times). */
export function usualKind(shots: { kind: string }[]): string | null {
  const n = new Map<string, number>();
  for (const s of shots) n.set(s.kind, (n.get(s.kind) ?? 0) + 1);
  let best: string | null = null, most = 0;
  for (const [k, c] of n) if (c > most) { best = k; most = c; }
  return best;
}
