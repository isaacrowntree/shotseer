<script lang="ts">
  // Compare (C) and Survey (N), stream E: choosing within a burst or a selection (Lightroom's C/N,
  // Aftershoot's Survey; J3-14). Compare puts the Select (the frame to beat, left) beside the Candidate
  // (right) with one zoom and position for both; ← → change the Candidate, ↑ makes it the Select, and
  // \ is before/after: both in one place, flipped, to spot a blink or a soft eye. Survey shows every
  // frame at once; Delete leaves one out. P/X/U, stars and labels act on the Candidate; Shift+P picks it
  // and rejects the rest in one undo step.
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys } from "../lib/marks.svelte";
  import { thumbUrl } from "../lib/api";
  import { undo } from "../lib/undo";
  import { kbd, plural, stars } from "../lib/format";
  import { kindName, verdictChips } from "../lib/stacks";
  import KeyHints from "./KeyHints.svelte";
  import type { Shot } from "../lib/types";
  import { commands } from "../lib/bindings";
  import { say } from "../lib/messages.svelte"; // ADR 0030
  import { pannable } from "../lib/cull.svelte"; // stream E2: drag pans the zoomed panes (J3-13)
  import { preload, stampOf } from "../lib/editstamps.svelte"; // stream E2: the effective edit, as in the loupe
  import { SvelteSet } from "svelte/reactivity";
  import { Lights } from "../lib/lights.svelte"; // Safelight: L dims the chrome round the frames, as in the loupe
  import { leadless } from "./LoupeReadings.svelte"; // Safelight: "Soft · 1% as sharp…", not "Soft: soft: 1%…"

  const c = $derived(app.compare!);
  const shown = $derived(c.list.filter((s) => !c.dropped.includes(s.thumb)));
  const sel = $derived(c.list[c.select]);
  const cand = $derived(c.list[c.candidate]);
  /** \ (before/after): one place, showing the Select, then the Candidate, then the Select… (Esc: both again). */
  let flip = $state<null | "select" | "candidate">(null);
  const flipped = $derived(flip !== null);
  function toggleFlip() { if (c.survey) return false; flip = flip === "select" ? "candidate" : "select"; }
  let zoom = $state(false);
  let panes: HTMLDivElement[] = $state([]);
  const title = $derived(c.list[0]?.stack && c.list.every((s) => s.stack?.id === c.list[0].stack?.id) ? `${kindName(c.list[0])} of ${c.list.length}` : plural(c.list.length, "photo"));
  /** E-A3: each person's best face across the set (on the analysis of its best frame). */
  const faces = $derived(c.list.map((s) => app.dayCull[s.id]?.faces).find((f) => f) ?? null);
  const idOf = (shotId: string) => c.list.findIndex((s) => s.id === shotId);

  function step(d: number) {
    if (!shown.length) return;
    const order = c.survey ? shown : c.list.filter((_, i) => i !== c.select);
    if (!order.length) return;
    const at = order.findIndex((s) => s.thumb === cand.thumb);
    const next = order[(Math.max(0, at) + d + order.length) % order.length];
    c.candidate = c.list.indexOf(next);
  }
  function swap() {
    if (c.survey) return;
    const s = c.select;
    c.select = c.candidate;
    c.candidate = s;
  }
  function keepOnly() {
    const keep = cand;
    const rest = c.list.filter((s) => s.thumb !== keep.thumb);
    undo.group((n) => `Picked ${keep.name}, rejected the other ${n - 1}`, () => {
      marks.set(keep, { flag: "pick" }).catch((e) => say.fail("save the flag", e));
      for (const s of rest) marks.set(s, { flag: "reject" }).catch((e) => say.fail("save the flag", e));
    });
    say.done(`Picked ${keep.name}; rejected the other ${plural(rest.length, "frame")}.`, () => { undo.pop().catch(() => {}); });
  }
  function drop() {
    if (!c.survey || shown.length <= 2) return false;
    const gone = cand.thumb;
    step(1);
    c.dropped = [...c.dropped, gone];
  }
  /** One zoom for both panes: a click toggles 100% (of the 2560 preview) at that point, scrolls follow. */
  function toggleZoom(e: MouseEvent) {
    const img = e.currentTarget as HTMLElement;
    const r = img.getBoundingClientRect();
    const fx = (e.clientX - r.left) / r.width, fy = (e.clientY - r.top) / r.height;
    zoom = !zoom;
    if (zoom) requestAnimationFrame(() => { for (const p of panes) if (p) { p.scrollLeft = fx * p.scrollWidth - p.clientWidth / 2; p.scrollTop = fy * p.scrollHeight - p.clientHeight / 2; } });
  }
  let syncing = false;
  function scrolled(i: number) {
    if (syncing) return;
    syncing = true;
    const a = panes[i];
    for (const [j, p] of panes.entries()) if (p && j !== i && a) { p.scrollLeft = a.scrollLeft; p.scrollTop = a.scrollTop; }
    requestAnimationFrame(() => (syncing = false));
  }
  // Stream E2: every picture here shows its effective edit (Shotseer's, else Lightroom's read back),
  // the camera's picture until the edited one has loaded.
  const ready = new SvelteSet<string>();
  const asked = new Set<string>();
  function pic(s: Shot, w: number): string {
    // Compare's pictures are the loupe's kind: its lane, never the grid's (a 1280 px picture would count as a tile).
    const st = stampOf(s);
    if (!st) return thumbUrl(s.view, w, "view");
    const url = thumbUrl(s.view, w, "view", 0, st);
    if (ready.has(url)) return url;
    if (!asked.has(url)) { asked.add(url); preload(url).then((ok) => { if (ok) ready.add(url); }); }
    return thumbUrl(s.view, w, "view");
  }
  const edited = (s: Shot, w: number) => { const st = stampOf(s); return !!st && ready.has(thumbUrl(s.view, w, "view", 0, st)); };

  /** E-A7: the Select and the Candidate show the same moment from two cameras: the Candidate's camera
   *  clock is lined up with the Select's (bursts and the day's order follow), one undo step. */
  async function sameMoment() {
    if (c.survey) return;
    const ref = sel, other = cand;
    try {
      const l = await commands.clocksMatch(ref.thumb, other.thumb);
      const day = app.view.kind === "library" && app.view.day ? app.view.day.path : null;
      const reload = () => { if (day) app.dayChanged = { path: day, n: (app.dayChanged?.n ?? 0) + 1 }; };
      reload();
      const put = (ms: number | null) => async () => { await commands.clocksRestore(ref.thumb, l.body, ms); reload(); };
      undo.push(`lined up ${l.body} with ${l.with}`, put(l.before_ms ?? null), put(l.offset_ms));
      say.done(`Lined up ${l.body} with ${l.with}: ${clockWords(l.offset_ms)}. ${other.name} and ${ref.name} are the same moment now.`,
        () => { undo.pop().catch(() => {}); });
    } catch (e) { say.fail("line up the camera clocks", e); }
  }
  /** An offset in words: "1 h 3 min 20.5 s later". */
  function clockWords(ms: number): string {
    const a = Math.abs(ms) / 1000, h = Math.floor(a / 3600), m = Math.floor((a % 3600) / 60), sec = +(a % 60).toFixed(1);
    const parts = [h && `${h} h`, m && `${m} min`, (sec || (!h && !m)) && `${sec} s`].filter(Boolean).join(" ");
    return `${parts} ${ms >= 0 ? "later" : "earlier"}`;
  }
  const lights = new Lights();
  onMount(() => bind({
    "compare-lights": () => { lights.cycle(); },
    ...markKeys(() => (app.compare ? [app.compare.list[app.compare.candidate]] : [])),
    "compare-prev": () => step(-1),
    "compare-next": () => step(1),
    "compare-swap": () => swap(),
    "compare-flip": () => toggleFlip(),
    "compare-keep": (e) => { if (!e.repeat) keepOnly(); },
    "compare-drop": () => drop(),
    compare: () => { if (c.survey) { c.survey = false; return; } return false; },
    survey: () => { c.survey = !c.survey; flip = null; },
    escape: () => { if (zoom) { zoom = false; return; } if (flip) { flip = null; return; } app.compare = null; },
    zoom: () => { zoom = !zoom; },
    grid: () => { app.compare = null; },
  }));
  // Survey fills the stage: the column count that gives every frame the most room (best fit), each frame
  // sized to its own shape inside its cell.
  let surveyW = $state(0), surveyH = $state(0);
  const GAP = 8;
  const fitGrid = $derived.by(() => {
    const n = shown.length, W = surveyW - 2 * GAP, H = surveyH - 2 * GAP;
    if (!n || W <= 0 || H <= 0) return null;
    const ar = shown.reduce((a, s) => a + (s.aspect || 1.5), 0) / n;
    let best = { cols: 1, rows: n, cw: 0, ch: 0, area: -1 };
    for (let cols = 1; cols <= n; cols++) {
      const rows = Math.ceil(n / cols);
      const cw = (W - GAP * (cols - 1)) / cols, ch = (H - GAP * (rows - 1)) / rows;
      if (cw <= 0 || ch <= 0) continue;
      const w = Math.min(cw, ch * ar), area = (w * w) / ar;
      if (area > best.area + 0.5) best = { cols, rows, cw, ch, area };
    }
    return best.area > 0 ? best : null;
  });
  /** A frame's box in its cell: as large as its shape allows. */
  function cellSize(s: Shot): { w: number; h: number } | null {
    const g = fitGrid;
    if (!g) return null;
    const a = s.aspect || 1.5, w = Math.min(g.cw, g.ch * a);
    return { w: Math.floor(w), h: Math.floor(w / a) };
  }
  const single = $derived(flip === "select" ? sel : flip === "candidate" ? cand : null);
  const panesShown = $derived<[string, Shot][]>(single ? [[flip === "select" ? "Select (before)" : "Candidate (after)", single]] : [["Select", sel], ["Candidate", cand]]);
</script>

<section id="compare" class="compare on-stage lights-{lights.name}" data-lights={lights.name} aria-label={c.survey ? "Survey" : "Compare"} tabindex="-1">
  <header class="bar">
    <button class="btn ghost" type="button" id="compare-close" onclick={() => (app.compare = null)}>Done <kbd>Esc</kbd></button>
    <span class="name">{c.survey ? "Survey" : "Compare"} · {title}</span>
    <span class="spacer"></span>
    <div class="seg" role="group" aria-label="Layout">
      <button type="button" id="compare-mode" aria-pressed={!c.survey} onclick={() => (c.survey = false)}>Compare <kbd>{kbd("compare")}</kbd></button>
      <button type="button" id="survey-mode" aria-pressed={c.survey} onclick={() => { c.survey = true; flip = null; }}>Survey <kbd>{kbd("survey")}</kbd></button>
    </div>
    {#if !c.survey}<button class="btn ghost" type="button" id="compare-flip" aria-pressed={flipped} onclick={toggleFlip}>Before/after <kbd>{kbd("compare-flip")}</kbd></button>{/if}
    {#if !c.survey}<button class="btn ghost" type="button" id="compare-same-moment" onclick={sameMoment} title="These two show the same moment from two cameras: line the Candidate's camera clock up with the Select's (one timeline, bursts across cameras)">Same moment</button>{/if}
    <button class="btn ghost" type="button" id="compare-keep" onclick={keepOnly} title="Pick the candidate and reject the rest (one undo step)">Keep only {cand.name} <kbd>{kbd("compare-keep")}</kbd></button>
  </header>
  {#if faces}
    <p class="faces" id="compare-faces">Best face:
      {#each faces.people as p (p.number)}
        <button type="button" class="face" data-shot={p.shot} onclick={() => { const i = idOf(p.shot); if (i >= 0 && i !== c.select) c.candidate = i; }}>{p.name ?? `Person ${p.number}`} → {c.list[idOf(p.shot)]?.name ?? p.shot}{p.open === false ? " (eyes closed everywhere)" : ""}</button>
      {/each}
      {#if faces.frames[0]}<span class="meta">· everyone sharp with eyes open: {faces.frames.filter((f) => f.good === f.of).map((f) => c.list[idOf(f.shot)]?.name).filter(Boolean).join(", ") || "no frame"}</span>{/if}
    </p>
  {/if}
  {#if c.survey}
    <div class="survey" id="survey" class:fitted={!!fitGrid} style:--n={shown.length} bind:clientWidth={surveyW} bind:clientHeight={surveyH}
      style:grid-template-columns={fitGrid ? `repeat(${fitGrid.cols}, minmax(0, 1fr))` : undefined} style:grid-template-rows={fitGrid ? `repeat(${fitGrid.rows}, ${Math.floor(fitGrid.ch)}px)` : undefined}>
      {#each shown as s (s.thumb)}
        {@const v = app.dayCull[s.id]}
        {@const m = marks.of(s)}
        {@const box = cellSize(s)}
        <button type="button" class="cell" class:cand={s.thumb === cand.thumb} class:rej={m.flag === "reject"} data-key={s.thumb} onclick={() => (c.candidate = c.list.indexOf(s))} style:--ar={(s.aspect || 1.5).toFixed(3)}
          style:width={box ? `${box.w}px` : undefined} style:height={box ? `${box.h}px` : undefined}>
          <img src={pic(s, 1280)} alt={s.name} draggable="false" />
          <span class="cap">{s.name}{#if m.flag === "pick"} · Pick{:else if m.flag === "reject"} · Rejected{/if}{#if m.rating} · {stars(m.rating)}{/if}
            {#if v?.suggested}<span class="dot" title="Suggested" aria-label="Suggested"></span>{/if}</span>
        </button>
      {/each}
    </div>
  {:else}
    <div class="panes" class:one={!!single}>
      {#each panesShown as [label, s], i (label)}
        {@const v = app.dayCull[s.id]}
        {@const m = marks.of(s)}
        <figure class="pane" data-role={label.startsWith("Select") ? "select" : "candidate"} data-key={s.thumb}>
          <figcaption><b>{label}</b> {s.name}
            {#if m.flag === "pick"}<span class="flag pick">Pick</span>{:else if m.flag === "reject"}<span class="flag rej">Rejected</span>{/if}
            {#if m.rating}<span class="stars">{stars(m.rating)}</span>{/if}
            {#if v?.suggested}<span class="dot" title="Suggested" aria-label="Suggested"></span>{/if}</figcaption>
          <div class="view" class:zoomed={zoom} bind:this={panes[i]} onscroll={() => scrolled(i)} use:pannable={() => zoom}>
            <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (click to zoom; Z zooms by keyboard) -->
            <div class="frame" style:--ar={(s.aspect || 1.5).toFixed(3)}>
              <img src={pic(s, 2560)} alt={s.name} draggable="false" onclick={toggleZoom} data-edited={edited(s, 2560) ? "" : undefined} />
              {#if faces && !zoom}{#each faces.people.filter((p) => p.shot === s.id) as p (p.number)}
                <span class="box" style:left={`${p.rect[0] * 100}%`} style:top={`${p.rect[1] * 100}%`} style:width={`${p.rect[2] * 100}%`} style:height={`${p.rect[3] * 100}%`} title={`${p.name ?? `Person ${p.number}`}: best face here`}></span>
              {/each}{/if}
            </div>
          </div>
          <ul class="why">{#each verdictChips(v) as ch (ch.text)}{@const d = leadless(ch)}<li class:bad={ch.bad} title={ch.why}><b>{ch.text}</b>{d ? ` · ${d}` : ""}</li>{/each}</ul>
        </figure>
      {/each}
    </div>
    <div class="strip" role="listbox" aria-label="Frames">
      {#each c.list as s, i (s.thumb)}
        {@const m = marks.of(s)}
        <button type="button" role="option" tabindex="-1" class="film" class:rej={m.flag === "reject"} aria-selected={i === c.candidate} data-select={i === c.select} onclick={() => { if (i !== c.select) c.candidate = i; }} style:--ar={(s.aspect || 1.5).toFixed(3)} title={s.name}>
          <img src={thumbUrl(s.thumb, 240, stampOf(s) ? "edit" : undefined, 0, stampOf(s))} alt="" draggable="false" />{#if app.dayCull[s.id]?.suggested}<span class="dot"></span>{/if}
        </button>
      {/each}
    </div>
  {/if}
  <footer class="info"><KeyHints class="hint" items={["compare-prev", "compare-next", "compare-swap", "compare-flip", "pick", "reject", "compare-keep", "survey", "compare-lights", "escape"]} /></footer>
</section>

<style>
  /* Safelight: Compare and Survey fill the stage: header, best faces, the frames taking the rest, then the
     filmstrip and hints pinned at the bottom. */
  .compare { position: absolute; inset: 0; z-index: 25; display: flex; flex-direction: column; background: var(--stage); color: var(--stage-fg); }
  /* Lights (L): the header, the frames' strip and the hints step back (dimmed: back under the pointer; off:
     gone), the frames stay; down over --t-dissolve, back over --t-quick. */
  .compare > :is(.bar, .info), .compare .strip { transition: opacity var(--t-quick) var(--ease-out); }
  .compare:is(.lights-dim, .lights-off) > :is(.bar, .info), .compare:is(.lights-dim, .lights-off) .strip { transition-duration: var(--t-dissolve); }
  .compare.lights-dim > :is(.bar, .info):not(:hover, :focus-within), .compare.lights-dim .strip:not(:hover, :focus-within) { opacity: 0.25; }
  .compare.lights-off > :is(.bar, .info):not(:focus-within), .compare.lights-off .strip:not(:focus-within) { opacity: 0; pointer-events: none; }
  .compare.lights-off { background: var(--stage-well); }
  .compare:focus { outline: none; /* focus moves into it */ }
  .bar { flex: none; display: flex; align-items: center; gap: 12px; padding: 8px 14px; border-bottom: 1px solid var(--stage-raised); min-width: 0; }
  .bar .name { font: 600 var(--step-1) var(--font-display); min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .spacer { flex: 1; }
  .bar :global(.btn.ghost) { color: var(--stage-muted); }
  .bar :global(.btn.ghost:hover) { background: var(--stage-raised); color: var(--stage-fg); }
  .bar kbd { color: var(--stage-muted); border-color: var(--stage-line); }
  .faces { flex: none; margin: 0; padding: 6px 14px; display: flex; flex-wrap: wrap; gap: 6px; align-items: center; font-size: var(--step--1); color: var(--stage-muted); }
  .face { font-size: var(--step--1); padding: 2px 8px; border-radius: 99px; border: 0; background: var(--stage-raised); color: var(--stage-fg); cursor: default; }
  .face:hover { background: var(--accent); color: var(--accent-ink); }
  .panes { flex: 1 1 0; display: grid; grid-template-columns: 1fr 1fr; gap: 8px; padding: 8px; min-height: 0; }
  .panes.one { grid-template-columns: 1fr; }
  .pane { margin: 0; display: grid; grid-template-rows: auto minmax(0, 1fr) auto; min-height: 0; min-width: 0; gap: 6px; }
  .pane[data-role="candidate"] figcaption b { color: var(--accent); }
  figcaption { display: flex; gap: 8px; align-items: center; font-size: var(--step--1); }
  /* The view is the frame's container: the frame is as large as its shape fits in it. */
  .view { min-height: 0; min-width: 0; overflow: hidden; display: grid; place-items: center; container-type: size; }
  .view.zoomed { overflow: auto; display: block; container-type: normal; }
  .frame { position: relative; aspect-ratio: var(--ar); width: min(100cqw, calc(var(--ar) * 100cqh)); }
  .view.zoomed .frame { width: auto; max-width: none; max-height: none; aspect-ratio: auto; }
  .frame img { width: 100%; height: 100%; object-fit: contain; display: block; cursor: zoom-in; }
  .view.zoomed img { width: auto; height: auto; cursor: zoom-out; }
  .view.zoomed:global(.panning) img { cursor: grabbing; }
  .box { position: absolute; border: 2px solid var(--accent); border-radius: var(--r1); pointer-events: none; }
  .why { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; font-size: var(--step--1); color: var(--stage-muted); }
  .why li { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .why b { color: var(--stage-fg); font-weight: 600; }
  .why li.bad b { color: var(--stage-warn); }
  .flag { font-weight: 600; padding: 1px 6px; border-radius: var(--r1); }
  .flag.pick { background: var(--accent); color: var(--accent-ink); }
  .flag.rej { background: var(--stage-danger); color: var(--accent-ink); }
  .stars { color: var(--accent); }
  .dot { display: inline-block; width: 10px; height: 10px; border-radius: 50%; border: 2px solid var(--accent); box-sizing: border-box; }
  .survey { flex: 1 1 0; display: grid; gap: 8px; padding: 8px; min-height: 0; overflow: auto; grid-template-columns: repeat(auto-fit, minmax(max(160px, calc(100% / var(--n) - 8px)), 1fr)); align-content: start; }
  /* Best fit (measured): no scrolling, the rows centred, each frame its own shape in its cell. */
  .survey.fitted { overflow: hidden; align-content: center; justify-items: center; align-items: center; }
  .cell { position: relative; padding: 0; border: 0; border-radius: var(--r1); overflow: hidden; background: var(--stage-well); outline: 2px solid transparent; outline-offset: 2px; cursor: default; aspect-ratio: var(--ar); max-width: 100%; transition: outline-color var(--t-quick) var(--ease-out); }
  .survey:not(.fitted) .cell { width: 100%; }
  .cell.cand { outline-color: var(--accent); }
  .cell:focus-visible { outline-color: var(--focus); }
  .cell.rej img { opacity: 0.4; filter: grayscale(0.7); }
  .cell img { width: 100%; height: 100%; object-fit: contain; display: block; }
  .cap { position: absolute; left: 6px; bottom: 6px; display: flex; gap: 6px; align-items: center; font-size: var(--step--1); background: var(--scrim); color: var(--scrim-fg); padding: 2px 6px; border-radius: var(--r1); }
  .strip { flex: none; display: flex; gap: 4px; height: 72px; padding: 6px 12px; overflow-x: auto; background: var(--stage-well); }
  .film { position: relative; flex: none; height: 60px; aspect-ratio: var(--ar); padding: 0; border: 0; border-radius: var(--r1); overflow: hidden; opacity: 0.65; outline: 2px solid transparent; outline-offset: 1px; cursor: default; background: none; }
  .film[aria-selected="true"] { opacity: 1; outline-color: var(--accent); }
  .film[data-select="true"] { opacity: 1; outline-color: var(--stage-fg); }
  .film.rej img { opacity: 0.4; filter: grayscale(0.7); }
  .film img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .film .dot { position: absolute; right: 3px; top: 3px; }
  .info { flex: none; padding: 6px 16px; border-top: 1px solid var(--stage-raised); }
  .info :global(.hint) { color: var(--stage-muted); flex-wrap: nowrap; overflow: hidden; white-space: nowrap; }
  .info :global(.hint kbd) { color: var(--stage-muted); border-color: var(--stage-line); }
</style>
