<script lang="ts">
  // The Library tab: the whole library as one timeline, newest first, like Apple Photos or Google
  // Photos. It is laid out from the computer's day counts before any shot loads (so the scroll bar
  // and the month scrubber are right at once), only the rows near the screen are drawn, and shots
  // are fetched a page at a time as they come into view (src/mobile/timeline.rs). Pinch changes the
  // columns; in Select mode a tap or a sideways drag picks shots, across days, up to MAX_SHARE.
  import { tick, untrack } from "svelte";
  import { SvelteMap } from "svelte/reactivity";
  import * as api from "./api";
  import type { Shot } from "./api";
  import {
    DEFAULT_COLS,
    MAX_SHARE,
    clampCols,
    dayLabel,
    dragRange,
    layout,
    monthLabel,
    months,
    nextFetch,
    pinchCols,
    rowAt,
    scrubY,
    shotWords,
    visible,
    yOf,
  } from "./logic";

  let {
    picks,
    active,
    selecting,
    selected = $bindable(new Map<string, Shot>()),
    onopen,
    onerror,
    onall,
  }: {
    picks: boolean;
    active: boolean;
    selecting: boolean;
    selected?: Map<string, Shot>;
    onopen: (shots: Shot[], index: number) => void;
    onerror: (e: unknown) => void;
    onall: () => void;
  } = $props();

  const COLS = "siftshot.cols";
  function loadCols(): number {
    try {
      return clampCols(Number(localStorage.getItem(COLS)) || DEFAULT_COLS);
    } catch {
      return DEFAULT_COLS;
    }
  }

  let index = $state<api.TimelineDays | null>(null);
  let cols = $state(loadCols());
  let width = $state(typeof innerWidth === "number" ? innerWidth : 390);
  let vh = $state(typeof innerHeight === "number" ? innerHeight : 800);
  let scroll = $state(0);
  let top0 = $state(0);
  let loaded = $state(0);
  let el: HTMLElement | undefined = $state();
  const shots = new SvelteMap<number, Shot | null>();
  const cursors = new Map<number, string>();
  let gen = 0;
  let fetching = false;

  const lay = $derived(index ? layout(index.days, cols, width) : null);
  const range = $derived(lay && active ? visible(lay, scroll - top0, scroll - top0 + vh) : ([0, -1] as [number, number]));
  const rows = $derived(lay ? lay.rows.slice(range[0], range[1] + 1) : []);
  const current = $derived(lay && lay.rows.length ? lay.rows[rowAt(lay, Math.max(0, scroll - top0) + 1)] : null);
  const marks = $derived(lay ? months(lay) : []);

  async function load(p: boolean) {
    const g = ++gen;
    shots.clear();
    cursors.clear();
    index = null;
    try {
      const i = await api.timelineDays(p);
      if (g === gen) index = i;
    } catch (e) {
      if (g === gen) onerror(e);
    }
  }
  // Laid out again when the filter changes (only `picks` is read here: the load writes the rest).
  $effect(() => {
    const p = picks;
    untrack(() => void load(p));
  });

  /** Fetch what's on screen, a page at a time, until it's all here. */
  async function fill() {
    if (fetching || !lay || !index || range[1] < range[0]) return;
    const tiles = rows.filter((r) => r.kind === "tiles");
    if (!tiles.length) return;
    const from = tiles[0].start;
    const last = tiles[tiles.length - 1];
    const to = last.start + (last.kind === "tiles" ? last.count : 0) - 1;
    const f = nextFetch(lay, (p) => shots.has(p), cursors, from, to);
    if (!f) return;
    const g = gen;
    fetching = true;
    try {
      const page = await api.timeline(picks, f, Math.min(300, Math.max(60, to - f.pos + 1)));
      if (g !== gen) return;
      if (page.version !== index.version) {
        void load(picks); // new photos or picks on the computer: lay out again
        return;
      }
      page.shots.forEach((s, i) => shots.set(f.pos + i, s));
      if (page.next) cursors.set(f.pos + page.shots.length, page.next);
      if (!page.shots.length) for (let p = f.pos; p <= to; p++) shots.set(p, null);
    } catch (e) {
      if (g === gen) onerror(e);
      return;
    } finally {
      fetching = false;
    }
    loaded++;
  }
  $effect(() => {
    void range;
    void loaded;
    untrack(() => void fill());
  });

  function measure() {
    scroll = scrollY;
    vh = innerHeight;
    if (el) {
      width = el.clientWidth || width;
      top0 = el.getBoundingClientRect().top + scrollY;
    }
  }
  let frame = 0;
  function onscroll() {
    if (!active || frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      measure();
    });
  }
  $effect(() => {
    if (active && lay) void tick().then(measure);
  });

  /** The first shot on screen (kept on top when the columns change). */
  function topShot(): number {
    if (!lay || !lay.rows.length) return 0;
    return lay.rows[rowAt(lay, Math.max(0, scrollY - top0))].start;
  }

  async function setCols(n: number, anchor: number) {
    if (n === cols) return;
    cols = n;
    try {
      localStorage.setItem(COLS, String(n));
    } catch {
      /* this visit only */
    }
    await tick();
    if (lay) scrollTo({ top: top0 + yOf(lay, anchor), behavior: "instant" });
    measure();
  }

  // ---------- touch: pinch for columns, drag to select ----------

  let pinch: { d: number; cols: number; anchor: number } | null = null;
  let drag: { anchor: number; x: number; y: number; base: Map<string, Shot>; on: boolean | null } | null = null;
  let dragged = false;
  const dist = (t: TouchList) => Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
  const posOf = (x: number, y: number) => {
    const t = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-pos]");
    return t ? Number(t.dataset.pos) : null;
  };

  function touches(node: HTMLElement) {
    const start = (e: TouchEvent) => {
      dragged = false;
      if (e.touches.length === 2) {
        drag = null;
        pinch = { d: dist(e.touches), cols, anchor: topShot() };
        return;
      }
      const p = selecting ? posOf(e.touches[0].clientX, e.touches[0].clientY) : null;
      drag = p === null ? null : { anchor: p, x: e.touches[0].clientX, y: e.touches[0].clientY, base: new Map(selected), on: null };
    };
    const move = (e: TouchEvent) => {
      if (pinch && e.touches.length === 2) {
        e.preventDefault();
        void setCols(pinchCols(pinch.cols, dist(e.touches) / pinch.d), pinch.anchor);
        return;
      }
      if (!drag) return;
      const t = e.touches[0];
      if (drag.on === null) {
        const dx = t.clientX - drag.x;
        const dy = t.clientY - drag.y;
        if (Math.abs(dx) + Math.abs(dy) < 10) return;
        // Sideways first selects; up or down first scrolls, as in Photos.
        drag.on = Math.abs(dx) > Math.abs(dy);
        if (!drag.on) {
          drag = null;
          return;
        }
      }
      e.preventDefault();
      dragged = true;
      const p = posOf(t.clientX, t.clientY);
      if (p === null) return;
      const next = new Map(drag.base);
      for (const i of dragRange(drag.anchor, p, MAX_SHARE)) {
        const s = shots.get(i);
        if (s && next.size < MAX_SHARE) next.set(s.id, s);
      }
      selected = next;
    };
    const end = () => {
      pinch = null;
      drag = null;
    };
    // iOS Safari zooms the page on its own pinch gesture unless told not to.
    const gesture = (e: Event) => e.preventDefault();
    node.addEventListener("touchstart", start, { passive: true });
    node.addEventListener("touchmove", move, { passive: false });
    node.addEventListener("touchend", end);
    node.addEventListener("touchcancel", end);
    node.addEventListener("gesturestart", gesture);
    return {
      destroy() {
        node.removeEventListener("touchstart", start);
        node.removeEventListener("touchmove", move);
        node.removeEventListener("touchend", end);
        node.removeEventListener("touchcancel", end);
        node.removeEventListener("gesturestart", gesture);
      },
    };
  }

  function tap(pos: number) {
    if (dragged) return;
    const s = shots.get(pos);
    if (!s) return;
    if (selecting) {
      const next = new Map(selected);
      if (next.has(s.id)) next.delete(s.id);
      else if (next.size < MAX_SHARE) next.set(s.id, s);
      selected = next;
      return;
    }
    // The loupe swipes through the run of shots already on the phone around this one.
    let a = pos;
    while (a > 0 && shots.get(a - 1)) a--;
    let b = pos;
    while (shots.get(b + 1)) b++;
    const run: Shot[] = [];
    for (let i = a; i <= b; i++) run.push(shots.get(i) as Shot);
    onopen(run, pos - a);
  }

  // ---------- the scrubber: jump by month ----------

  let track: HTMLElement | undefined = $state();
  let scrubbing = $state<string | null>(null);
  const thumbAt = $derived(lay && lay.height > vh ? Math.min(1, Math.max(0, (scroll - top0) / (lay.height - vh))) : 0);
  function scrubTo(clientY: number) {
    if (!lay || !track) return;
    const r = track.getBoundingClientRect();
    const y = scrubY((clientY - r.top) / r.height, lay.height, vh);
    scrollTo({ top: top0 + y, behavior: "instant" });
    scrubbing = monthLabel(lay.rows[rowAt(lay, y)]?.day ?? "");
  }
  function scrubKey(e: KeyboardEvent) {
    if (!lay) return;
    const at = marks.findIndex((m) => m.y > scroll - top0 + 1) - 1;
    const i = e.key === "PageDown" || e.key === "ArrowDown" ? at + 1 : e.key === "PageUp" || e.key === "ArrowUp" ? Math.max(0, at - (marks[at]?.y === scroll - top0 ? 1 : 0)) : -1;
    if (i < 0 || i >= marks.length) return;
    e.preventDefault();
    scrollTo({ top: top0 + marks[i].y, behavior: "instant" });
  }
</script>

<svelte:window onscroll={onscroll} onresize={measure} />

{#if index && !index.total}
  <p class="wait">
    {#if picks}No picks yet. Pick photos in Siftshot on the computer, or <button class="link" onclick={onall}>show all photos</button>.
    {:else}No photos in the library yet.{/if}
  </p>
{:else if !index}
  <p class="wait">Loading…</p>
{/if}

<div class="timeline" hidden={!index?.total}>
  {#if current}
    <div class="sticky" aria-hidden="true">{dayLabel(current.day)}</div>
  {/if}
  <div class="rows" bind:this={el} use:touches style:height={`${lay?.height ?? 0}px`} class:selecting role="list" aria-label="All photos, newest first">
    {#each rows as r (`${r.kind}${r.start}${r.y}`)}
      {#if r.kind === "day"}
        <h2 class="day" style:top={`${r.y}px`} role="listitem">{dayLabel(r.day)}</h2>
      {:else}
        <div class="row" style:top={`${r.y}px`} style:height={`${r.h}px`} style:grid-template-columns={`repeat(${cols}, 1fr)`} role="listitem">
          {#each { length: r.count } as _, k (r.start + k)}
            {@const pos = r.start + k}
            {@const s = shots.get(pos)}
            {#if s}
              <button
                class="tile"
                class:sel={selected.has(s.id)}
                data-pos={pos}
                aria-pressed={selecting ? selected.has(s.id) : undefined}
                aria-label={shotWords(s)}
                onclick={() => tap(pos)}
              >
                <img src={s.thumb} alt="" loading="lazy" decoding="async" draggable="false" />
                {#if s.video}<span class="badge" aria-hidden="true">▶</span>{/if}
                {#if s.flag === "pick" && !picks}<span class="flag" aria-hidden="true">●</span>{/if}
                {#if selecting}<span class="check" aria-hidden="true">{selected.has(s.id) ? "✓" : ""}</span>{/if}
              </button>
            {:else}
              <span class="tile empty" data-pos={pos} aria-hidden="true"></span>
            {/if}
          {/each}
        </div>
      {/if}
    {/each}
  </div>
  {#if lay && lay.height > vh * 2 && active}
    <div
      class="scrub"
      bind:this={track}
      role="slider"
      tabindex="0"
      aria-label="Jump to a month"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(thumbAt * 100)}
      aria-valuetext={current ? monthLabel(current.day) : ""}
      onkeydown={scrubKey}
      onpointerdown={(e) => {
        (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
        scrubTo(e.clientY);
      }}
      onpointermove={(e) => {
        if (scrubbing !== null) scrubTo(e.clientY);
      }}
      onpointerup={() => (scrubbing = null)}
      onpointercancel={() => (scrubbing = null)}
    >
      <span class="handle" style:top={`${thumbAt * 100}%`}>
        {#if scrubbing !== null}<span class="bubble">{scrubbing}</span>{/if}
      </span>
    </div>
  {/if}
</div>

<style>
  .wait { color: var(--stage-muted); text-align: center; padding: 32px 16px; }
  .link { min-height: 0; min-width: 0; padding: 0; border: 0; background: none; color: var(--accent-text); text-decoration: underline; }
  .timeline { position: relative; }
  /* The day at the top of the screen, over the pictures (a zero-height bar that sticks under the header). */
  .sticky {
    position: sticky; top: var(--top-h, 0px); z-index: 4; height: 0; overflow: visible; pointer-events: none;
    padding: 0 calc(env(safe-area-inset-left) + 12px); line-height: 2.2;
    font-weight: 600; font-size: var(--step-0); color: var(--scrim-fg); text-shadow: 0 1px 3px oklch(0 0 0 / 0.9);
  }
  .rows { position: relative; margin: 0 env(safe-area-inset-right) 0 env(safe-area-inset-left); }
  .rows.selecting { touch-action: pan-y; }
  .day { position: absolute; left: 0; right: 0; height: 40px; margin: 0; padding: 0 12px; display: flex; align-items: flex-end; padding-bottom: 6px; font-size: var(--step-0); font-weight: 600; color: var(--stage-muted); }
  .row { position: absolute; left: 0; right: 0; display: grid; gap: 2px; padding-bottom: 2px; }
  .tile { position: relative; min-height: 0; min-width: 0; width: 100%; height: 100%; padding: 0; border: 0; border-radius: 0; background: var(--stage-well); overflow: hidden; display: block; -webkit-touch-callout: none; user-select: none; -webkit-user-select: none; }
  .tile img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .empty { display: block; }
  .tile.sel { outline: 3px solid var(--accent); outline-offset: -3px; }
  .tile.sel img { opacity: 0.75; }
  .badge, .flag, .check { position: absolute; color: var(--scrim-fg); background: var(--scrim); border-radius: var(--r1); padding: 0 5px; font-size: var(--step--1); line-height: 1.6; }
  .badge { left: 4px; bottom: 4px; }
  .flag { right: 4px; top: 4px; color: var(--accent-text); }
  .check { right: 4px; bottom: 4px; min-width: 1.6em; text-align: center; border: 1px solid var(--scrim-fg); }
  .scrub {
    position: fixed; z-index: 7; right: env(safe-area-inset-right); width: 28px;
    top: calc(var(--top-h, 0px) + 32px); bottom: calc(env(safe-area-inset-bottom) + 24px); touch-action: none;
  }
  .scrub:focus-visible { outline: 2px solid var(--focus); outline-offset: -2px; }
  .handle { position: absolute; right: 4px; width: 20px; height: 36px; margin-top: -18px; border-radius: var(--r3); background: var(--scrim); border: 1px solid var(--stage-line); }
  .bubble { position: absolute; right: 28px; top: 4px; white-space: nowrap; padding: 2px 10px; border-radius: var(--r2); background: var(--stage-raised); color: var(--stage-fg); font-size: var(--step-0); }
</style>
