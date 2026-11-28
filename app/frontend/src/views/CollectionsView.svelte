<script lang="ts">
  // Smart collections (saved queries over the library) and libraries that aren't plugged in,
  // browsed from their catalog (stream LIB). Opened from the Sidebar (named hunk for stream G).
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { thumbUrl } from "../lib/api";
  import { plural, LABEL_COLORS } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import type { Collection, CollectionQuery, LensUse, OfflineLibrary, OfflineShot, Shot } from "../lib/types";

  const EMPTY: CollectionQuery = { flags: [], min_stars: null, labels: [], from: null, to: null, cameras: [], lenses: [], folder: null, text: null, people: [] };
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
  $effect(() => { reload(); });

  async function run(query: CollectionQuery) {
    busy = true; error = null; shots = null; offShots = null;
    try { shots = await commands.collectionShots(query); } catch (e) { error = String(e); } finally { busy = false; }
  }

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
    } catch (e) { error = String(e); }
  }

  async function remove(c: Collection) {
    await commands.collectionRemove(c.id).catch((e) => (error = String(e)));
    if (selected?.kind === "collection" && selected.c.id === c.id) selected = null;
    await reload();
  }

  async function openOffline(lib: OfflineLibrary, day: string) {
    selected = { kind: "offline", lib, day };
    shots = null; error = null; offShots = null;
    offShots = await commands.offlineDay(lib.id, day).catch((e) => { error = String(e); return []; });
  }

  const toggle = (list: string[], v: string) => (list.includes(v) ? list.filter((x) => x !== v) : [...list, v]);
  const blank = (s: string) => (s.trim() ? s : null);
  /** The thumbnail cache key of a file that isn't reachable: its path as catalogued, with size and mtime. */
  const offlineThumb = (s: OfflineShot) => `${thumbUrl(s.thumb_path, 480)}&s=${s.thumb_size}&m=${s.thumb_mtime}`;
</script>

<div class="toolbar">
  <h1>Collections</h1>
  {#if shots}<span class="meta num">{plural(shots.length, "shot")}</span>{/if}
  {#if offShots}<span class="meta num">{plural(offShots.length, "shot")} · offline</span>{/if}
  <span class="spacer"></span><Zoom />
</div>

<div class="layout">
  <aside class="list" aria-label="Collections">
    <button type="button" class="new" onclick={startNew}>New collection…</button>
    {#each saved as c (c.id)}
      <div class="row" class:on={selected?.kind === "collection" && selected.c.id === c.id}>
        <button type="button" class="name" onclick={() => open(c)}>{c.name}</button>
        <button type="button" class="x" title="Delete collection" aria-label={`Delete ${c.name}`} onclick={() => remove(c)}>×</button>
      </div>
    {:else}
      <p class="hint">Save a search (picks with 4 stars from the 85 mm, “sunset at the beach”…) to keep it here.</p>
    {/each}
    {#if offline.length}
      <h2>Offline</h2>
      {#each offline as lib (lib.id)}
        <p class="offline-lib" title={`Last seen ${lib.seen.replace("T", " ").slice(0, 16)}`}>{lib.root}<span class="badge">Not plugged in</span></p>
        {#each lib.days.slice(0, 60) as d (d.rel)}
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
        <label>Words <input value={q.text ?? ""} oninput={(e) => (q.text = blank(e.currentTarget.value))} placeholder="kids on the beach at sunset" /></label>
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
        <div class="actions"><button type="submit">Show</button><button type="button" class="primary" onclick={save}>Save</button></div>
      </form>
    {/if}

    {#if error}<div class="empty"><h2>Couldn't show that</h2><p>{error}</p></div>
    {:else if busy}<div class="loading"><div class="spinner"></div>Looking through your library…</div>
    {:else if offShots}
      <p class="offline-note">This library isn't plugged in: these are the thumbnails Siftshot kept. Plug the drive in to open or edit them.</p>
      <div class="days"><Grid>{#each offShots as s (s.id)}
        <figure class="off" title={`${s.files[0]} · ${s.taken.replace("T", " ")}`}><img src={offlineThumb(s)} alt="" loading="lazy" /><figcaption>Offline</figcaption></figure>
      {/each}</Grid></div>
    {:else if shots}
      {#if !shots.length}<div class="empty"><h2>No shots match</h2><p>Loosen a filter or try other words.</p></div>
      {:else}<div class="days"><Grid>{#each shots as s, i (s.id + i)}<Tile shot={s} onopen={() => (app.viewer = { list: shots!, index: i })} />{/each}</Grid></div>{/if}
    {:else if !selected}<div class="empty"><h2>Smart collections</h2><p>Pick a collection, or make one from flags, stars, labels, dates, camera, lens and words.</p></div>
    {/if}
  </section>
</div>

<style>
  .layout { display: grid; grid-template-columns: minmax(180px, 240px) 1fr; min-height: 0; flex: 1; }
  .list { padding: 12px; border-right: 1px solid var(--line, #3333); overflow: auto; display: flex; flex-direction: column; gap: 4px; }
  .list h2 { font-size: 12px; text-transform: uppercase; opacity: 0.7; margin: 16px 0 4px; }
  .row { display: flex; align-items: center; border-radius: 6px; }
  .row.on, .day.on { background: var(--sel, #ffffff14); }
  .name, .day { flex: 1; text-align: left; background: none; border: 0; padding: 6px 8px; color: inherit; cursor: pointer; border-radius: 6px; }
  .x { background: none; border: 0; color: inherit; opacity: 0.5; cursor: pointer; }
  .x:hover { opacity: 1; }
  .new { margin-bottom: 8px; }
  .hint { font-size: 12px; opacity: 0.7; }
  .offline-lib { font-size: 12px; margin: 6px 0 2px; word-break: break-all; }
  .badge { margin-left: 6px; font-size: 10px; padding: 1px 6px; border-radius: 8px; background: #8884; }
  .day .num { opacity: 0.6; float: right; }
  .main { min-width: 0; overflow: auto; }
  .editor { display: flex; flex-wrap: wrap; gap: 10px 16px; padding: 12px 24px; align-items: end; border-bottom: 1px solid var(--line, #3333); }
  .editor label { display: flex; flex-direction: column; gap: 3px; font-size: 12px; }
  .editor fieldset { border: 0; padding: 0; margin: 0; display: flex; gap: 8px; align-items: center; font-size: 12px; }
  .editor legend { float: left; margin-right: 4px; opacity: 0.8; }
  .editor .chk { flex-direction: row; align-items: center; gap: 4px; }
  .dot { width: 9px; height: 9px; border-radius: 50%; display: inline-block; }
  .actions { display: flex; gap: 8px; }
  .days { padding: 14px 24px 24px; }
  .offline-note { margin: 12px 24px 0; font-size: 13px; opacity: 0.8; }
  .off { margin: 0; position: relative; }
  .off img { width: 100%; display: block; filter: saturate(0.6); border-radius: 4px; }
  .off figcaption { position: absolute; left: 6px; top: 6px; font-size: 10px; padding: 1px 6px; border-radius: 8px; background: #000a; color: #fff; }
  @media (max-width: 700px) { .layout { grid-template-columns: 1fr; } .list { border-right: 0; } }
</style>
