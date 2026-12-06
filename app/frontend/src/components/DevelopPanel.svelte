<script lang="ts">
  // The Edit panel (stream D). Sliders come from Rust (`SLIDERS`, develop::SLIDERS: one table for
  // ranges, steps and labels); every slider is centred on zero, takes a typed value, Shift (fine) /
  // Alt or ⌥ (coarse) with the arrow keys, and double-click resets it. A drag is one change: the
  // panel reports live values while it moves (`commit` false) and the end of the gesture once
  // (`commit` true), which is what saving and undo listen to.
  import type { Snippet } from "svelte";
  import type { Edit } from "../lib/types";
  import type { EditOrigin } from "../lib/bindings";
  import { COPY_TOOLS, SLIDERS, type Step_Serialize as Step, type SuggestionView_Serialize as SuggestionView, type Tool } from "../lib/bindings";
  import { countSentence, kbd } from "../lib/format";
  import LooksPanel, { type LooksHooks } from "./LooksPanel.svelte"; // stream UICLUB
  type SliderDef = (typeof SLIDERS)[number];
  type Key = SliderDef["id"];
  let {
    edit, disabled = false, cropping, aspect, portrait, custom, ruler, onchange, oncrop, onaspect, onswap, onrotate, oncustom, onruler, onreset, onexport,
    onauto, autoBusy = false, lensNote = null, before, onbefore, history = [], onhistory, oncopy, onpaste, pasteCount = 0, canPaste = false, sizeNote = null,
    origin = null,
    spotTool = false, spotsShown = true, brush = 0.012, handCount = 0, spotSelected = false, onspottool, onspotsshown, ondeletespot,
    dustCount = 0, dustBusy = false, dustViz = false, canVisualize = true, ondust, ondustviz,
    suggestion = null, showSuggestion = false, onsuggestion, onapplysuggestion, ondismisssuggestion, subjectTool = false, subjectCount = 0, onsubjecttool,
    looks = null, top, merge = null,
  }: {
    /** A set the camera shot to be merged (`rawdev::merge`): its kind and how many frames; its sliders show. */
    merge?: { kind: "hdr" | "nr"; frames: number } | null;
    /** What sits first in the panel, above everything (the histogram, as Lightroom's). */
    top?: Snippet;
    edit: Edit; disabled?: boolean; cropping: boolean; aspect: string; portrait: boolean; custom: [number, number]; ruler: boolean;
    onchange: (e: Edit, commit: boolean) => void; oncrop: () => void; onaspect: (a: string) => void; onswap: () => void; onrotate: (dir: 1 | -1) => void;
    oncustom: (w: number, h: number) => void; onruler: () => void; onreset: () => void; onexport: () => void;
    onauto: () => void; autoBusy?: boolean; lensNote?: string | null; before: boolean; onbefore: () => void;
    history?: Step[]; onhistory: (s: Step) => void; oncopy: (tools: Tool[]) => void; onpaste: () => void;
    pasteCount?: number; canPaste?: boolean; sizeNote?: string | null;
    /** Stream D2: where these settings come from; Lightroom's read back gets a badge (ADR 0019). */
    origin?: EditOrigin | null;
    /** Stream DUST2 (J5-11): the Spot tool, its circles shown, the next spot's size, the hand spots. */
    spotTool?: boolean; spotsShown?: boolean; brush?: number; handCount?: number; spotSelected?: boolean;
    onspottool: () => void; onspotsshown: () => void; ondeletespot: () => void;
    /** Stream DUST (ADR 0007): sensor dust found and healed automatically ("Find dust spots" replaces only
     *  these spots), Visualize spots (the high-contrast view that shows dust; needs the GPU preview). */
    dustCount?: number; dustBusy?: boolean; dustViz?: boolean; canVisualize?: boolean; ondust: () => void; ondustviz: () => void;
    /** Stream AIEDIT: the photo's suggested edit (an agent's or `--auto`'s), shown with Y, applied with Shift+Y. */
    suggestion?: SuggestionView | null; showSuggestion?: boolean; onsuggestion: () => void; onapplysuggestion: () => void; ondismisssuggestion: () => void;
    /** Stream AIEDIT: subjects marked by hand (they win over detected faces for suggestions). */
    subjectTool?: boolean; subjectCount?: number; onsubjecttool: () => void;
    /** Stream UICLUB: the Looks panel (profiles, looks, Amount, yours). */
    looks?: LooksHooks | null;
  } = $props();
  const lightroom = $derived(origin?.source === "lightroom");
  const lrTitle = $derived(lightroom
    ? `Lightroom's basic tone, white balance and crop, read from its sidecar: close to Lightroom's look, not the same. Exports and thumbnails use it until you change something here.${origin?.not_carried.length ? ` Not carried: ${origin.not_carried.join("; ")}.` : ""}`
    : "");
  const MOD = navigator.userAgent.includes("Mac") ? "⌘" : "Ctrl";
  // Presence: Pop and Sheen (process 3), local contrast inside the subject mask; Mist (process 4), Halation (process 5).
  // Face retouch (process 6, ADR 0032): facial skin only, found per photo.
  const GROUPS = ["Light", "Presence", "Face retouch", "Colour", "Vignette"] as const;
  /** What a slider does, where its name doesn't say. */
  const TIPS: Partial<Record<Key, string>> = {
    pop: "Local contrast on the people (inside the subject mask), never on faces or skin",
    sheen: "Highlights on long hair, never on faces or skin",
    mist: "Black Pro-Mist: highlights bloom, fine texture softens, blacks stay deep",
    halation: "CineStill-style warm glow around the brightest lights",
    retouch: "Softens wrinkles on faces' skin (lines lifted, pores, eyes, lips and hair kept): found on each face in the photo",
    retouch_eyes: "Softens the lines under the eyes, on top of Wrinkles",
    vignette: "Darken (left) or lighten (right) the corners of the cropped photo, as Lightroom's Post-Crop Vignetting",
    vignette_mid: "Where the vignette starts: left reaches further into the photo, right keeps it to the corners",
    vignette_round: "The vignette's shape: 0 follows the photo's frame, right is a circle, left a rounded rectangle",
    vignette_feather: "How soft the vignette's edge is: left harder, right softer",
    vignette_highlights: "Let bright areas show through a darkening vignette (Lightroom's Highlights)",
    merge_highlights: "How much of the HDR set's range is brought into the picture: right brings bright areas (a window, a sky) further down with their detail, left less; far left is the normal exposure, clipped",
    merge_shadows: "How far large dark areas are lifted with the brighter frames' clean light: right more, left less; far left is the normal exposure",
    merge_smooth: "Left: the other frames count for less (far left, the first frame alone); right: smooths colour noise further",
    merge_ghost: "Where something moved between frames: right leaves it out more strictly (no double edges), left keeps more frames (less noise)",
  };
  const angle = SLIDERS.find((s) => s.id === "angle")!;
  const val = (k: Key) => (edit[k] as number) ?? 0;
  const clamp = (s: SliderDef, v: number) => Math.min(s.max, Math.max(s.min, v));
  const round = (s: SliderDef, v: number) => +v.toFixed(s.decimals + 1);
  const set = (s: SliderDef, v: number, commit: boolean) => onchange({ ...edit, [s.id]: round(s, clamp(s, v)) }, commit);
  const fmt = (s: SliderDef, v: number) => `${v > 0 && s.unit !== "°" ? "+" : ""}${v.toFixed(s.decimals)}`;
  /** Where zero and the value sit on the track (0…1), for the centre-out fill. */
  const pos = (s: SliderDef, v: number) => (v - s.min) / (s.max - s.min);
  function keys(s: SliderDef, e: KeyboardEvent) {
    const dir = e.key === "ArrowRight" || e.key === "ArrowUp" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowDown" ? -1 : 0;
    if (!dir) return;
    e.preventDefault();
    e.stopPropagation();
    const k = e.shiftKey ? 0.1 : e.altKey ? 10 : 1;
    set(s, val(s.id) + dir * s.step * k, true);
  }
  function typed(s: SliderDef, el: HTMLInputElement) {
    const v = parseFloat(el.value.replace("−", "-").replace(",", "."));
    if (Number.isFinite(v)) set(s, v, true);
    else el.value = fmt(s, val(s.id));
  }
  // Landscape ratios; portrait shows (and uses) them turned.
  const RATIOS: [string, number, number][] = [["1", 1, 1], ["1.25", 5, 4], ["1.4", 7, 5], ["1.5", 3, 2], ["1.7778", 16, 9]];
  let copyOpen = $state(false);
  let picked = $state<Record<string, boolean>>(Object.fromEntries(COPY_TOOLS.map((t) => [t.tool, t.on])));
  let histOpen = $state(false);
  const lensOff = $derived(edit.lens === "off");
</script>

{#snippet slider(s: SliderDef)}
  {@const v = val(s.id)}
  <div class="slider" class:zero={v === 0} data-slider={s.id}>
    <label for={`slider-${s.id}`} title={TIPS[s.id]}>{s.label}</label>
    <input class="value num" type="text" inputmode="decimal" aria-label={`${s.label} value`} value={fmt(s, v)}
      onchange={(e) => typed(s, e.currentTarget)} onkeydown={(e) => { if (e.key === "Enter") { e.preventDefault(); typed(s, e.currentTarget); e.currentTarget.blur(); } e.stopPropagation(); }} />
    <input id={`slider-${s.id}`} class="track" type="range" min={s.min} max={s.max} step={s.step / 10} value={v}
      style:--z={pos(s, 0)} style:--v={pos(s, v)} title={`Double-click: back to 0. Arrows: ±${s.step}${s.unit}, Shift: finer, ${MOD === "⌘" ? "⌥" : "Alt"}: coarser`}
      oninput={(e) => set(s, +e.currentTarget.value, false)} onchange={(e) => set(s, +e.currentTarget.value, true)}
      onkeydown={(e) => keys(s, e)} ondblclick={() => set(s, 0, true)} />
  </div>
{/snippet}

<aside class="develop" class:disabled aria-label="Develop" aria-busy={disabled} inert={disabled}>
  <!-- Lightroom: the histogram first, staying in view while the panel scrolls under it. -->
  {#if top}<div class="top">{@render top()}</div>{/if}
  <div class="tophead">
    <button class="btn small" type="button" id="develop-before" aria-pressed={before} onclick={onbefore} title="The photo before its edit (\)">Before <kbd>\</kbd></button>
    {#if lightroom}<span class="chip lr" id="develop-lightroom" title={lrTitle}>Lightroom edit (approximate)</span>{/if}
    {#if history.length}<button class="btn small" type="button" id="develop-history-toggle" aria-expanded={histOpen} onclick={() => (histOpen = !histOpen)}>History ({history.length})</button>{/if}
  </div>
  {#if histOpen && history.length}
    <section class="history" id="develop-history" aria-label="History">
      <ol>
        {#each [...history].reverse() as h, i (h.at + ":" + i)}
          <li><button type="button" class="link" aria-current={i === 0 ? "step" : undefined} onclick={() => onhistory(h)} title={new Date(h.at * 1000).toLocaleString()}>{h.what}</button></li>
        {/each}
      </ol>
      <p class="muted">Click a step to go back to it (Undo takes you forward again).</p>
    </section>
  {/if}
  {#if suggestion}
    {@const st = suggestion.status}
    <!-- Stream AIEDIT: a suggested edit waiting for the owner (ADR 0019 addendum). -->
    <section class="suggested" id="develop-suggestion" data-stale={st.stale ? "" : undefined} aria-label="Suggested edit">
      <div class="head"><h3><span class="sug-mark" aria-hidden="true">◆</span> Suggested edit</h3><span class="muted">{st.suggestion.by === "agent" ? "by an agent" : "automatic"}</span></div>
      <p class="note" id="develop-suggestion-reason">{st.suggestion.reason}</p>
      {#if st.stale}<p class="note warn" id="develop-suggestion-stale">Stale: the crop or straighten changed since it was made, so its vignette would be misplaced. Ask for a new one, or dismiss it.</p>{/if}
      <div class="croprow">
        <button class="btn small" type="button" id="develop-suggestion-show" aria-pressed={showSuggestion} onclick={onsuggestion}>{showSuggestion ? "Showing it" : "Show it"} <kbd>{kbd("suggestion-show")}</kbd></button>
        <button class="btn small apply" type="button" id="develop-suggestion-apply" disabled={st.stale} onclick={onapplysuggestion}>Apply <kbd>{kbd("suggestion-apply")}</kbd></button>
        <button class="btn small" type="button" id="develop-suggestion-dismiss" onclick={ondismisssuggestion}>Dismiss</button>
      </div>
    </section>
  {/if}
  {#if looks}<LooksPanel hooks={looks} />{/if}
  <section class="lens">
    <div class="head"><h3>Lens correction</h3>
      <div class="seg aspects" role="group" aria-label="Lens correction">
        {#each [["auto", "Auto"], ["off", "Off"]] as [v, t] (v)}<button type="button" aria-pressed={(edit.lens ?? "auto") === v} onclick={() => onchange({ ...edit, lens: v as "auto" | "off" }, true)}>{t}</button>{/each}
      </div>
    </div>
    {#if lensNote}<p class="note" id="develop-lens-note">{lensOff ? "Off: the photo as the camera made it." : lensNote}</p>{/if}
  </section>
  <section>
    <div class="head"><h3>Crop &amp; straighten</h3>
      <span class="rotate"><button class="btn ghost small" type="button" id="develop-rotate-left" {disabled} onclick={() => onrotate(-1)} title={`Rotate left 90° (${kbd("rotate-left")})`} aria-label="Rotate left 90°">⟲</button><button class="btn ghost small" type="button" id="develop-rotate-right" {disabled} onclick={() => onrotate(1)} title={`Rotate right 90° (${kbd("rotate-right")})`} aria-label="Rotate right 90°">⟳</button></span>
      <button class="btn ghost small" type="button" id="develop-crop" aria-pressed={cropping} onclick={oncrop}>{cropping ? "Done" : "Crop"} <kbd>{cropping ? "↵" : kbd("crop")}</kbd></button></div>
    <!-- A click on a ratio leaves the focus where it was, so Enter then finishes the crop (crop-done)
         instead of pressing the ratio again; from the keyboard (Tab) the buttons work as usual. -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (mousedown only keeps focus where it was; the buttons are the controls) -->
    <div class="seg aspects" role="group" aria-label="Aspect ratio" onmousedown={(e) => e.preventDefault()}>
      <button type="button" aria-pressed={aspect === "free"} onclick={() => onaspect("free")}>Free</button>
      <button type="button" aria-pressed={aspect === "original"} onclick={() => onaspect("original")}>Original</button>
      {#each RATIOS as [id, a, b] (id)}<button type="button" data-ratio={id} aria-pressed={aspect === id} onclick={() => onaspect(id)}>{portrait && a !== b ? `${b}:${a}` : `${a}:${b}`}</button>{/each}
      <button type="button" aria-pressed={aspect === "custom"} onclick={() => onaspect("custom")}>Custom</button>
    </div>
    <div class="croprow">
      {#if aspect === "custom"}
        <span class="custom"><input type="text" inputmode="decimal" aria-label="Custom ratio width" value={custom[0]} onchange={(e) => oncustom(+e.currentTarget.value, custom[1])} onkeydown={(e) => e.stopPropagation()} />:<input type="text" inputmode="decimal" aria-label="Custom ratio height" value={custom[1]} onchange={(e) => oncustom(custom[0], +e.currentTarget.value)} onkeydown={(e) => e.stopPropagation()} /></span>
      {/if}
      <button class="btn small" type="button" id="develop-swap" onmousedown={(e) => e.preventDefault()} disabled={aspect === "free" || aspect === "1"} onclick={onswap} title={`Turn the frame between landscape and portrait (${kbd("crop-swap")} while cropping)`}>{portrait ? "Portrait" : "Landscape"} ⇄</button>
    </div>
    {@render slider(angle)}
    <div class="croprow">
      <button class="btn small" type="button" id="develop-auto-straighten" disabled={autoBusy} onclick={onauto} title="Level the horizon or the verticals automatically">{autoBusy ? "Looking…" : "Auto straighten"}</button>
      <button class="btn small ruler" type="button" aria-pressed={ruler} onclick={onruler}
        title={`Draw along something that should be level or upright: a horizon, table edge or door frame. ${MOD}-drag does the same while cropping.`}>Straighten tool <kbd>{MOD}-drag</kbd></button>
    </div>
  </section>
  <!-- Stream DUST2 (J5-11): spots placed by hand. -->
  <section class="spots-panel" id="develop-spots">
    <div class="head"><h3>Spots &amp; dust</h3>
      <button class="btn small" type="button" id="develop-spot-tool" aria-pressed={spotTool} onclick={onspottool}
        title="Click a speck on the photo to take it out; drag a spot to move it, its dashed source to heal from elsewhere">Spot tool <kbd>{kbd("spot-tool")}</kbd></button>
    </div>
    <!-- Stream DUST (ADR 0007): the automatic half, beside the Spot tool where Lightroom keeps it (it used to
         sit in the header and was the first thing folded into More, so it couldn't be found). -->
    <div class="croprow">
      <button class="btn small" type="button" id="dust-remove" disabled={dustBusy} onclick={ondust}
        title="Find sensor dust on this photo (specks in the same place on your other photos from this camera and day) and heal it; one undo step">{dustBusy ? "Finding dust…" : "Find dust spots"} <kbd>{kbd("find-dust")}</kbd></button>
      {#if canVisualize}<button class="btn small" type="button" id="dust-visualize" aria-pressed={dustViz} onclick={ondustviz}
        title="A high-contrast view of the photo in which dust stands out, the specks found ringed">Visualize spots <kbd>{kbd("dust-visualize")}</kbd></button>{/if}
    </div>
    <p class="note" id="develop-dust-count">{countSentence(dustCount, "No dust removed.", "1 dust spot removed.", (n) => `${n} dust spots removed.`)}</p>
    <p class="note" id="develop-spot-count">{countSentence(handCount, "No spots placed by hand.", "1 spot placed by hand.", (n) => `${n} spots placed by hand.`)}
      {#if spotTool}Size {(brush * 100).toFixed(1)}% <kbd>{kbd("spot-smaller")}</kbd> <kbd>{kbd("spot-bigger")}</kbd>{/if}</p>
    {#if spotTool}
      <div class="croprow">
        <button class="btn small" type="button" id="develop-spots-shown" aria-pressed={!spotsShown} onclick={onspotsshown}>Hide circles <kbd>{kbd("spot-overlay")}</kbd></button>
        <button class="btn small" type="button" id="develop-spot-delete" disabled={!spotSelected} onclick={ondeletespot}>Remove spot <kbd>{kbd("spot-delete")}</kbd></button>
      </div>
      <p class="muted">Tab moves between spots; arrows move one, {MOD === "⌘" ? "⌥" : "Alt"} + arrows its source.</p>
    {/if}
  </section>
  <!-- Stream AIEDIT: subjects marked by hand. -->
  <section class="subjects-panel" id="develop-subjects">
    <div class="head"><h3>Subjects</h3>
      <button class="btn small" type="button" id="develop-subject-tool" aria-pressed={subjectTool} onclick={onsubjecttool}
        title="Mark who the photo is about: suggested edits light them and centre the vignette on them">Mark <kbd>{kbd("subject-tool")}</kbd></button>
    </div>
    <p class="note" id="develop-subject-count">{countSentence(subjectCount, "None marked: suggestions use the faces found.", "1 subject marked.", (n) => `${n} subjects marked.`)}</p>
    {#if subjectTool}<p class="muted">Click a subject to mark it, or drag to size the mark; drag a mark to move it. Tab moves between marks; arrows move one, <kbd>{kbd("spot-smaller")}</kbd> <kbd>{kbd("spot-bigger")}</kbd> size it, <kbd>{kbd("spot-delete")}</kbd> removes it.</p>{/if}
  </section>
  {#if merge}
    <!-- A merged set (HDR, NR): its frames merged on their sensor data before every other tool. -->
    <section id="develop-merge" data-merge={merge.kind}>
      <h3>{merge.kind === "hdr" ? "HDR merge" : "NR merge"}</h3>
      <p class="note">{merge.kind === "hdr" ? `One photo from the ${merge.frames} exposures the camera shot: highlights from the darker frames, shadows from the brighter.` : `One photo from the ${merge.frames} frames the camera shot: averaged for less noise, what moved taken from one frame.`}</p>
      {#each SLIDERS.filter((s) => (merge.kind === "hdr" ? ["merge_highlights", "merge_shadows", "merge_ghost"] : ["merge_smooth", "merge_ghost"]).includes(s.id)) as s (s.id)}{@render slider(s)}{/each}
    </section>
  {/if}
  {#each GROUPS as g (g)}
    <section>
      <h3>{g}</h3>
      {#each SLIDERS.filter((s) => s.group === g) as s (s.id)}{@render slider(s)}{/each}
    </section>
  {/each}
  <section class="copy">
    <div class="head"><h3>Copy to other photos</h3></div>
    <div class="croprow">
      <button class="btn small" type="button" id="develop-copy" aria-expanded={copyOpen} onclick={() => (copyOpen = !copyOpen)}>Copy settings… <kbd>{kbd("copy-settings")}</kbd></button>
      <button class="btn small" type="button" id="develop-paste" disabled={!canPaste} onclick={onpaste}>{pasteCount > 1 ? `Paste to ${pasteCount} selected` : "Paste"} <kbd>{kbd("paste-settings")}</kbd></button>
    </div>
    {#if copyOpen}
      <div class="copybox" id="develop-copy-box" role="group" aria-label="What to copy">
        {#each COPY_TOOLS as t (t.tool)}<label><input type="checkbox" data-tool={t.tool} bind:checked={picked[t.tool]} /> {t.label}</label>{/each}
        <button class="btn small primary" type="button" id="develop-copy-go" onclick={() => { oncopy(COPY_TOOLS.filter((t) => picked[t.tool]).map((t) => t.tool)); copyOpen = false; }}>Copy</button>
      </div>
    {/if}
  </section>
  <footer>
    {#if sizeNote}<p class="note size" id="develop-size">{sizeNote}</p>{/if}
    <div class="row">
      <button class="btn" type="button" id="develop-reset" onclick={onreset} title="Light, colour, crop and straighten back to none (dust spots and the lens choice stay)">Reset</button>
      <button class="btn primary" type="button" id="develop-export" onclick={onexport}>Export… <kbd>{kbd("export")}</kbd></button>
    </div>
  </footer>
</aside>

<style>
  .develop { width: 18.75rem; display: flex; flex-direction: column; background: oklch(0.2 0.002 260); border-left: 1px solid oklch(1 0 0 / 0.07); overflow: hidden auto; color: oklch(0.92 0 0); }
  .develop.disabled { opacity: 0.55; }
  .top { position: sticky; top: 0; z-index: 2; background: oklch(0.2 0.002 260); }
  section { display: grid; gap: 8px; padding: 12px 16px; border-bottom: 1px solid oklch(1 0 0 / 0.07); }
  .tophead { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 10px 16px 0; }
  /* Stream D2: the settings are Lightroom's, read back (ADR 0019). */
  .lr { font-size: var(--step--1); padding: 2px 8px; border-radius: var(--r2); background: oklch(0.34 0.07 250); color: oklch(0.97 0 0); cursor: help; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  h3 { margin: 0; font: 600 var(--step-0) var(--font-ui); letter-spacing: 0.02em; color: oklch(0.85 0 0); }
  /* Full width: label and typed value on one line, the track under them. */
  .slider { display: grid; grid-template-columns: 1fr 64px; grid-template-rows: auto auto; align-items: center; column-gap: 8px; font-size: var(--step--1); color: oklch(0.86 0 0); }
  .slider label { grid-column: 1; }
  .slider .value { grid-column: 2; width: 100%; box-sizing: border-box; text-align: right; font-variant-numeric: tabular-nums; padding: 1px 4px; border-radius: var(--r1); border: 1px solid transparent; background: transparent; color: oklch(0.96 0 0); font: inherit; }
  .slider .value:hover, .slider .value:focus { border-color: oklch(1 0 0 / 0.2); background: oklch(0 0 0 / 0.25); outline: none; }
  .slider.zero label, .slider.zero .value { color: oklch(0.62 0 0); }
  .track { grid-column: 1 / -1; width: 100%; margin: 4px 0 2px; height: 18px; background: transparent; appearance: none; -webkit-appearance: none; }
  /* Centre-zero: the fill runs from 0 to the value, whichever side. */
  .track::-webkit-slider-runnable-track { height: 4px; border-radius: var(--r1); background: linear-gradient(to right, oklch(1 0 0 / 0.14) 0 calc(min(var(--z), var(--v)) * 100%), color-mix(in oklch, var(--fg) 72%, transparent) calc(min(var(--z), var(--v)) * 100%) calc(max(var(--z), var(--v)) * 100%), oklch(1 0 0 / 0.14) calc(max(var(--z), var(--v)) * 100%) 100%); }
  .track::-moz-range-track { height: 4px; border-radius: var(--r1); background: linear-gradient(to right, oklch(1 0 0 / 0.14) 0 calc(min(var(--z), var(--v)) * 100%), color-mix(in oklch, var(--fg) 72%, transparent) calc(min(var(--z), var(--v)) * 100%) calc(max(var(--z), var(--v)) * 100%), oklch(1 0 0 / 0.14) calc(max(var(--z), var(--v)) * 100%) 100%); }
  .track::-webkit-slider-thumb { -webkit-appearance: none; width: 14px; height: 14px; margin-top: -5px; border-radius: 50%; background: oklch(0.95 0 0); border: 0; box-shadow: 0 0 0 1px oklch(0 0 0 / 0.4); }
  .track::-moz-range-thumb { width: 14px; height: 14px; border-radius: 50%; background: oklch(0.95 0 0); border: 0; }
  .slider.zero .track::-webkit-slider-thumb { background: oklch(0.7 0 0); }
  .track:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; border-radius: var(--r1); }
  .aspects { flex-wrap: wrap; background: oklch(1 0 0 / 0.05); }
  .aspects button { color: oklch(0.82 0 0); font-size: var(--step--1); padding: 3px 7px; }
  /* Chosen segments are neutral and raised (the violet is your pick, focus and the one primary action). */
  .aspects button[aria-pressed="true"] { background: var(--raised); color: var(--fg); border-color: var(--control-border); }
  .rotate { display: inline-flex; gap: 2px; margin-left: auto; margin-right: 6px; }
  .croprow { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .custom { display: inline-flex; gap: 4px; align-items: center; }
  .custom input { width: 42px; padding: 2px 4px; border-radius: var(--r1); border: 1px solid oklch(1 0 0 / 0.2); background: oklch(0 0 0 / 0.25); color: inherit; font: inherit; text-align: center; }
  .note { margin: 0; font-size: var(--step--1); color: oklch(0.75 0 0); }
  .note.warn { color: var(--warn); }
  /* A suggestion is the cool --suggest, never violet: tinted, with an edge, and its ◆ as on the tiles. */
  .suggested { background: color-mix(in oklch, var(--stage-suggest) 9%, transparent); box-shadow: inset 2px 0 0 var(--stage-suggest); }
  .sug-mark { color: var(--stage-suggest); font-size: var(--step--1); }
  .btn.small.apply { border-color: var(--stage-suggest); color: var(--fg); }
  .muted { margin: 0; font-size: var(--step--1); color: oklch(0.65 0 0); }
  .btn.small { padding: 4px 10px; font-size: var(--step--1); background: oklch(1 0 0 / 0.06); border-color: oklch(1 0 0 / 0.1); color: oklch(0.9 0 0); }
  .btn.small.primary { background: var(--accent); color: var(--accent-ink); }
  /* Pressed: neutral and lit, with a full-strength edge (never violet). */
  .btn.small[aria-pressed="true"] { background: oklch(1 0 0 / 0.16); border-color: var(--fg); color: var(--fg); }
  .btn.small.primary:disabled, .btn.small.apply:disabled { background: oklch(1 0 0 / 0.06); color: oklch(0.9 0 0); }
  .history ol { margin: 0; padding: 0 0 0 18px; display: grid; gap: 2px; max-height: 180px; overflow: auto; font-size: var(--step--1); }
  .history li::marker { color: oklch(0.55 0 0); }
  .link { border: 0; background: none; padding: 0; color: oklch(0.88 0 0); font: inherit; text-align: left; cursor: default; }
  .link:hover { color: var(--fg); text-decoration: underline; }
  .link[aria-current="step"] { font-weight: 600; color: oklch(0.97 0 0); }
  .copybox { display: grid; gap: 4px; padding: 8px 10px; border-radius: var(--r2); background: oklch(0 0 0 / 0.2); font-size: var(--step--1); }
  .copybox .btn { justify-self: end; }
  footer { margin-top: auto; display: grid; gap: 8px; padding: 12px 16px; }
  footer .row { display: flex; gap: 8px; justify-content: flex-end; }
  footer .btn:not(.primary) { background: oklch(1 0 0 / 0.06); border-color: oklch(1 0 0 / 0.1); color: oklch(0.9 0 0); }
</style>
