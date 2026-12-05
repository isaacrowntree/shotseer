<script lang="ts">
  // The histogram, docked at the top of the right panel as in Lightroom (Edit's panel; in the loupe a
  // panel of its own), shown and hidden with Ctrl/⌘+0 or View › Histogram. Lightroom's and LightCraft's:
  // R, G, B with their overlaps; the clip warnings in the top corners (filled in the clipped channels'
  // colour, a click or J shows the clipped pixels on the photo); in Edit the plot's tonal zones name a
  // Light slider under the pointer, a sideways drag moves it (one undo step), a double-click resets it.
  import { SLIDERS, type Edit_Serialize as Edit } from "../lib/bindings";
  import { BINS, bands, clipWords, clipping, dragged, heights, quantized, warnColour, zoneAt, type Hist, type Zone } from "../lib/histogram";
  import { kbd } from "../lib/format";
  import { onResize } from "../lib/observe";

  let {
    hist, shadows, highlights, onclip, onclose, note = null, info = [], edit = null, onchange,
  }: {
    hist: Hist | null;
    shadows: boolean;
    highlights: boolean;
    onclip: (which: "shadows" | "highlights" | "both") => void;
    onclose: () => void;
    /** A line under the plot (HDR shown: what it counts). */
    note?: string | null;
    /** The shot's settings under the plot, as Lightroom's: ISO, focal length, aperture, shutter. */
    info?: string[];
    /** Edit: the photo's edit, for the zones (null in the loupe: no zones). */
    edit?: Edit | null;
    onchange?: (e: Edit, commit: boolean) => void;
  } = $props();

  /** The plot's height; its width is the panel's. */
  const H = 112;
  let plot = $state<HTMLCanvasElement>();
  let W = $state(256);
  $effect(() => {
    const cv = plot;
    if (!cv) return;
    return onResize([cv], () => { W = Math.max(64, Math.round(cv.clientWidth)); });
  });

  // ---- Zones (Edit only) ----
  const spec = (id: string) => SLIDERS.find((s) => s.id === id)!;
  let hover = $state<Zone | null>(null);
  type Drag = { zone: Zone; x: number; value: number; moved: boolean };
  let drag = $state<Drag | null>(null);
  const zoneOf = (e: PointerEvent | MouseEvent) => {
    const r = plot!.getBoundingClientRect();
    return zoneAt((e.clientX - r.left) / r.width);
  };
  const valueOf = (id: string) => ((edit as Record<string, unknown> | null)?.[id] as number | undefined) ?? 0;
  // The drag runs on mouse events followed on the window (as the grid's tiles tell a click by
  // `mousedown`): a left press that WebKitGTK takes for a chorded button (after a right-click menu under
  // WebDriver) fires no `pointerdown`, and the window keeps the drag when the mouse leaves the plot.
  function plotDown(e: MouseEvent) {
    if (!edit || !onchange || e.button !== 0) return;
    const z = zoneOf(e);
    if (!z) return;
    e.preventDefault();
    drag = { zone: z, x: e.clientX, value: valueOf(z.id), moved: false };
    const move = (m: MouseEvent) => dragTo(m);
    const up = () => { removeEventListener("mousemove", move); removeEventListener("mouseup", up); plotUp(); };
    addEventListener("mousemove", move);
    addEventListener("mouseup", up);
  }
  function plotMove(e: PointerEvent) {
    if (!drag) hover = edit ? zoneOf(e) : null;
  }
  function dragTo(e: MouseEvent) {
    if (!drag || !edit || !onchange) return;
    const s = spec(drag.zone.id), r = plot!.getBoundingClientRect();
    const raw = dragged(s, drag.value, e.clientX - drag.x, r.width, e.shiftKey);
    const v = quantized(s, raw);
    if (v !== valueOf(drag.zone.id)) { drag.moved = true; onchange({ ...edit, [drag.zone.id]: v }, false); }
  }
  function plotUp() {
    const d = drag;
    drag = null;
    if (d?.moved && edit && onchange) onchange({ ...edit }, true);
  }
  function plotReset(e: MouseEvent) {
    const z = zoneOf(e);
    if (!z || !edit || !onchange) return;
    onchange({ ...edit, [z.id]: 0 }, true);
  }
  const active = $derived(drag?.zone ?? hover);
  const shownValue = (id: string) => {
    const s = spec(id), v = valueOf(id);
    const t = v.toFixed(s.decimals);
    return `${v > 0 ? "+" : ""}${t}${s.unit}`;
  };

  // ---- Words under the plot ----
  const clip = $derived(hist ? clipping(hist) : null);
  const pct = (f: number) => (f === 0 ? "0%" : f < 0.001 ? "<0.1%" : `${(f * 100).toFixed(1)}%`);
  const readout = $derived(active && edit ? `${spec(active.id).label}  ${shownValue(active.id)}` : null);
  /** The luma mean 0..1 (the UI test reads it: does the histogram follow the edit?). */
  const mean = $derived(hist && hist.total ? hist.luma.reduce((a, n, i) => a + n * i, 0) / hist.total / 255 : null);
  const lowWarn = $derived(hist ? warnColour(hist.lowCh) : null);
  const highWarn = $derived(hist ? warnColour(hist.highCh) : null);
  const css = (c: [number, number, number] | null) => (c ? `rgb(${c[0]} ${c[1]} ${c[2]})` : undefined);
  /** A warning's words: what clips, how much, what a click does. */
  const warnTitle = (what: "Shadows" | "Highlights", ch: { r: boolean; g: boolean; b: boolean } | undefined, share: number | undefined, shown: string) =>
    `${!ch || !clipWords(ch) ? `${what}: nothing clipped` : `${what} clipped in ${clipWords(ch)} (${pct(share ?? 0)} of the photo)`}. Click to show them on the photo in ${shown} (${kbd("clipping")}: both)`;
  const tri = { low: "1,6 13,1 13,11", high: "1,1 13,6 1,11" };

  // ---- Drawing: Lightroom's way, a column per device pixel from the baseline up: grey where all three
  // channels are, then the two still there (yellow, cyan, magenta), then the one alone ----
  $effect(() => {
    const cv = plot, h = hist, a = active, dragging = !!drag;
    if (!cv) return;
    const dpr = window.devicePixelRatio || 1;
    const pw = Math.round(W * dpr), ph = Math.round(H * dpr);
    if (cv.width !== pw || cv.height !== ph) { cv.width = pw; cv.height = ph; }
    const x = cv.getContext("2d")!;
    x.clearRect(0, 0, pw, ph);
    if (a && edit) {
      x.fillStyle = dragging ? "rgb(255 255 255 / 0.10)" : "rgb(255 255 255 / 0.05)";
      x.fillRect(Math.round(a.from * pw), 0, Math.round((a.to - a.from) * pw), ph);
    }
    if (h && h.total) {
      const [r, g, b] = heights([h.r, h.g, h.b]);
      const at = (c: Float32Array, f: number) => { const i = Math.min(BINS - 1, Math.floor(f)), j = Math.min(BINS - 1, i + 1), t = f - i; return c[i] * (1 - t) + c[j] * t; };
      const top = ph - Math.round(dpr); // a pixel's room at the top
      for (let px = 0; px < pw; px++) {
        const f = (px / Math.max(1, pw - 1)) * (BINS - 1);
        for (const [from, to, colour] of bands(at(r, f), at(g, f), at(b, f))) {
          const y0 = ph - from * top, y1 = ph - to * top;
          x.fillStyle = colour;
          x.fillRect(px, y1, 1, y0 - y1);
        }
      }
    }
    // Quarter lines over it, faint, as Lightroom's.
    x.fillStyle = "rgb(255 255 255 / 0.07)";
    for (const f of [0.25, 0.5, 0.75]) x.fillRect(Math.round(f * pw), 0, Math.max(1, Math.round(dpr)), ph);
  });
</script>

<section class="hist" id="histogram" aria-label="Histogram" data-mean={mean?.toFixed(4)}>
  <div class="title">
    <h3>Histogram</h3>
    <button class="x" type="button" id="histogram-close" title={`Hide the histogram (${kbd("histogram")}, or View › Histogram)`} onclick={onclose}><span aria-hidden="true">×</span><span class="sr">Hide the histogram</span></button>
  </div>
  <div class="plot">
    <!-- svelte-ignore a11y_no_static_element_interactions (dragging a zone is a shortcut for the Light sliders beside it, which work by keyboard) -->
    <canvas bind:this={plot} class:zones={!!edit} aria-hidden="true"
      onmousedown={plotDown} onpointermove={plotMove} onpointerleave={() => { if (!drag) hover = null; }} ondblclick={plotReset}></canvas>
    <button class="warn low" type="button" id="histogram-clip-shadows" aria-pressed={shadows} class:lit={!!lowWarn} data-clip={lowWarn ? clipWords(hist!.lowCh) : ""}
      title={warnTitle("Shadows", hist?.lowCh, clip?.low, "blue")} onclick={() => onclip("shadows")}>
      <svg viewBox="0 0 14 12" width="14" height="12" aria-hidden="true"><polygon points={tri.low} style:--warn={css(lowWarn)} /></svg><span class="sr">Show shadow clipping</span></button>
    <button class="warn high" type="button" id="histogram-clip-highlights" aria-pressed={highlights} class:lit={!!highWarn} data-clip={highWarn ? clipWords(hist!.highCh) : ""}
      title={warnTitle("Highlights", hist?.highCh, clip?.high, "red")} onclick={() => onclip("highlights")}>
      <svg viewBox="0 0 14 12" width="14" height="12" aria-hidden="true"><polygon points={tri.high} style:--warn={css(highWarn)} /></svg><span class="sr">Show highlight clipping</span></button>
  </div>
  <!-- The camera's settings, or the zone under the pointer; Edit keeps the line (no jump on hover). -->
  {#if readout || info.length || edit}<p class="readout" id="histogram-readout">{#if readout}<b>{readout}</b>{:else if info.length}{#each info as w (w)}<span>{w}</span>{/each}{:else}&nbsp;{/if}</p>{/if}
  {#if note}<p class="note">{note}</p>{/if}
</section>

<style>
  /* Lightroom's: the first thing in the right panel, the plot on a darker well, the settings centred under it. */
  .hist { padding: 6px 16px 10px; border-bottom: 1px solid oklch(1 0 0 / 0.07); font-size: var(--step--1); color: oklch(0.86 0 0); }
  .title { display: flex; align-items: center; justify-content: space-between; gap: 4px; min-height: 24px; }
  h3 { margin: 0; font: 600 var(--step-0) var(--font-ui); letter-spacing: 0.02em; color: oklch(0.85 0 0); }
  .x { width: 24px; height: 24px; border: 0; border-radius: var(--r1); background: none; color: var(--stage-muted); font-size: var(--step-1); line-height: 1; cursor: default; }
  .x:hover { color: var(--stage-fg); }
  .x:focus-visible, .warn:focus-visible { outline: 2px solid var(--stage-focus); outline-offset: 1px; }
  .plot { position: relative; }
  canvas { display: block; width: 100%; height: 112px; background: var(--stage-well); border-radius: var(--r1); }
  canvas.zones { cursor: ew-resize; }
  /* Lightroom's clip warnings, one in each top corner: a hollow outline while nothing clips; filled once
     it does, in the colour of the channels that clip (red, yellow…; white: all three, pure white or
     black); a frame while its overlay is on. */
  .warn { position: absolute; top: 0; display: grid; place-items: center; width: 24px; height: 24px; padding: 0; border: 1px solid transparent; border-radius: var(--r1); background: none; cursor: default; }
  .warn.low { left: 0; } .warn.high { right: 0; }
  .warn polygon { fill: none; stroke: var(--stage-line); stroke-width: 1.2; stroke-linejoin: round; }
  .warn.lit polygon { fill: var(--warn); stroke: var(--warn); }
  .warn[aria-pressed="true"] { border-color: var(--stage-muted); }
  .readout { display: flex; justify-content: space-evenly; gap: 8px; margin: 5px 0 0; color: var(--stage-muted); font-variant-numeric: tabular-nums; white-space: nowrap; overflow: hidden; }
  .readout b { color: var(--stage-fg); font-weight: 600; }
  .note { margin: 2px 0 0; color: var(--stage-muted); font-size: var(--step--2); text-align: center; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
  @media (forced-colors: active) { .warn.lit polygon { fill: CanvasText; } .warn polygon { stroke: CanvasText; } }
</style>
