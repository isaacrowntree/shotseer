<script lang="ts">
  // stream WATERMARK: Settings › Watermarks. Your watermarks, set once: each a picture (PNG, JPEG or SVG,
  // copied into Siftshot's data folder on Save, so the original can go) or a line of text, with its own
  // corner, size, opacity, shadow and on/off. Those that are on go on every export and publish (a logo
  // bottom left and an event's bottom right on the same photo). A live preview shows them together.
  import { commands } from "../lib/bindings";
  import type { SavedWatermark } from "../lib/types";
  import { CORNERS, markOf } from "../lib/watermarks";
  import { problemText } from "../lib/messages.svelte";

  let { list }: { list: SavedWatermark[] } = $props();

  const fresh = (m: Partial<SavedWatermark>): SavedWatermark => ({
    name: "", image: "", text: null, corner: "bottom_right", size: 0.15, opacity: 0.8, shadow: false, on: true, ...m,
  });
  const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;
  const stem = (p: string) => fileName(p).replace(/\.[^.]+$/, "");

  async function addPicture() {
    const f = await commands.pickImage();
    if (f) list.push(fresh({ image: f, name: stem(f) }));
  }
  function addText() {
    list.push(fresh({ text: "" }));
    queueMicrotask(() => document.querySelector<HTMLInputElement>(`#set-mark-${list.length - 1}-text`)?.focus());
  }
  async function choose(m: SavedWatermark) {
    const f = await commands.pickImage();
    if (f) { m.image = f; m.text = null; if (!m.name) m.name = stem(f); }
  }

  // The preview: every mark that's on, together, on a sample photo (a moment after the last change).
  let preview = $state<string | null>(null);
  let problem = $state<string | null>(null);
  $effect(() => {
    const on = list.filter((m) => m.on && (m.text !== null ? m.text.trim() : m.image)).map(markOf);
    const key = JSON.stringify(on);
    const t = setTimeout(() => {
      commands.watermarkPreview(JSON.parse(key), 640)
        .then((url) => { preview = url; problem = null; })
        .catch((e) => { problem = problemText(e, "show the watermark"); });
    }, 150);
    return () => clearTimeout(t);
  });
</script>

<div class="marks">
  {#if !list.length}<p class="hint">None yet. A picture you add is kept by Siftshot, so you can delete the file you chose.</p>{/if}
  {#each list as m, i (i)}
    <fieldset class="mark" id={`set-mark-${i}`}>
      <legend>{m.name || (m.text !== null ? "Text" : "Picture")}</legend>
      <div class="bar">
        <label class="check"><input type="checkbox" id={`set-mark-${i}-on`} bind:checked={m.on} />On: on every export and publish</label>
        <button class="btn ghost small" type="button" id={`set-mark-${i}-remove`} onclick={() => list.splice(i, 1)}>Remove</button>
      </div>
      <div class="grid2">
        <label for={`set-mark-${i}-name`}>Name</label>
        <input type="text" id={`set-mark-${i}-name`} bind:value={m.name} placeholder={m.text !== null ? "The text" : "The file's name"} />
        {#if m.text !== null}
          <label for={`set-mark-${i}-text`}>Text</label>
          <input type="text" id={`set-mark-${i}-text`} bind:value={m.text} placeholder="© Your name 2026" />
        {:else}
          <span>Picture</span>
          <span class="row"><span class="path" title={m.image}>{m.image ? fileName(m.image) : "None chosen"}</span><button class="btn small" type="button" id={`set-mark-${i}-choose`} onclick={() => choose(m)}>Choose…</button></span>
        {/if}
        <label for={`set-mark-${i}-corner`}>Where</label>
        <select id={`set-mark-${i}-corner`} bind:value={m.corner}>
          {#each CORNERS as [v, label] (v)}<option value={v}>{label}</option>{/each}
        </select>
        <label for={`set-mark-${i}-size`}>Size</label>
        <span class="row"><input id={`set-mark-${i}-size`} type="range" min="0.05" max="0.5" step="0.01" bind:value={m.size} /><span class="num">{Math.round(m.size * 100)}% of the width</span></span>
        <label for={`set-mark-${i}-opacity`}>Opacity</label>
        <span class="row"><input id={`set-mark-${i}-opacity`} type="range" min="0.1" max="1" step="0.05" bind:value={m.opacity} /><span class="num">{Math.round(m.opacity * 100)}%</span></span>
        <span></span>
        <label class="check"><input type="checkbox" id={`set-mark-${i}-shadow`} bind:checked={m.shadow} />Shadow, so it reads on light and dark parts</label>
      </div>
    </fieldset>
  {/each}
  <span class="row">
    <button class="btn" type="button" id="set-mark-add-picture" onclick={addPicture}>Add a picture…</button>
    <button class="btn" type="button" id="set-mark-add-text" onclick={addText}>Add text</button>
  </span>
  {#if list.some((m) => m.on)}
    {#if preview}<img class="preview" id="set-mark-preview" src={preview} alt="Preview: your watermarks that are on, over a sample of sky and ground" />{/if}
    {#if problem}<p class="hint" id="set-mark-problem">{problem}</p>{/if}
  {/if}
</div>

<style>
  .marks { display: grid; gap: 12px; }
  .marks > .hint { margin: 0; }
  .mark { border: 1px solid var(--line); border-radius: var(--r3); background: var(--raised); padding: 12px 16px 14px; margin: 0; display: grid; gap: 10px; min-width: 0; }
  legend { float: left; width: 100%; padding: 0; color: var(--fg); font: 600 var(--step-0) var(--font-display); }
  .bar { display: flex; justify-content: space-between; align-items: center; gap: 10px; flex-wrap: wrap; padding-bottom: 10px; border-bottom: 1px solid var(--line); }
  .grid2 { display: grid; grid-template-columns: max-content 1fr; gap: 8px 16px; align-items: center; }
  .grid2 > label:not(.check), .grid2 > span:first-child { color: var(--muted); font-size: var(--step--1); }
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  input[type="text"], select { min-height: var(--target); padding: 5px 8px; border-radius: var(--r2); border: 1px solid var(--control-border); background: var(--well); color: var(--fg); font: inherit; max-width: 100%; }
  .path { font-family: var(--font-mono); font-size: var(--step--1); overflow-wrap: anywhere; }
  .num { font-variant-numeric: tabular-nums; }
  .preview { width: 100%; border-radius: var(--r2); border: 1px solid var(--line); }
</style>
