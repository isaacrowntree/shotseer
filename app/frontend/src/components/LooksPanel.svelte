<script lang="ts" module>
  import type { Edit } from "../lib/types";
  import type { Profile } from "../lib/bindings";
  /** What the Edit view gives the Looks panel (Loupe.svelte owns the edit, its saving and undo). */
  export type LooksHooks = {
    /** The photo (its view path). */
    path: string;
    edit: Edit;
    /** The look just applied here, for the Amount (null: none since the photo opened). */
    applied: { name: string; amount: number; why: string | null } | null;
    /** The look being made now (its id). */
    busy: string | null;
    /** Hovering or focusing a look: draw it (null: back to the edit). */
    preview: (e: Edit | null) => void;
    apply: (id: string, name: string) => void;
    amount: (pct: number, commit: boolean) => void;
    profile: (p: Profile) => void;
  };
</script>

<script lang="ts">
  // Stream UICLUB (ADR 0028): Edit's Looks. Profiles (the base rendering) as a strip, then the looks
  // as thumbnails of this photo: built-in (made per photo: who is lifted, faces kept out, checked)
  // and yours (an edit saved with the tools chosen). Hover or focus one to see it on the photo;
  // click to apply it (one undo step); the Amount eases it or pushes it (0–200%), live.
  // Recommended looks are left out: the culling profile learns which photos you keep, not how you
  // edit them, so it can't rank looks (ADR 0028).
  import { commands, COPY_TOOLS, type LookInfo, type LookPreview_Serialize as LookPreview, type SavedLook_Serialize as SavedLook, type Tool } from "../lib/bindings";
  import { undo } from "../lib/undo";
  import { announce } from "../lib/announce";
  import { say } from "../lib/messages.svelte";
  import { store } from "../lib/format";
  import { thumbUrl } from "../lib/api";

  let { hooks }: { hooks: LooksHooks } = $props();
  const PROFILES: [Profile, string, string][] = [
    ["matched", "Camera matched", "The raw developed from its sensor data, matched to the camera's colour and tone (the default)"],
    ["camera_jpeg", "Camera JPEG", "The camera's own picture: its JPEG twin, else the JPEG inside the RAW"],
  ];
  /** The tools a look of yours may carry (never crop, straighten or spots: they belong to one frame). */
  const LOOK_TOOLS: Tool[] = ["profile", "light", "colour", "lens", "vignette", "mask"];
  let list = $state<LookInfo[]>([]);
  let previews = $state<Record<string, LookPreview>>({});
  let open = $state(store.get("looksOpen", true));
  let saving = $state(false);
  let saveName = $state("");
  let saveTools = $state<Record<string, boolean>>({ profile: false, light: true, colour: true, lens: false, mask: false });
  let renaming = $state<string | null>(null);
  let renameTo = $state("");
  const built = $derived(list.filter((l) => l.group === "built_in"));
  const yours = $derived(list.filter((l) => l.group === "yours"));

  function loadList() { commands.looksList().then((l) => (list = l)).catch(() => {}); }
  loadList();
  // Each look's thumbnail on this photo (made once per photo and edit, cached by the app).
  let forPath = "";
  $effect(() => {
    // Again when the frame or the profile changes (a look sets the rest itself).
    const p = hooks.path, stamp = JSON.stringify([hooks.edit.crop, hooks.edit.angle, hooks.edit.quarter, hooks.edit.profile]);
    void stamp;
    if (!open) return;
    const t = setTimeout(() => {
      forPath = p;
      commands.lookPreviews(p).then((ps) => { if (forPath === p) previews = Object.fromEntries(ps.map((x) => [x.id, x])); }).catch(() => {});
    }, 600);
    return () => clearTimeout(t);
  });
  $effect(() => { void hooks.path; previews = {}; });
  function toggle() { open = !open; store.set("looksOpen", open); }
  const hover = (id: string) => { const p = previews[id]; if (p) hooks.preview(p.edit as Edit); };
  const leave = () => hooks.preview(null);

  async function save() {
    const tools = LOOK_TOOLS.filter((t) => saveTools[t]);
    if (!saveName.trim() || !tools.length) return;
    try {
      const l = await commands.looksSave(saveName.trim(), $state.snapshot(hooks.edit) as Edit, tools);
      saving = false; saveName = "";
      loadList();
      announce(`Look saved: ${l.name}`);
    } catch (e) { say.fail("save the look", e); }
  }
  async function favourite(l: LookInfo) {
    try { await commands.looksFavourite(l.name, !l.favourite); loadList(); } catch (e) { say.fail(l.favourite ? "remove the look from your favourites" : "add the look to your favourites", e); }
  }
  async function rename(l: LookInfo) {
    const to = renameTo.trim();
    renaming = null;
    if (!to || to === l.name) return;
    try { await commands.looksRename(l.name, to); loadList(); } catch (e) { say.fail("rename the look", e); }
  }
  async function remove(l: LookInfo) {
    try {
      const gone: SavedLook = await commands.looksDelete(l.name);
      loadList();
      undo.push(`Look deleted (${l.name})`, async () => { await commands.looksRestore(gone); loadList(); }, async () => { await commands.looksDelete(l.name); loadList(); });
      say.done(`Look "${l.name}" deleted`, () => { undo.pop(); });
    } catch (e) { say.fail("delete the look", e); }
  }
</script>

{#snippet look(l: LookInfo)}
  {@const p = previews[l.id]}
  <li class="look" data-look={l.id}>
    <button type="button" class="pick" aria-busy={hooks.busy === l.id} disabled={!!hooks.busy}
      title={`${l.about}${l.adaptive ? ". Made for this photo: who is lifted, faces kept out, then checked" : ""}`}
      onmouseenter={() => hover(l.id)} onmouseleave={leave} onfocus={() => hover(l.id)} onblur={leave}
      onclick={() => { leave(); hooks.apply(l.id, l.name); }}>
      <!-- Safelight: while the look is made, the photo itself, dimmed under a slow shimmer; the look fades in over it. -->
      <span class="thumb" class:ready={!!p?.thumb} aria-hidden="true">
        <img class="base" src={thumbUrl(hooks.path, 400)} alt="" draggable="false" />
        {#if p?.thumb}<img class="made" src={p.thumb} alt="" draggable="false" />{/if}
      </span>
      <span class="name">{hooks.busy === l.id ? "Making…" : l.name}{l.favourite ? " ★" : ""}</span>
    </button>
    {#if l.group === "yours"}
      {#if renaming === l.id}
        <!-- svelte-ignore a11y_autofocus (the field the Rename button just opened) -->
        <input class="rename" type="text" aria-label={`New name for ${l.name}`} bind:value={renameTo} autofocus
          onkeydown={(e) => { e.stopPropagation(); if (e.key === "Enter") rename(l); if (e.key === "Escape") renaming = null; }} onblur={() => rename(l)} />
      {:else}
        <span class="acts">
          <button type="button" class="mini" aria-pressed={l.favourite} title={l.favourite ? "No longer a favourite" : "Favourite: listed first"} aria-label={`Favourite ${l.name}`} onclick={() => favourite(l)}>★</button>
          <button type="button" class="mini" title="Rename" aria-label={`Rename ${l.name}`} onclick={() => { renaming = l.id; renameTo = l.name; }}>✎</button>
          <button type="button" class="mini" title="Delete (Undo brings it back)" aria-label={`Delete ${l.name}`} onclick={() => remove(l)}>✕</button>
        </span>
      {/if}
    {/if}
  </li>
{/snippet}

<section class="looks" id="develop-looks" aria-label="Looks">
  <div class="head"><h3>Looks</h3>
    <button class="btn ghost small" type="button" id="develop-looks-toggle" aria-expanded={open} onclick={toggle}>{open ? "Hide" : "Show"}</button></div>
  {#if open}
    <div class="seg profiles" role="group" aria-label="Profile">
      {#each PROFILES as [id, label, tip] (id)}
        <button type="button" data-profile={id} aria-pressed={(hooks.edit.profile ?? "matched") === id} title={tip} onclick={() => hooks.profile(id)}>{label}</button>
      {/each}
    </div>
    <h4>Built-in</h4>
    <ul class="grid">{#each built as l (l.id)}{@render look(l)}{/each}</ul>
    {#if yours.length}<h4>Yours</h4><ul class="grid">{#each yours as l (l.id)}{@render look(l)}{/each}</ul>{/if}
    {#if hooks.applied}
      <div class="amount" id="develop-look-amount">
        <label for="look-amount">{hooks.applied.name} · Amount</label>
        <output class="num" for="look-amount">{hooks.applied.amount}%</output>
        <input id="look-amount" type="range" min="0" max="200" step="1" value={hooks.applied.amount} style:--v={hooks.applied.amount / 200}
          oninput={(e) => hooks.amount(+e.currentTarget.value, false)} onchange={(e) => hooks.amount(+e.currentTarget.value, true)}
          ondblclick={() => hooks.amount(100, true)} title="0% is the photo before the look, 100% the look as made, 200% twice its change. Double-click: 100%" />
      </div>
      {#if hooks.applied.why}<p class="note warn" id="develop-look-check">Needs a look: {hooks.applied.why}</p>{/if}
    {/if}
    {#if saving}
      <div class="savebox" role="group" aria-label="Save as a look">
        <input type="text" aria-label="Look name" placeholder="Name" bind:value={saveName} onkeydown={(e) => { e.stopPropagation(); if (e.key === "Enter") save(); }} />
        {#each COPY_TOOLS.filter((t) => LOOK_TOOLS.includes(t.tool)) as t (t.tool)}
          <label><input type="checkbox" data-tool={t.tool} bind:checked={saveTools[t.tool]} /> {t.label}</label>
        {/each}
        <div class="row">
          <button class="btn small" type="button" onclick={() => (saving = false)}>Cancel</button>
          <button class="btn small primary" type="button" id="develop-look-save-go" disabled={!saveName.trim() || !LOOK_TOOLS.some((t) => saveTools[t])} onclick={save}>Save look</button>
        </div>
      </div>
    {:else}
      <button class="btn small" type="button" id="develop-look-save" onclick={() => (saving = true)} title="Keep this photo's edit as a look of yours (choose what it carries; never the crop or spots)">Save as a look…</button>
    {/if}
  {/if}
</section>

<style>
  section { display: grid; gap: 8px; padding: 12px 16px; border-bottom: 1px solid oklch(1 0 0 / 0.07); }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  h3 { margin: 0; font: 600 var(--step-0) var(--font-ui); letter-spacing: 0.02em; color: oklch(0.85 0 0); }
  h4 { margin: 2px 0 0; font: 600 var(--step--1) var(--font-ui); color: oklch(0.72 0 0); }
  .profiles { flex-wrap: wrap; background: oklch(1 0 0 / 0.05); }
  .profiles button { color: oklch(0.82 0 0); font-size: var(--step--1); padding: 3px 7px; }
  /* The chosen profile: neutral and raised, like every segment (amber is your pick, focus and the one primary action). */
  .profiles button[aria-pressed="true"] { background: var(--raised); color: var(--fg); border-color: var(--control-border); }
  .grid { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 6px; }
  .look { display: grid; gap: 2px; }
  .pick { display: grid; gap: 3px; padding: 3px; border: 1px solid oklch(1 0 0 / 0.1); border-radius: var(--r2); background: oklch(0 0 0 / 0.2); color: oklch(0.9 0 0); font: inherit; cursor: pointer; transition: border-color var(--t-quick) var(--ease-out); }
  .pick:hover { border-color: var(--control-border); }
  .pick:focus-visible { border-color: var(--control-border); outline: 2px solid var(--focus); outline-offset: 1px; }
  .thumb { position: relative; display: block; width: 100%; aspect-ratio: 3 / 2; border-radius: var(--r1); background: var(--well); overflow: hidden; }
  .thumb img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; display: block; }
  .thumb .base { opacity: 0.4; filter: saturate(0.6); transition: opacity var(--t-glide) var(--ease-out); }
  .thumb.ready .base { opacity: 1; }
  .thumb .made { animation: made-in var(--t-glide) var(--ease-out); }
  @keyframes made-in { from { opacity: 0; } }
  .thumb:not(.ready)::after { content: ""; position: absolute; inset: 0; background: linear-gradient(100deg, transparent 30%, oklch(1 0 0 / 0.14) 50%, transparent 70%); background-size: 250% 100%;
    animation: shimmer calc(var(--t-dissolve) * 2.5) linear infinite; /* motion: loader */ }
  @keyframes shimmer { from { background-position: 100% 0; } to { background-position: -150% 0; } }
  @media (prefers-reduced-motion: reduce) { .thumb::after { animation: none; } }
  .name { font-size: var(--step--1); text-align: center; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .acts { display: flex; justify-content: center; gap: 2px; }
  .mini { border: 0; background: none; color: oklch(0.7 0 0); font-size: var(--step--1); padding: 0 4px; cursor: pointer; border-radius: var(--r1); }
  .mini:hover, .mini[aria-pressed="true"] { color: var(--fg); }
  .mini:focus-visible { outline: 2px solid var(--focus); }
  .rename { width: 100%; box-sizing: border-box; padding: 2px 4px; border-radius: var(--r1); border: 1px solid oklch(1 0 0 / 0.2); background: oklch(0 0 0 / 0.25); color: inherit; font: inherit; font-size: var(--step--1); }
  .amount { display: grid; grid-template-columns: 1fr auto; align-items: center; gap: 2px 8px; font-size: var(--step--1); color: oklch(0.86 0 0); }
  .amount input { grid-column: 1 / -1; width: 100%; accent-color: var(--fg); }
  .amount input:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .num { font-variant-numeric: tabular-nums; }
  .note { margin: 0; font-size: var(--step--1); color: oklch(0.75 0 0); }
  .note.warn { color: var(--warn); }
  .savebox { display: grid; gap: 4px; padding: 8px 10px; border-radius: var(--r2); background: oklch(0 0 0 / 0.2); font-size: var(--step--1); }
  .savebox input[type="text"] { padding: 3px 6px; border-radius: var(--r1); border: 1px solid oklch(1 0 0 / 0.2); background: oklch(0 0 0 / 0.25); color: inherit; font: inherit; }
  .savebox .row { display: flex; gap: 6px; justify-content: flex-end; }
  .btn.small { padding: 4px 10px; font-size: var(--step--1); background: oklch(1 0 0 / 0.06); border-color: oklch(1 0 0 / 0.1); color: oklch(0.9 0 0); justify-self: start; }
  .btn.small.primary { background: var(--accent); color: var(--accent-ink); }
  .btn.small.primary:disabled { background: oklch(1 0 0 / 0.06); color: oklch(0.9 0 0); }
</style>
