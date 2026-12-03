<script lang="ts">
  // The Spot tool (stream DUST2, J5-11), over the develop view like CropOverlay: a click puts a spot
  // where the cursor is (the brush's size: [ ] or the scroll wheel), a drag moves a spot, the selected
  // spot's source (dashed) can be dragged elsewhere. Spots are kept in sensor coordinates; `view` says
  // how the photo is drawn (orientation, lens, straighten, crop) so a point here maps back to the sensor
  // (lib/gldust.ts). Every spot is a button: Tab reaches each, arrows move it (Shift: further), Alt/⌥ +
  // arrows move its source, [ ] resize it and Delete removes it (keys.ts).
  import type { Spot_Serialize as Spot } from "../lib/bindings";
  import { radiusInView, sensorToView, sourceOffset, viewToSensor, type SpotView } from "../lib/gpu/spots";
  let {
    rect, view, spots, brush, selected = $bindable(-1), shown = true, done = 0, aspect, onadd, onmove, onsource, onwheel,
  }: {
    rect: { left: number; top: number; width: number; height: number };
    view: SpotView;
    /** The edit's spots (those "Remove dust" placed are drawn faintly and can't be picked). */
    spots: Spot[];
    /** The size the next spot gets (fraction of the long edge). */
    brush: number;
    /** Index in `spots` of the selected hand spot, or -1. */
    selected?: number;
    /** H hides the circles; clicks still place spots (as in Lightroom). */
    shown?: boolean;
    /** Spot actions finished and saved (`data-done`: the UI test waits on it). */
    done?: number;
    /** The sensor's width / height, for source offsets. */
    aspect: number;
    onadd: (x: number, y: number) => void;
    /** A spot moved to sensor (x, y); `commit` once the drag (or key press) ends. */
    onmove: (i: number, x: number, y: number, commit: boolean) => void;
    /** The selected spot's source dragged to an offset (fractions of the long edge, sensor axes). */
    onsource: (i: number, dx: number, dy: number) => void;
    /** The scroll wheel: a factor for the selected spot's size, else the brush's. */
    onwheel: (factor: number) => void;
  } = $props();

  const hand = $derived(spots.map((s, i) => ({ s, i })).filter((x) => !x.s.auto));
  /** Where a spot sits on the overlay (px) and its radius (px). */
  function at(s: { x: number; y: number; r: number }) {
    const [u, q] = sensorToView(view, s.x, s.y);
    return { x: u * rect.width, y: q * rect.height, r: Math.max(3, radiusInView(view, s.r) * rect.width) };
  }
  /** The selected spot's source on the overlay (px), from its heal offset. */
  function sourceAt(s: Spot) {
    const h = s.heal;
    if (!h) return null;
    const fw = aspect >= 1 ? 1 : aspect, fh = aspect >= 1 ? 1 / aspect : 1;
    return at({ x: s.x + h.dx / fw, y: s.y + h.dy / fh, r: s.r });
  }
  let el: HTMLDivElement;
  /** A press in progress: what it holds, where it started (client px), whether it moved. */
  let drag = $state<null | { mode: "add" | "move" | "source"; i: number; x0: number; y0: number; moved: boolean; sx: number; sy: number }>(null);
  /** The source being dragged (overlay px), drawn there until the drop is saved. */
  let srcDrag = $state<{ x: number; y: number } | null>(null);
  let hover = $state<{ x: number; y: number } | null>(null);

  const local = (e: { clientX: number; clientY: number }) => {
    const r = el.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  };
  const toSensor = (p: { x: number; y: number }) => viewToSensor(view, p.x / rect.width, p.y / rect.height);

  /** The main button went down (a pointerdown, or a chorded press: WebKitGTK can report the secondary
   *  button as still held after a context menu, so the press arrives as a move with `button` 0). */
  function press(e: PointerEvent) {
    if (e.button !== 0 || !e.isPrimary) return;
    e.preventDefault(); e.stopPropagation();
    try { el.setPointerCapture(e.pointerId); } catch { /* a synthetic or finished pointer */ }
    const t = (e.target as HTMLElement).closest<HTMLElement>("[data-spot], [data-source]");
    const i = t ? +(t.dataset.spot ?? t.dataset.source ?? -1) : -1;
    const mode = t?.dataset.source != null ? "source" : t ? "move" : "add";
    const s = spots[i];
    if (mode === "move") selected = i;
    const p = mode === "source" && s ? sourceAt(s) : s ? at(s) : null;
    drag = { mode, i, x0: e.clientX, y0: e.clientY, moved: false, sx: p?.x ?? 0, sy: p?.y ?? 0 };
  }
  function move(e: PointerEvent) {
    hover = local(e);
    if (!drag && e.button === 0 && e.buttons & 1) { press(e); return; }
    if (!drag || !e.isPrimary) return;
    if (!(e.buttons & 1)) { end(e); return; }
    const dx = e.clientX - drag.x0, dy = e.clientY - drag.y0;
    if (!drag.moved && Math.hypot(dx, dy) < 4) return;
    drag.moved = true;
    if (drag.mode === "move") { const [x, y] = toSensor({ x: drag.sx + dx, y: drag.sy + dy }); onmove(drag.i, x, y, false); }
    else if (drag.mode === "source") srcDrag = { x: drag.sx + dx, y: drag.sy + dy };
  }
  function end(e: PointerEvent) {
    const d = drag;
    drag = null;
    if (!d) return;
    const dx = e.clientX - d.x0, dy = e.clientY - d.y0;
    if (d.mode === "add" && !d.moved) { const [x, y] = toSensor(local(e)); onadd(x, y); }
    else if (d.mode === "move" && d.moved) { const [x, y] = toSensor({ x: d.sx + dx, y: d.sy + dy }); onmove(d.i, x, y, true); }
    else if (d.mode === "source" && d.moved && spots[d.i]) {
      const s = spots[d.i], [sx, sy] = toSensor({ x: d.sx + dx, y: d.sy + dy });
      const [ox, oy] = sourceOffset(s.x, s.y, sx, sy, aspect);
      onsource(d.i, ox, oy);
    }
    srcDrag = null;
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    onwheel(Math.exp(-Math.max(-200, Math.min(200, e.deltaY)) * 0.002));
  }
  /** Keys on a focused spot: arrows move it a little (Shift: further), Alt/⌥ + arrows its source. */
  function keys(e: KeyboardEvent, i: number) {
    const d = e.key === "ArrowLeft" ? [-1, 0] : e.key === "ArrowRight" ? [1, 0] : e.key === "ArrowUp" ? [0, -1] : e.key === "ArrowDown" ? [0, 1] : null;
    if (!d) return;
    e.preventDefault(); e.stopPropagation();
    const s = spots[i], step = (e.shiftKey ? 20 : 4);
    if (e.altKey) {
      const p = sourceAt(s);
      if (!p) return;
      const [sx, sy] = toSensor({ x: p.x + d[0] * step, y: p.y + d[1] * step });
      const [ox, oy] = sourceOffset(s.x, s.y, sx, sy, aspect);
      onsource(i, ox, oy);
    } else {
      const p = at(s), [x, y] = toSensor({ x: p.x + d[0] * step, y: p.y + d[1] * step });
      onmove(i, x, y, true);
    }
  }
  const label = (k: number, n: number) => `Spot ${k + 1} of ${n} placed by hand`;
  const brushPx = $derived(Math.max(3, radiusInView(view, brush) * rect.width));
  // The wheel sizes spots instead of scrolling: a listener that may prevent the default.
  $effect(() => {
    const node = el;
    node.addEventListener("wheel", wheel, { passive: false });
    return () => node.removeEventListener("wheel", wheel);
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (the pointer places spots on the photo; each spot is a button, the keyboard places nothing new: the panel says so) -->
<div class="spots" bind:this={el} data-done={done} style:left={`${rect.left}px`} style:top={`${rect.top}px`} style:width={`${rect.width}px`} style:height={`${rect.height}px`}
  role="group" aria-label={`Spot tool: ${hand.length === 1 ? "1 spot" : `${hand.length} spots`} placed by hand. Click the photo to take out a speck.`}
  onpointerdown={press} onpointermove={move} onpointerup={end} onpointercancel={() => { drag = null; srcDrag = null; }}
  onpointerleave={() => (hover = null)}>
  {#if shown}
    {#each spots as s, i (i)}
      {#if s.auto}
        {@const p = at(s)}
        <span class="auto" style:left={`${p.x}px`} style:top={`${p.y}px`} style:width={`${2 * p.r}px`} style:height={`${2 * p.r}px`}></span>
      {/if}
    {/each}
    {#each hand as { s, i }, k (i)}
      {@const p = at(s)}
      <!-- At least 24 px to press (WCAG 2.5.8) however small the circle drawn inside it. -->
      <button type="button" class="spot" class:sel={selected === i} data-spot={i} aria-pressed={selected === i} aria-label={label(k, hand.length)}
        style:left={`${p.x}px`} style:top={`${p.y}px`} style:width={`${Math.max(24, 2 * p.r)}px`} style:height={`${Math.max(24, 2 * p.r)}px`} style:--d={`${2 * p.r}px`}
        onfocus={() => (selected = i)} onkeydown={(e) => keys(e, i)}></button>
    {/each}
    {#if selected >= 0 && spots[selected] && !spots[selected].auto}
      {@const s = spots[selected]}
      {@const p = at(s)}
      {@const q = srcDrag ? { ...srcDrag, r: p.r } : sourceAt(s)}
      {#if q}
        <svg class="link" width={rect.width} height={rect.height} aria-hidden="true"><line x1={p.x} y1={p.y} x2={q.x} y2={q.y} /></svg>
        <span class="source" data-source={selected} title="The source: drag it to heal from somewhere else (Alt/⌥ + arrows)"
          style:left={`${q.x}px`} style:top={`${q.y}px`} style:width={`${2 * p.r}px`} style:height={`${2 * p.r}px`}></span>
      {/if}
    {/if}
  {/if}
  {#if hover && !drag}<span class="brush" aria-hidden="true" style:left={`${hover.x}px`} style:top={`${hover.y}px`} style:width={`${2 * brushPx}px`} style:height={`${2 * brushPx}px`}></span>{/if}
</div>

<style>
  .spots { position: absolute; cursor: crosshair; touch-action: none; overflow: hidden; }
  .spot, .source, .auto, .brush { position: absolute; translate: -50% -50%; border-radius: 50%; box-sizing: border-box; padding: 0; }
  .spot { border: 0; background: transparent; cursor: move; }
  .spot::before { content: ""; position: absolute; left: 50%; top: 50%; width: var(--d); height: var(--d); translate: -50% -50%; box-sizing: border-box; border-radius: 50%;
    border: 2px solid oklch(1 0 0 / 0.9); box-shadow: 0 0 0 1px oklch(0 0 0 / 0.6), inset 0 0 0 1px oklch(0 0 0 / 0.6); }
  .spot.sel::before { border-color: var(--accent); }
  .spot:focus-visible { outline: 2px solid var(--accent); outline-offset: 3px; }
  .source { border: 2px dashed oklch(1 0 0 / 0.85); box-shadow: 0 0 0 1px oklch(0 0 0 / 0.5); cursor: grab; }
  .auto { border: 1px dotted oklch(1 0 0 / 0.5); pointer-events: none; }
  .brush { border: 1px solid oklch(1 0 0 / 0.6); pointer-events: none; }
  .link { position: absolute; inset: 0; pointer-events: none; }
  .link line { stroke: oklch(1 0 0 / 0.8); stroke-width: 1; stroke-dasharray: 3 3; }
</style>
