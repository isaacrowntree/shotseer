<script lang="ts">
  // Smart collections (saved queries over the library) and libraries that aren't plugged in,
  // browsed from their catalog (stream LIB). Opened from the Sidebar's Collections and offline
  // drives (stream G), or a saved search ("Save as smart collection…").
  import { onMount, untrack } from "svelte";
  import { app } from "../lib/state.svelte";
  import { say, problemText } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys, targetIn } from "../lib/marks.svelte"; // stream G (J4-08): marks shown and changed here too
  import { useSelection } from "../lib/selection.svelte";
  import { shotMenu } from "../lib/menu.svelte";
  import { offerRejects, rejectsAmong, trashRejects } from "../lib/rejects.svelte"; // rejects to the Trash from anywhere
  import { commands } from "../lib/bindings";
  import { thumbUrl } from "../lib/api";
  import { os, plural, LABEL_COLORS } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import type { Collection, CollectionQuery, LensUse, OfflineLibrary, OfflineShot, Shot } from "../lib/types";
  let { open: opening = null }: { open?: string | null } = $props();

  const EMPTY: CollectionQuery = { flags: [], min_stars: null, labels: [], from: null, to: null, months: [], cameras: [], lenses: [], focal: null, folder: null, keywords: [], words: null, text: null, people: [], sharp: false, list: null, near: null };
  const LABELS = Object.keys(LABEL_COLORS);

  let saved = $state<Collection[]>([]);
  let lenses = $state<LensUse[]>([]);
  let offline = $state<OfflineLibrary[]>([]);
  /** What's shown: a saved collection, the editor's unsaved query, or an offline day. */
  let selected = $state<{ kind: "collection"; c: Collection } | { kind: "new" } | { kind: "offline"; lib: OfflineLibrary; day: string } | null>(null);
  let name = $state("");
  let q = $state<CollectionQuery>({ ...EMPTY });
  let shots = $state<Shot[] | null>(null);
  let offShots = $state<OfflineShot[] | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);

  async function reload() {
    saved = await commands.collectionsList().catch(() => []);
    offline = await commands.offlineLibraries().catch(() => []);
    const dest = app.settings?.photos?.dest;
    if (dest) lenses = await commands.libraryLenses(dest).catch(() => []);
  }
  // Stream G: open what the sidebar or a saved search asked for.
  $effect(() => {
    const want = opening;
    reload().then(() => {
      if (!want) return;
      if (want.startsWith("offline:")) {
        const lib = offline.find((l) => `offline:${l.id}` === want);
        if (lib?.days[0]) openOffline(lib, lib.days[0].rel);
      } else {
        const c = saved.find((c) => c.id === want);
        if (c) open(c);
      }
    });
  });

  let last: CollectionQuery | null = null;
  async function run(query: CollectionQuery) {
    last = query;
    busy = true; error = null; shots = null; offShots = null;
    const stamp = marks.stamp();
    try {
      const found = (await commands.collectionShots(query)).map((f) => f.shot);
      marks.settle(found, stamp);
      shots = found;
    } catch (e) { error = problemText(e, "show this collection"); } finally { busy = false; }
  }
  const list = $derived(shots ?? []);
  const sel = useSelection(() => list);
  // Rejects to the Trash: the rejects in the collection shown; it runs again afterwards.
  const rejects = $derived(rejectsAmong(list));
  const scope = () => (rejects.length ? { shots: rejects, where: "in this collection" } : null);
  onMount(() => offerRejects(scope));
  let moved = untrack(() => app.rejectsMoved);
  $effect(() => { const m = app.rejectsMoved; if (m !== moved) { moved = m; if (last) untrack(() => run(last!)); } });
  onMount(() => bind(markKeys(targetIn(() => list))));

  function open(c: Collection) {
    selected = { kind: "collection", c };
    name = c.name;
    q = { ...EMPTY, ...c.query };
    run(c.query);
  }

  function startNew() {
    selected = { kind: "new" };
    name = "";
    q = { ...EMPTY };
    shots = null; offShots = null; error = null;
  }

  async function save() {
    if (!name.trim()) { error = "Give the collection a name"; return; }
    const id = selected?.kind === "collection" ? selected.c.id : "";
    try {
      const c = await commands.collectionSave({ id, name: name.trim(), query: q });
      await reload();
      open(c);
    } catch (e) { error = problemText(e, "save the collection"); }
  }

  // J4-17/J10-18: deleting says so and can be undone.
  async function remove(c: Collection) {
    try { await commands.collectionRemove(c.id); } catch (e) { error = problemText(e, "delete the collection"); return; }
    if (selected?.kind === "collection" && selected.c.id === c.id) selected = null;
    // Said (with its Undo) as soon as it's deleted, not after the rest of the view reloads.
    say.note(`Deleted “${c.name}”`, { label: "Undo", run: async () => {
      try { await commands.collectionSave(c); await reload(); } catch (e) { say.fail(`bring back “${c.name}”`, e); }
    } }); // not on the undo stack: no key
    await reload();
  }

  async function openOffline(lib: OfflineLibrary, day: string) {
    selected = { kind: "offline", lib, day };
    shots = null; error = null; offShots = null;
    offShots = await commands.offlineDay(lib.id, day).catch((e) => { error = problemText(e, "read that day"); return []; });
  }

  const toggle = (list: string[], v: string) => (list.includes(v) ? list.filter((x) => x !== v) : [...list, v]);
  const blank = (s: string) => (s.trim() ? s : null);
  /** The thumbnail cache key of a file that isn't reachable: its path as catalogued, with size and mtime. */
  const offlineThumb = (s: OfflineShot) => `${thumbUrl(s.thumb_path, 400)}&s=${s.thumb_size}&m=${s.thumb_mtime}`;
</script>

<div class="toolbar">
  <h1>Collections</h1>
  {#if shots}<span class="meta num" id="collection-count">{plural(shots.length, "photo")}</span>{/if}
  {#if offShots}<span class="meta num">{plural(offShots.length, "photo")} · offline</span>{/if}
  <span class="spacer"></span>
  {#if rejects.length}<button class="btn ghost" id="collection-trash-rejects" type="button" onclick={() => trashRejects(scope()!)}>Move {plural(rejects.length, "reject")} to {os.trash}…</button>{/if}
  <Zoom />
</div>

<div class="layout">
  <aside class="list" aria-label="Collections">
    <button type="button" class="new" onclick={startNew}>New collection…</button>
    <!-- stream G (G-X3) -->
    <button type="button" class="new" id="open-duplicates" onclick={() => app.navigate({ kind: "duplicates" })}>Duplicates…</button>
    {#each saved as c (c.id)}
      <div class="row" class:on={selected?.kind === "collection" && selected.c.id === c.id}>
        <button type="button" class="name" onclick={() => open(c)}>{c.name}</button>
        <button type="button" class="x" title="Delete collection" aria-label={`Delete ${c.name}`} data-delete={c.id} onclick={() => remove(c)}>×</button>
      </div>
    {:else}
      <p class="hint">Save a search (picks with 4 stars from the 85 mm, “sunset at the beach”…) to keep it here.</p>
    {/each}
    {#if offline.length}
      <h2>Offline</h2>
      {#each offline as lib (lib.id)}
        <p class="offline-lib" title={`Last seen ${lib.seen.replace("T", " ").slice(0, 16)}`}>{lib.root}<span class="badge">Not plugged in</span></p>
        {#each lib.days as d (d.rel)}
          <button type="button" class="day" class:on={selected?.kind === "offline" && selected.lib.id === lib.id && selected.day === d.rel} onclick={() => openOffline(lib, d.rel)}>
            {d.name} <span class="num">{d.shots}</span>
          </button>
        {/each}
      {/each}
    {/if}
  </aside>

  <section class="main">
    {#if selected && selected.kind !== "offline"}
      <form class="editor" onsubmit={(e) => { e.preventDefault(); run(q); }}>
        <label>Name <input bind:value={name} placeholder="Best of the Fiesta" /></label>
        <label>Words <input id="collection-words" value={q.words ?? ""} oninput={(e) => (q.words = blank(e.currentTarget.value))} placeholder="Day names, keywords, captions: baptism" title="Found in day and segment names, file names, keywords, captions, places and text in the photo" /></label>
        <label>Looks like (AI) <input value={q.text ?? ""} oninput={(e) => (q.text = blank(e.currentTarget.value))} placeholder="kids on the beach at sunset" disabled={!app.ai.available} title={app.ai.available ? "What the pictures look like (the local AI)" : "Needs the AI download"} /></label>
        <label>Keywords <input value={(q.keywords ?? []).join(", ")} oninput={(e) => (q.keywords = e.currentTarget.value.split(",").map((k) => k.trim()).filter(Boolean))} placeholder="Places > Sydney, Portfolio" /></label>
        <fieldset><legend>Flag</legend>
          {#each [["pick", "Picked"], ["reject", "Rejected"], ["none", "Unflagged"]] as [v, t]}
            <label class="chk"><input type="checkbox" checked={q.flags!.includes(v)} onchange={() => (q.flags = toggle(q.flags!, v))} />{t}</label>
          {/each}
        </fieldset>
        <label>At least <select value={q.min_stars ?? 0} onchange={(e) => (q.min_stars = +e.currentTarget.value || null)}>
          <option value={0}>any stars</option>{#each [1, 2, 3, 4, 5] as n}<option value={n}>{"★".repeat(n)}</option>{/each}
        </select></label>
        <fieldset><legend>Label</legend>
          {#each LABELS as l}
            <label class="chk"><input type="checkbox" checked={q.labels!.includes(l)} onchange={() => (q.labels = toggle(q.labels!, l))} /><span class="dot" style:background={LABEL_COLORS[l]}></span>{l}</label>
          {/each}
        </fieldset>
        <label>From <input type="date" value={q.from ?? ""} onchange={(e) => (q.from = blank(e.currentTarget.value))} /></label>
        <label>To <input type="date" value={q.to ?? ""} onchange={(e) => (q.to = blank(e.currentTarget.value))} /></label>
        <label>Lens <select value={q.lenses![0] ?? ""} onchange={(e) => (q.lenses = e.currentTarget.value ? [e.currentTarget.value] : [])}>
          <option value="">any lens</option>{#each lenses as l (l.lens)}<option value={l.lens}>{l.lens} ({l.photos})</option>{/each}
        </select></label>
        <label>Camera <select value={q.cameras![0] ?? ""} onchange={(e) => (q.cameras = e.currentTarget.value ? [e.currentTarget.value] : [])}>
          <option value="">any camera</option>{#each [...new Set(lenses.flatMap((l) => l.cameras))] as c}<option value={c}>{c}</option>{/each}
        </select></label>
        <label>Folder <input value={q.folder ?? ""} oninput={(e) => (q.folder = blank(e.currentTarget.value))} placeholder="Fiesta" /></label>
        <label class="chk"><input type="checkbox" checked={!!q.sharp} onchange={(e) => (q.sharp = e.currentTarget.checked)} />Sharp only</label>
        <div class="actions"><button type="submit">Show</button><button type="button" class="primary" onclick={save}>Save</button></div>
      </form>
    {/if}

    {#if error}<div class="empty"><h2>Couldn't show that</h2><p>{error}</p><button class="btn primary" type="button" onclick={() => reload()}>Try again</button></div>
    {:else if busy}<div class="loading"><div class="spinner"></div>Looking through your library…</div>
    {:else if offShots}
      <p class="offline-note">This library isn't plugged in: these are the thumbnails Shotseer kept. Plug the drive in to open or edit them.</p>
      <div class="days"><Grid>{#each offShots as s (s.id)}
        <figure class="off" title={`${s.files[0]} · ${s.taken.replace("T", " ")}`}><img src={offlineThumb(s)} alt="" loading="lazy" /><figcaption>Offline</figcaption></figure>
      {/each}</Grid></div>
    {:else if shots}
      {#if !shots.length}<div class="empty"><h2>No photos match</h2><p>Loosen a filter or try other words.</p><button class="btn primary" type="button" onclick={() => document.querySelector<HTMLInputElement>("#collection-words")?.focus()}>Change the words</button></div>
      {:else}<div class="days"><Grid select label="Photos in this collection">{#each list as s, i (s.id + i)}<Tile shot={s} {sel} marks={marks.of(s)} oncontextmenu={(e) => shotMenu(e, s, list)} />{/each}</Grid></div>{/if}
    {:else if !selected}<div class="empty"><h2>Smart collections</h2><p>Pick a collection, or make one from flags, stars, labels, dates, camera, lens and words.</p><button class="btn primary" type="button" onclick={startNew}>New collection…</button></div>
    {/if}
  </section>
</div>

<style>
  .layout { display: grid; grid-template-columns: minmax(180px, 240px) 1fr; min-height: 0; flex: 1; }
  .list { padding: 12px; border-right: 1px solid var(--line, #3333); overflow: auto; display: flex; flex-direction: column; gap: 4px; }
  .list h2 { font-size: var(--step--1); text-transform: uppercase; opacity: 0.7; margin: 16px 0 4px; }
  .row { display: flex; align-items: center; border-radius: var(--r2); }
  .row.on, .day.on { background: var(--sel, #ffffff14); }
  .name, .day { flex: 1; text-align: left; background: none; border: 0; padding: 6px 8px; color: inherit; cursor: pointer; border-radius: var(--r2); }
  .x { background: none; border: 0; color: inherit; opacity: 0.5; cursor: pointer; }
  .x:hover { opacity: 1; }
  .new { margin-bottom: 8px; }
  .hint { font-size: var(--step--1); opacity: 0.7; }
  .offline-lib { font-size: var(--step--1); margin: 6px 0 2px; word-break: break-all; }
  .badge { margin-left: 6px; font-size: var(--step--2); padding: 1px 6px; border-radius: var(--r2); background: #8884; }
  .day .num { opacity: 0.6; float: right; }
  .main { min-width: 0; overflow: auto; }
  .editor { display: flex; flex-wrap: wrap; gap: 10px 16px; padding: 12px 24px; align-items: end; border-bottom: 1px solid var(--line, #3333); }
  .editor label { display: flex; flex-direction: column; gap: 3px; font-size: var(--step--1); }
  .editor fieldset { border: 0; padding: 0; margin: 0; display: flex; gap: 8px; align-items: center; font-size: var(--step--1); }
  .editor legend { float: left; margin-right: 4px; opacity: 0.8; }
  .editor .chk { flex-direction: row; align-items: center; gap: 4px; }
  .dot { width: 9px; height: 9px; border-radius: 50%; display: inline-block; }
  .actions { display: flex; gap: 8px; }
  .days { padding: 14px 24px 24px; }
  .offline-note { margin: 12px 24px 0; font-size: var(--step-0); opacity: 0.8; }
  .off { margin: 0; position: relative; }
  .off img { width: 100%; display: block; filter: saturate(0.6); border-radius: var(--r1); }
  .off figcaption { position: absolute; left: 6px; top: 6px; font-size: var(--step--2); padding: 1px 6px; border-radius: var(--r2); background: #000a; color: #fff; }
  @media (max-width: 700px) { .layout { grid-template-columns: 1fr; } .list { border-right: 0; } }
</style>
