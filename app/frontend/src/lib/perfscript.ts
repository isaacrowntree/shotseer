// The app drives a performance scenario itself (SIFTSHOT_PERF_SCRIPT, `cargo xtask perf`), through the same
// handlers the keys call, so it runs the same under WKWebView (macOS) and WebView2 (Windows) without WebDriver.
// Loaded only when tracing (./perf). Marks go to the trace; `cargo xtask perf` turns them into the T-numbers
// of docs/research/best-in-class-2026-11-27.md §3.
import { tick } from "svelte";
import { app } from "./state.svelte";
import { thumbUrl } from "./api";
import { flush, mark, now } from "./perf";
import { problemOf } from "./messages.svelte";

type Args = { idle_s?: number; steps?: number; zooms?: number; marks?: number; scroll_s?: number; browse_days?: number; page_s?: number };

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
/** The next frame; with no frames for 250 ms (a locked screen draws none) it resolves anyway, counted in `stalls`. */
let stalls = 0;
const raf = () => new Promise<number>((r) => {
  const t = setTimeout(() => { stalls++; r(performance.now()); }, 250);
  requestAnimationFrame((f) => { clearTimeout(t); r(f); });
});

/** Poll `cond` (every 2 ms) until it's truthy; null after `ms`. */
async function waitFor<T>(what: string, cond: () => T, ms = 30000): Promise<T | null> {
  const end = performance.now() + ms;
  for (;;) {
    const v = cond();
    if (v) return v;
    if (performance.now() > end) { mark(`timeout:${what}`); return null; }
    await sleep(2);
  }
}

/** A key press through the app's own key handling (lib/keys.ts dispatch in App.svelte). */
function key(k: string, o: { shift?: boolean; repeat?: boolean; code?: string } = {}) {
  const t = (document.activeElement as HTMLElement | null) ?? document.body;
  t.dispatchEvent(new KeyboardEvent("keydown", { key: k, code: o.code ?? "", shiftKey: !!o.shift, repeat: !!o.repeat, bubbles: true, cancelable: true }));
  t.dispatchEvent(new KeyboardEvent("keyup", { key: k, code: o.code ?? "", shiftKey: !!o.shift, bubbles: true, cancelable: true }));
}

const main = () => document.getElementById("main")!;
const tiles = () => [...document.querySelectorAll("#main .tile")] as HTMLElement[];
/** Every tile image inside the visible part of the grid has loaded (or failed). */
function viewportFilled() {
  const m = main().getBoundingClientRect();
  const ts = tiles();
  if (!ts.length) return false;
  for (const t of ts) {
    const r = t.getBoundingClientRect();
    if (r.bottom < m.top || r.top > m.bottom) continue;
    if (!t.querySelector("img")?.classList.contains("loaded")) return false;
  }
  return true;
}
const atBottom = () => { const m = main(); return m.scrollTop + m.clientHeight >= m.scrollHeight - 2; };

/** The loupe shows the current shot's 2560 px frame, decoded. */
async function loupeReady(ms = 10000) {
  const img = await waitFor("loupe", () => {
    const v = app.viewer;
    const el = document.getElementById("viewer-img") as HTMLImageElement | null;
    if (!v || !el) return null;
    const s = v.list[v.index];
    const want = thumbUrl(s.kind === "video" ? s.thumb : s.view, 2560);
    return el.getAttribute("src") === want && el.complete && el.naturalWidth > 0 ? el : null;
  }, ms);
  await img?.decode().catch(() => {});
  return !!img;
}

const pct = (xs: number[], p: number) => { const s = [...xs].sort((a, b) => a - b); return s.length ? s[Math.min(s.length - 1, Math.floor(p * s.length))] : 0; };

/** Close the first-run / components / shortcuts sheets: they are dialogs, and keys are ignored under a dialog. */
async function closeSheets() {
  if (document.querySelector("dialog[open]")) mark("sheet_closed");
  app.comp.open = false;
  app.settingsOpen = false;
  app.helpOpen = false;
  await tick();
}

async function boot() {
  await waitFor("boot", () => app.info, 60000);
  mark("booted");
  // Boot opens the components sheet (no AI model in the scratch home) after the libraries load.
  for (const end = performance.now() + 3000; !app.comp.open && !app.settingsOpen && performance.now() < end;) await sleep(10);
  await closeSheets();
}

/** Card: idle with the library open, then the card appears (the driver renames it into place). */
async function card(a: Args) {
  await boot();
  mark("idle_start");
  await sleep((a.idle_s ?? 10) * 1000);
  mark("idle_end");
  await flush();
  if (!(await waitFor("card", () => app.cards.length > 0, 20000))) return;
  mark("card_listed");
  const p = await waitFor("preview", () => app.imp?.preview, 15 * 60000);
  if (!p) return;
  mark("preview_ready", { shots: p.total_shots });
  await tick();
  if (!(await waitFor("first tile", () => document.querySelector("#main .tile img.loaded"), 60000))) return;
  mark("first_tile");
  if (!(await waitFor("viewport", viewportFilled, 60000))) return;
  mark("viewport_filled", { tiles: tiles().length });
  // Page through the whole grid as fast as thumbnails arrive (tiles load lazily, as they come into view).
  const t0 = now(), limit = (a.page_s ?? 120) * 1000;
  let pages = 0;
  while (!atBottom() && now() - t0 < limit) {
    main().scrollTop += main().clientHeight;
    pages++;
    await raf();
    if (!(await waitFor("page", viewportFilled, 60000))) break;
  }
  mark("grid_paged", { ms: now() - t0, pages, tiles: tiles().length, complete: atBottom() ? 1 : 0 });
}

/** Day: open the biggest library day, loupe through it, zoom, hold Shift+P, scroll, then browse. */
async function day(a: Args) {
  await boot();
  await waitFor("library", () => app.lib.photos.length > 0, 60000);
  const days = [...app.lib.photos].sort((x, y) => y.shots - x.shots);
  const big = days[0];
  if (!big) return;
  mark("day_open", { shots: big.shots });
  app.showDay("photos", big);
  if (!(await waitFor("day tiles", () => tiles().length > 0, 60000))) return;
  await raf();
  mark("day_interactive", { tiles: tiles().length });
  await waitFor("day viewport", viewportFilled, 60000);
  mark("day_viewport");
  // Culling marks need the day's analysis.
  await waitFor("cull", () => !document.querySelector(".toolbar")?.textContent?.includes("Analysing"), 10 * 60000);
  mark("day_culled");

  // Loupe: cold open, then next/prev at up to 10 per second.
  await closeSheets();
  const first = tiles()[0];
  first.focus();
  let t = now();
  key("Enter"); // a click selects (D1); Enter opens
  if (!(await loupeReady(30000))) return;
  mark("loupe_first", { ms: now() - t });
  for (const [dir, k] of [["next", "ArrowRight"], ["prev", "ArrowLeft"]] as const) {
    const ms: number[] = [];
    for (let i = 0; i < (a.steps ?? 100); i++) {
      const from = app.viewer?.index;
      t = now();
      key(k);
      // The key must have moved the loupe (a frame that is already showing would count as instant).
      const moved = await waitFor("loupe step", () => app.viewer && app.viewer.index !== from, 2000);
      const ok = !!moved && (await loupeReady());
      const dt = now() - t;
      if (ok) ms.push(dt);
      mark(`loupe_${dir}`, { ms: dt, ok: ok ? 1 : 0 });
      await sleep(Math.max(0, 100 - dt));
    }
    mark(`loupe_${dir}_summary`, { n: ms.length, p50: pct(ms, 0.5), p95: pct(ms, 0.95), max: Math.max(0, ...ms) });
  }
  // Zoom to 100% (Z) and back, on a few frames.
  for (let i = 0; i < (a.zooms ?? 5); i++) {
    t = now();
    key("z");
    const z = await waitFor("zoom", () => {
      const el = document.getElementById("viewer-img") as HTMLImageElement | null;
      return el && /[?&]w=8192$/.test(el.getAttribute("src") ?? "") && el.complete && el.naturalWidth > 0 ? el : null;
    }, 30000);
    await z?.decode().catch(() => {});
    mark("zoom", { ms: now() - t, ok: z ? 1 : 0 });
    key("z");
    await loupeReady();
    key("ArrowRight");
    await loupeReady();
  }
  key("Escape");
  await waitFor("grid", () => !app.viewer, 5000);
  await tick();

  // Held Shift+P (pick and advance) across 50 frames: main-thread cost of each mark, and frame gaps.
  await closeSheets();
  const start = tiles()[0];
  start.focus();
  await raf();
  const cost: number[] = [], gaps: number[] = [];
  let last = await raf();
  for (let i = 0; i < (a.marks ?? 50); i++) {
    const t0 = performance.now();
    key("P", { shift: true, repeat: i > 0, code: "KeyP" });
    await tick();
    void document.body.getBoundingClientRect(); // style + layout of the change
    cost.push(performance.now() - t0);
    const f = await raf();
    gaps.push(f - last);
    last = f;
  }
  mark("flag_marks", { stalls, n: cost.length, p50: pct(cost, 0.5), p95: pct(cost, 0.95), max: Math.max(...cost), gap_p95: pct(gaps, 0.95) });

  // Scroll: a steady auto-scroll, frame gaps from requestAnimationFrame.
  const m = main();
  m.scrollTop = 0;
  await raf();
  const fr: number[] = [];
  const stalls0 = stalls;
  const end = performance.now() + (a.scroll_s ?? 10) * 1000;
  let prev = await raf();
  while (prev < end) {
    m.scrollTop = atBottom() ? 0 : m.scrollTop + 24;
    const f = await raf();
    fr.push(f - prev);
    prev = f;
  }
  const median = pct(fr, 0.5);
  mark("scroll", { frames: fr.length, median, p95: pct(fr, 0.95), max: Math.max(...fr), over_16_7: fr.filter((x) => x > 17.5).length / Math.max(1, fr.length), stalls: stalls - stalls0 });

  // Browse: more days and the library home (memory with several days seen).
  for (const d of days.slice(1, 1 + (a.browse_days ?? 0))) {
    t = now();
    app.showDay("photos", d);
    await waitFor("browse day", () => tiles().length > 0, 60000);
    await waitFor("browse viewport", viewportFilled, 60000);
    mark("browse_day", { ms: now() - t, shots: d.shots });
  }
  if (a.browse_days) {
    app.showLibrary("photos");
    await sleep(2000);
    mark("browse_done");
  }
}

export async function run(script: string, args: Record<string, unknown>) {
  const a = args as Args;
  mark(`script:${script}`);
  try {
    if (script === "card") await card(a);
    else if (script === "day") await day(a);
    else mark(`unknown script: ${script}`);
  } catch (e) {
    mark(`script_error: ${problemOf(e).detail}`);
  }
  mark("script_done");
  await flush();
}
