<script lang="ts">
  // Stream G (J10-15, G-X2): keywords for the selected photos. What they have (with counts), add by
  // typing (Lightroom's `Places > Sydney` works: it's `Places|Sydney`), remove, and a few suggestions
  // from the local AI mapped into the keyword hierarchy, added one by one or all at once. Written to
  // the photos' Lightroom sidecars like every mark.
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { problemText } from "../lib/messages.svelte";
  import type { KeywordSheet } from "../lib/types";
  const shots = $derived(app.keywordsFor ?? []);
  const paths = $derived(shots.map((s) => s.thumb));
  let dlg: HTMLDialogElement;
  let sheet = $state<KeywordSheet | null>(null);
  let typed = $state("");
  let error = $state<string | null>(null);
  $effect(() => { dlg.showModal(); });
  async function load() {
    try { sheet = await commands.keywordSheet(paths); } catch (e) { error = problemText(e, "read the keywords"); }
  }
  $effect(() => { void paths; load(); });
  async function edit(add: string[], remove: string[]) {
    try { await commands.editKeywords(paths, add, remove); await load(); } catch (e) { error = problemText(e, "change the keywords"); }
  }
  function addTyped() {
    const ks = typed.split(",").map((k) => k.trim()).filter(Boolean);
    if (!ks.length) return;
    typed = "";
    edit(ks, []);
  }
  async function toggleSuggest(on: boolean) {
    try { await commands.setKeywordSuggestions(on); await load(); } catch (e) { error = problemText(e, "change the suggestions"); }
  }
  const show = (k: string) => k.split("|").join(" › ");
  function close() { dlg.close(); app.keywordsFor = null; }
</script>

<!-- Esc closes even while the field's suggestion list has the key (WebKitGTK gives it to the list). -->
<dialog id="keywords" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); close(); }}
  onkeydown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } }}>
  <header><h1>Keywords</h1><p>{shots.length === 1 ? shots[0].name : `${shots.length} photos`} · written to Lightroom sidecars with your marks</p></header>
  <div class="body">
    <form onsubmit={(e) => { e.preventDefault(); addTyped(); }}>
      <!-- svelte-ignore a11y_autofocus (the sheet opens to type a keyword) -->
      <input id="keyword-input" list="keyword-list" bind:value={typed} placeholder="Add: Portfolio, Places > Sydney" aria-label="Add keywords" autofocus />
      <datalist id="keyword-list">{#each sheet?.library ?? [] as k (k.keyword)}<option value={k.keyword.replaceAll("|", " > ")}></option>{/each}</datalist>
      <button class="btn" type="submit">Add</button>
    </form>
    {#if error}<p class="err">{error}</p>{/if}
    <h2>On {shots.length === 1 ? "this photo" : "these photos"}</h2>
    <div class="chips" id="keywords-have">
      {#each sheet?.have ?? [] as k (k.keyword)}
        <span class="chip" title={k.keyword}>{show(k.keyword)}{#if shots.length > 1}<span class="n">{k.photos === shots.length ? "all" : k.photos}</span>{/if}
          <button type="button" aria-label={`Remove ${k.keyword}`} onclick={() => edit([], [k.keyword])}>×</button></span>
      {:else}<span class="none">None yet</span>{/each}
    </div>
    {#if sheet?.ai}
      <h2>Suggested <label class="switch"><input type="checkbox" checked={sheet.suggest_on} onchange={(e) => toggleSuggest(e.currentTarget.checked)} /> in this library</label></h2>
      {#if sheet.suggest_on}
        <div class="chips" id="keywords-suggested">
          {#each sheet.suggested as k (k.keyword)}
            <button type="button" class="chip add" title={`On ${k.photos} of ${shots.length}`} onclick={() => edit([k.keyword], [])}>+ {show(k.keyword)}</button>
          {:else}<span class="none">Nothing stands out{shots.length > 1 ? " across these photos" : ""}.</span>{/each}
          {#if sheet.suggested.length > 1}<button type="button" class="btn ghost" onclick={() => edit(sheet!.suggested.map((k) => k.keyword), [])}>Add all</button>{/if}
        </div>
      {/if}
    {/if}
  </div>
  <footer><button class="btn primary" type="button" onclick={close}>Done</button></footer>
</dialog>

<style>
  .sheet { width: min(520px, calc(100vw - 32px)); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); }
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  header p { margin: 0; color: var(--muted); }
  .body { padding: 10px 24px; display: grid; gap: 8px; }
  form { display: flex; gap: 8px; }
  form input { flex: 1; padding: 6px 9px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); }
  h2 { font: 600 var(--step--1) var(--font-display); color: var(--muted); margin: 8px 0 0; display: flex; gap: 10px; align-items: center; }
  .switch { font-weight: 400; display: inline-flex; gap: 4px; align-items: center; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; }
  .chip { display: inline-flex; align-items: center; gap: 4px; padding: 3px 4px 3px 10px; border-radius: 99px; background: var(--raised); border: 1px solid var(--line); font-size: var(--step--1); color: var(--fg); }
  .chip .n { color: var(--muted); }
  .chip button { border: 0; background: none; color: var(--muted); width: 22px; height: 22px; border-radius: 99px; }
  .chip.add { padding: 3px 10px; }
  .chip.add:hover { border-color: var(--accent-text); }
  .none { color: var(--faint); font-size: var(--step--1); }
  .err { color: var(--danger, oklch(0.65 0.2 25)); }
  footer { display: flex; justify-content: flex-end; padding: 12px 24px 18px; }
</style>
