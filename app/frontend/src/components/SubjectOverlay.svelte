<script lang="ts">
  // Subjects marked by hand (stream AIEDIT), over the Edit view like SpotOverlay: a click marks a
  // subject where the cursor is, a press-and-drag on the photo marks one sized by the drag, a drag on a
  // mark moves it and a drag on its handle sizes it. Marks are in the coordinates of the cropped output
  // (x, y fractions of it, r a share of its long edge): exactly what the overlay covers. Every mark is a
  // button: Tab reaches each, arrows move it (Shift: further); [ ] size it and Delete removes it
  // (lib/keys.ts: spot-smaller, spot-bigger, spot-delete, which act on marks while Subjects is on).
  import type { Subject } from "../lib/bindings";
  let {
    rect, subjects, selected = $bindable(-1), done = 0, onchange,
  }: {
    rect: { left: number; top: number; width: number; height: number };
    subjects: Subject[];
    selected?: number;
    /** Marks saved (`data-done`: the UI test waits on it). */
    done?: number;
    /** The marks changed: `words` names it for Undo ("Subject added"); `commit` once the drag ends. */
    onchange: (next: Subject[], words: string, commit: boolean) => void;
  } = $props();

  /** A new mark's radius when clicked without a drag (share of the long edge). */
  const DEFAULT_R = 0.08;
  const long = $derived(Math.max(rect.width, rect.height, 1));
  const at = (s: Subject) => ({ x: s.x * rect.width, y: s.y * rect.height, r: Math.max(6, s.r * long) });
  const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);
  let el: HTMLDivElement;
  let drag = $state<null | { mode: "add" | "move" | "size"; i: number; x0: number; y0: number; moved: boolean; start: Subject | null }>(null);
  /** The mark being drawn (overlay fractions), until the drop. */
  let draft = $state<Subject | null>(null);
  const local = (e: { clientX: number; clientY: number }) => {
    const r = el.getBoundingClientRect();
    return { x: (e.clientX - r.left) / rect.width, y: (e.clientY - r.top) / rect.height };
  };
  function press(e: PointerEvent) {
    if (e.button !== 0 || !e.isPrimary) return;
    e.preventDefault(); e.stopPropagation();
    try { el.setPointerCapture(e.pointerId); } catch { /* a synthetic or finished pointer */ }
    const t = (e.target as HTMLElement).closest<HTMLElement>("[data-subject], [data-handle]");
    const i = t ? +(t.dataset.subject ?? t.dataset.handle ?? -1) : -1;
    const mode = t?.dataset.handle != null ? "size" : t ? "move" : "add";
    if (i >= 0) selected = i;
    drag = { mode, i, x0: e.clientX, y0: e.clientY, moved: false, start: i >= 0 ? { ...subjects[i] } : null };
  }
  function changedTo(d: NonNullable<typeof drag>, e: PointerEvent): Subject[] | null {
    const p = local(e), dx = (e.clientX - d.x0) / rect.width, dy = (e.clientY - d.y0) / rect.height;
    const list = subjects.map((s) => ({ ...s }));
    if (d.mode === "move" && d.start) list[d.i] = { ...d.start, x: clamp(d.start.x + dx, 0, 1), y: clamp(d.start.y + dy, 0, 1) };
    else if (d.mode === "size" && d.start) {
      const c = at(d.start), q = { x: p.x * rect.width, y: p.y * rect.height };
      list[d.i] = { ...d.start, r: clamp(Math.hypot(q.x - c.x, q.y - c.y) / long, 0.01, 1) };
    } else return null;
    return list;
  }
  function move(e: PointerEvent) {
    if (!drag || !e.isPrimary) return;
    if (!(e.buttons & 1)) { end(e); return; }
    if (!drag.moved && Math.hypot(e.clientX - drag.x0, e.clientY - drag.y0) < 4) return;
    drag.moved = true;
    if (drag.mode === "add") {
      const a = local({ clientX: drag.x0, clientY: drag.y0 }), p = local(e);
      draft = { x: a.x, y: a.y, r: clamp(Math.hypot((p.x - a.x) * rect.width, (p.y - a.y) * rect.height) / long, 0.01, 1) };
      return;
    }
    const next = changedTo(drag, e);
    if (next) onchange(next, drag.mode === "move" ? "Subject moved" : "Subject resized", false);
  }
  function end(e: PointerEvent) {
    const d = drag;
    drag = null;
    if (!d) return;
    if (d.mode === "add") {
      const a = local({ clientX: d.x0, clientY: d.y0 });
      const s = d.moved && draft ? draft : { x: clamp(a.x, 0, 1), y: clamp(a.y, 0, 1), r: DEFAULT_R };
      draft = null;
      selected = subjects.length;
      onchange([...subjects.map((x) => ({ ...x })), s], "Subject added", true);
    } else if (d.moved) {
      const next = changedTo(d, e);
      if (next) onchange(next, d.mode === "move" ? "Subject moved" : "Subject resized", true);
    }
  }
  /** Arrows on a focused mark move it a little (Shift: further). */
  function keys(e: KeyboardEvent, i: number) {
    const d = e.key === "ArrowLeft" ? [-1, 0] : e.key === "ArrowRight" ? [1, 0] : e.key === "ArrowUp" ? [0, -1] : e.key === "ArrowDown" ? [0, 1] : null;
    if (!d) return;
    e.preventDefault(); e.stopPropagation();
    const step = e.shiftKey ? 20 : 4, s = subjects[i];
    const list = subjects.map((x) => ({ ...x }));
    list[i] = { ...s, x: clamp(s.x + (d[0] * step) / rect.width, 0, 1), y: clamp(s.y + (d[1] * step) / rect.height, 0, 1) };
    onchange(list, "Subject moved", true);
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (the pointer marks subjects on the photo; each mark is a button, the panel says how) -->
<div class="subjects" bind:this={el} data-done={done} data-count={subjects.length} style:left={`${rect.left}px`} style:top={`${rect.top}px`} style:width={`${rect.width}px`} style:height={`${rect.height}px`}
  role="group" aria-label={`Subjects: ${subjects.length === 1 ? "1 marked" : `${subjects.length} marked`}. Click the photo to mark one.`}
  onpointerdown={press} onpointermove={move} onpointerup={end} onpointercancel={() => { drag = null; draft = null; }}>
  {#each subjects as s, i (i)}
    {@const p = at(s)}
    <button type="button" class="subject" class:sel={selected === i} data-subject={i} aria-pressed={selected === i} aria-label={`Subject ${i + 1} of ${subjects.length}`}
      style:left={`${p.x}px`} style:top={`${p.y}px`} style:width={`${Math.max(24, 2 * p.r)}px`} style:height={`${Math.max(24, 2 * p.r)}px`} style:--d={`${2 * p.r}px`}
      onfocus={() => (selected = i)} onkeydown={(e) => keys(e, i)}><span class="num" aria-hidden="true">{i + 1}</span></button>
    {#if selected === i}
      <span class="handle" data-handle={i} title="Drag to size the mark ([ ])" style:left={`${p.x + p.r}px`} style:top={`${p.y}px`}></span>
    {/if}
  {/each}
  {#if draft}
    {@const p = at(draft)}
    <span class="draft" aria-hidden="true" style:left={`${p.x}px`} style:top={`${p.y}px`} style:width={`${2 * p.r}px`} style:height={`${2 * p.r}px`}></span>
  {/if}
</div>

<style>
  .subjects { position: absolute; cursor: crosshair; touch-action: none; overflow: hidden; }
  .subject, .draft, .handle { position: absolute; translate: -50% -50%; border-radius: 50%; box-sizing: border-box; padding: 0; }
  .subject { border: 0; background: transparent; cursor: move; color: oklch(1 0 0); }
  .subject::before { content: ""; position: absolute; left: 50%; top: 50%; width: var(--d); height: var(--d); translate: -50% -50%; box-sizing: border-box; border-radius: 50%;
    border: 2px solid oklch(0.85 0.15 90 / 0.95); box-shadow: 0 0 0 1px oklch(0 0 0 / 0.6), inset 0 0 0 1px oklch(0 0 0 / 0.6); }
  .subject.sel::before { border-color: var(--accent); border-width: 3px; }
  .subject:focus-visible { outline: 2px solid var(--accent); outline-offset: 3px; }
  .num { position: absolute; left: 50%; top: 50%; translate: -50% -50%; font: 600 var(--step--1) var(--font-ui); text-shadow: 0 0 3px oklch(0 0 0); }
  .handle { width: 12px; height: 12px; background: var(--accent); border: 1px solid oklch(0 0 0 / 0.6); cursor: ew-resize; border-radius: var(--r1); }
  .draft { border: 2px dashed oklch(0.85 0.15 90 / 0.9); pointer-events: none; }
</style>
