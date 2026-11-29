<script lang="ts">
  // Lightroom-style crop frame over the straightened image: drag inside to move, handles to resize,
  // rule-of-thirds grid, optional aspect lock. Works in 0..1 coordinates of the frame.
  let { rect, crop = $bindable(), aspect = null, ruler = false, onlevel, onorient }: {
    rect: { left: number; top: number; width: number; height: number };
    crop: [number, number, number, number];
    aspect?: number | null; // width / height of the output, in pixels
    ruler?: boolean; // Straighten tool active: drag draws a line instead of moving the frame
    onlevel?: (delta: number) => void;
    /** A corner drag turned a locked ratio between landscape and portrait (Lightroom's snap): the
     *  owner turns its ratio to match; the crop already has the new shape. */
    onorient?: () => void;
  } = $props();
  // Straighten tool: draw along something that should be level (or upright).
  let line = $state<null | { x0: number; y0: number; x1: number; y1: number }>(null);
  function lineDown(e: PointerEvent) {
    if (!(ruler || e.ctrlKey || e.metaKey)) return false;
    e.preventDefault(); e.stopPropagation();
    try { (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); } catch { /* synthetic events */ }
    const x = e.clientX - (e.currentTarget as HTMLElement).getBoundingClientRect().left;
    const y = e.clientY - (e.currentTarget as HTMLElement).getBoundingClientRect().top;
    line = { x0: x, y0: y, x1: x, y1: y };
    return true;
  }
  /** Rotation that makes the drawn line level (or upright, if it's closer to vertical). */
  export function levelDelta(dx: number, dy: number) {
    const phi = (Math.atan2(dy, dx) * 180) / Math.PI; // screen angle, y down
    let a = ((phi + 90) % 180 + 180) % 180 - 90; // fold to (-90, 90]
    if (Math.abs(a) > 45) a -= Math.sign(a) * 90; // near-vertical: deviation from upright
    return -a; // positive Edit angle turns the picture clockwise
  }
  let drag: null | { mode: string; x0: number; y0: number; c0: [number, number, number, number]; turned: boolean } = null;
  const ar = $derived(aspect ? aspect / (rect.width / rect.height) : null); // aspect in normalised units

  /** Lightroom's snap: dragging a corner of a locked-ratio frame past the diagonal turns it between
   *  landscape and portrait. The shape the pointer draws from the opposite corner decides, with 10%
   *  either way before it turns (so it doesn't flicker on the diagonal). Square ratios never turn. */
  function turnedNow(m: string, dx: number, dy: number, c0: [number, number, number, number], turned: boolean) {
    if (!aspect || Math.abs(aspect - 1) < 1e-3 || m.length !== 2) return turned;
    const [x, y, w, h] = c0;
    const px = m.includes("e") ? x + w + dx : x + dx, ax = m.includes("e") ? x : x + w;
    const py = m.includes("s") ? y + h + dy : y + dy, ay = m.includes("s") ? y : y + h;
    const sw = Math.abs(px - ax) * rect.width, sh = Math.abs(py - ay) * rect.height;
    const landscape = (aspect > 1) !== turned;
    if (landscape && sh > sw * 1.1) return !turned;
    if (!landscape && sw > sh * 1.1) return !turned;
    return turned;
  }

  function down(e: PointerEvent, mode: string) {
    if (ruler || e.ctrlKey || e.metaKey) return; // let the overlay draw a straighten line
    e.preventDefault(); e.stopPropagation();
    try { (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId); } catch { /* synthetic events */ }
    drag = { mode, x0: e.clientX, y0: e.clientY, c0: [...crop] as [number, number, number, number], turned: false };
  }
  function move(e: PointerEvent) {
    if (line) {
      const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
      line = { ...line, x1: e.clientX - r.left, y1: e.clientY - r.top };
      return;
    }
    if (!drag) return;
    const dx = (e.clientX - drag.x0) / rect.width, dy = (e.clientY - drag.y0) / rect.height;
    let [x, y, w, h] = drag.c0;
    const m = drag.mode;
    if (m === "move") { x = Math.min(Math.max(0, x + dx), 1 - w); y = Math.min(Math.max(0, y + dy), 1 - h); }
    else {
      if (m.includes("w")) { const nx = Math.min(Math.max(0, x + dx), x + w - 0.05); w += x - nx; x = nx; }
      if (m.includes("e")) w = Math.min(Math.max(0.05, w + dx), 1 - x);
      if (m.includes("n")) { const ny = Math.min(Math.max(0, y + dy), y + h - 0.05); h += y - ny; y = ny; }
      if (m.includes("s")) h = Math.min(Math.max(0.05, h + dy), 1 - y);
      if (ar) {
        drag.turned = turnedNow(m, dx, dy, drag.c0, drag.turned);
        const ar = drag.turned ? 1 / aspect! / (rect.width / rect.height) : aspect! / (rect.width / rect.height);
        // Keep the aspect: follow the dragged dimension, fit inside the frame.
        if (m === "n" || m === "s") w = h * ar; else h = w / ar;
        if (x + w > 1) { w = 1 - x; h = w / ar; }
        if (y + h > 1) { h = 1 - y; w = h * ar; }
        if (m.includes("w")) x = drag.c0[0] + drag.c0[2] - w;
        if (m.includes("n")) y = drag.c0[1] + drag.c0[3] - h;
      }
    }
    crop = [x, y, w, h];
  }
  const handles = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
</script>

<div class="overlay" style:left={`${rect.left}px`} style:top={`${rect.top}px`} style:width={`${rect.width}px`} style:height={`${rect.height}px`}
  class:ruler onpointerdown={lineDown} onpointermove={move} role="presentation"
  onpointerup={() => {
    if (drag?.turned) onorient?.();
    drag = null;
    if (line) {
      const dx = line.x1 - line.x0, dy = line.y1 - line.y0;
      if (Math.hypot(dx, dy) > 20) onlevel?.(levelDelta(dx, dy));
      line = null;
    }
  }}>
  <div class="frame" role="presentation"
    style:left={`${crop[0] * 100}%`} style:top={`${crop[1] * 100}%`} style:width={`${crop[2] * 100}%`} style:height={`${crop[3] * 100}%`}
    onpointerdown={(e) => down(e, "move")}>
    <i class="third v1"></i><i class="third v2"></i><i class="third h1"></i><i class="third h2"></i>
    {#each handles as h (h)}<span class="handle {h}" role="presentation" onpointerdown={(e) => down(e, h)}></span>{/each}
  </div>
  {#if line}
    <svg class="level-line" width={rect.width} height={rect.height} aria-hidden="true">
      <line x1={line.x0} y1={line.y0} x2={line.x1} y2={line.y1} />
    </svg>
  {/if}
</div>

<style>
  .overlay { position: absolute; z-index: 3; touch-action: none; }
  .overlay.ruler, .overlay.ruler .frame, .overlay.ruler .handle { cursor: crosshair; }
  .level-line { position: absolute; inset: 0; pointer-events: none; }
  .level-line line { stroke: oklch(0.85 0.17 85); stroke-width: 2; stroke-dasharray: 6 4; }
  .frame { position: absolute; box-shadow: 0 0 0 9999px oklch(0 0 0 / 0.55); outline: 1px solid oklch(1 0 0 / 0.9); cursor: move; }
  .third { position: absolute; background: oklch(1 0 0 / 0.35); pointer-events: none; }
  .v1, .v2 { top: 0; bottom: 0; width: 1px; } .v1 { left: 33.33%; } .v2 { left: 66.66%; }
  .h1, .h2 { left: 0; right: 0; height: 1px; } .h1 { top: 33.33%; } .h2 { top: 66.66%; }
  .handle { position: absolute; width: 14px; height: 14px; background: oklch(1 0 0); border: 1px solid oklch(0 0 0 / 0.4); border-radius: var(--r1); translate: -50% -50%; }
  .nw { left: 0; top: 0; cursor: nwse-resize; } .ne { left: 100%; top: 0; cursor: nesw-resize; }
  .se { left: 100%; top: 100%; cursor: nwse-resize; } .sw { left: 0; top: 100%; cursor: nesw-resize; }
  .n { left: 50%; top: 0; cursor: ns-resize; } .s { left: 50%; top: 100%; cursor: ns-resize; }
  .e { left: 100%; top: 50%; cursor: ew-resize; } .w { left: 0; top: 50%; cursor: ew-resize; }
</style>
