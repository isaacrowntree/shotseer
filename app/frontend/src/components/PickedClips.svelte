<script lang="ts">
  // Picked clips for the editor (stream E2, J11-02): on a Videos day, the clips you picked go to a
  // folder your editor imports from (with their `.xmp` sidecars carrying the marks, and Sony's XML),
  // or are shown selected in Finder / Explorer to drag in. Timelines stay the editor's.
  import { commands } from "../lib/bindings";
  import { fmtBytes, plural, store } from "../lib/format";
  import { revealLabel } from "../lib/menu.svelte";
  import { say } from "../lib/messages.svelte";
  import type { Shot } from "../lib/types";

  let { picks }: { picks: Shot[] } = $props();
  let open = $state(false), busy = $state(false);
  let dest = $state<string>(store.get("clipsTo", ""));
  const files = $derived(picks.map((s) => s.view));
  async function choose() {
    const d = await commands.pickFolder("Copy the picked clips to", dest || null);
    if (d) dest = d;
  }
  async function copy() {
    if (!dest.trim() || busy) return;
    busy = true;
    try {
      const r = await commands.clipsCopy(files, dest.trim());
      store.set("clipsTo", dest.trim());
      const done = [r.copied ? `Copied ${plural(r.copied, "clip")} (${fmtBytes(r.bytes)})` : "", r.already ? `${plural(r.already, "clip")} already there` : ""].filter(Boolean).join("; ");
      if (r.errors.length) say.problem(`${done || "Nothing copied"}; ${r.errors.length} couldn't be: ${r.errors[0][0]}: ${r.errors[0][1]}`);
      else say.note(`${done}, with their sidecars, to ${dest.trim().split(/[\\/]/).pop()}.`, { label: "Show", run: () => { commands.openPath(dest.trim()).catch((e) => say.fail("open the folder", e)); } });
      if (!r.errors.length) open = false;
    } catch (e) { say.fail("copy the clips", e); } finally { busy = false; }
  }
  function reveal() { commands.clipsReveal(files).catch((e) => say.fail("show the clips", e)); }
</script>

<span class="clips">
  <button class="btn ghost" type="button" id="picked-clips-btn" aria-expanded={open} disabled={!picks.length} onclick={() => (open = !open)}
    title="Copy the picked clips to a folder for your editor, or show them selected">Picked clips{#if picks.length}{" "}<span class="num">{picks.length}</span>{/if}…</button>
  {#if open}
    <div class="pop" id="picked-clips" role="group" aria-label="Picked clips for your editor">
      <p class="meta">{plural(picks.length, "picked clip")}. Each goes with its <code>.xmp</code> sidecar (your stars and flags) for Resolve, Premiere or Final Cut.</p>
      <label for="picked-clips-dest">Copy to</label>
      <span class="row"><input id="picked-clips-dest" type="text" bind:value={dest} placeholder="A folder your editor imports from" spellcheck="false" />
        <button class="btn ghost" type="button" onclick={choose}>Choose…</button></span>
      <span class="row"><button class="btn primary" type="button" id="picked-clips-copy" disabled={!dest.trim() || busy} onclick={copy}>{busy ? "Copying…" : `Copy ${plural(picks.length, "clip")}`}</button>
        <button class="btn ghost" type="button" id="picked-clips-reveal" onclick={reveal}>{revealLabel}</button></span>
    </div>
  {/if}
</span>

<style>
  /* A row of its own at the end of the (wrapping, sticky) toolbar: never over the grid or the sidebar. */
  .clips { display: contents; }
  .pop { order: 99; flex-basis: 100%; display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 12px; border-radius: var(--r2); background: var(--raised); border: 1px solid var(--line); }
  .row { display: flex; gap: 8px; align-items: center; }
  .row:has(input) { flex: 1; }
  input { flex: 1; min-width: 24ch; padding: 4px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
  .meta { margin: 0; color: var(--muted); font-size: var(--step--1); }
</style>
