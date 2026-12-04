// Performance marks (docs/research/perf, `cargo xtask perf`). The app sets `window.__SIFTSHOT_PERF__` only
// when SIFTSHOT_PERF is set (app/src/perf.rs); otherwise every function here returns at once and the
// scenario driver (./perfscript) is never loaded.
import { commands } from "./bindings";
import { problemOf } from "./messages.svelte";

type Cfg = { script: string | null; args: Record<string, unknown> };
const cfg: Cfg | undefined = (window as unknown as { __SIFTSHOT_PERF__?: Cfg }).__SIFTSHOT_PERF__;
/** Tracing this run? */
export const perfOn = !!cfg;

type Mark = { name: string; t: number; data: Record<string, number> | null };
let queue: Mark[] = [];
let timer: ReturnType<typeof setTimeout> | undefined;
const listeners = new Map<string, ((m: Mark) => void)[]>();

/** Epoch ms, comparable with the Rust marks and the driver's clock. */
export const now = () => performance.timeOrigin + performance.now();

/** A named mark (now, or at `t`), with optional numbers. Batched to the trace every 250 ms. */
export function mark(name: string, data?: Record<string, number>, t = now()) {
  if (!cfg) return;
  const m = { name, t, data: data ?? null };
  queue.push(m);
  for (const f of listeners.get(name) ?? []) f(m);
  timer ??= setTimeout(flush, 250);
}

/** Send the queued marks now. */
export async function flush() {
  clearTimeout(timer);
  timer = undefined;
  const q = queue;
  queue = [];
  if (q.length) await commands.perfMarks(q).catch(() => {});
}

/** Resolves on the next mark of that name (for the scenario driver). */
export function nextMark(name: string): Promise<Mark> {
  return new Promise((res) => {
    const fs = listeners.get(name) ?? [];
    const f = (m: Mark) => { listeners.set(name, (listeners.get(name) ?? []).filter((x) => x !== f)); res(m); };
    listeners.set(name, [...fs, f]);
  });
}

/** Called once from main.ts before the app mounts. */
export function perfStart() {
  if (!cfg) return;
  mark("js_start");
  // Every thumbnail the page loads (load events don't bubble, but they can be captured).
  let thumbs = 0;
  document.addEventListener("load", (e) => {
    const t = e.target as HTMLImageElement;
    if (t?.tagName !== "IMG" || !t.src.includes("thumb")) return;
    const w = +(/[?&]w=(\d+)/.exec(t.src)?.[1] ?? 0);
    mark("thumb_loaded", { n: ++thumbs, w, px: t.naturalWidth });
  }, true);
  if (cfg.script) import("./perfscript").then((m) => m.run(cfg.script!, cfg.args)).catch((err) => mark(`script_error: ${problemOf(err).detail}`));
}
