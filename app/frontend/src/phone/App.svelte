<script lang="ts">
  // Siftshot's phone library (ADR 0024): days, collections and search from the computer's library,
  // a loupe, and the phone's share sheet. Read-only: marks are shown, never changed here.
  import * as api from "./api";
  import type { Day, Me, Shot } from "./api";
  import Grid from "./Grid.svelte";
  import Loupe from "./Loupe.svelte";
  import Pair from "./Pair.svelte";
  import { type ShareOptions, type Size, MAX_SHARE, codeFromHash, dayTitle } from "./logic";
  import { prepare, share } from "./share";
  import { announce } from "../lib/announce";

  type View = { kind: "days" } | { kind: "collections" } | { kind: "shots"; title: string; load: () => Promise<Shot[]> };

  const OPTS = "siftshot.share";
  function loadOptions(): ShareOptions {
    try {
      const o = JSON.parse(localStorage.getItem(OPTS) ?? "{}");
      return { size: o.size === "full" ? "full" : "2048", watermark: o.watermark === true };
    } catch {
      return { size: "2048", watermark: false };
    }
  }

  // A pairing code in the address (from the QR code) is read once, then taken out of it.
  const pairCode = codeFromHash(location.hash);
  if (pairCode || location.pathname !== "/") history.replaceState(null, "", "/");

  let paired = $state(!!api.token() && !pairCode);
  let unpairedNote = $state("");
  let me = $state<Me | null>(null);
  let view = $state<View>({ kind: "days" });
  let stack = $state<View[]>([]);
  let days = $state<Day[] | null>(null);
  let colls = $state<{ id: string; name: string }[] | null>(null);
  let shots = $state<Shot[] | null>(null);
  let error = $state("");
  let open = $state<number | null>(null);
  let options = $state<ShareOptions>(loadOptions());
  let showOptions = $state(false);
  let selecting = $state(false);
  let selected = $state(new Set<string>());
  let sharing = $state(false);
  let query = $state("");

  $effect(() => {
    try {
      localStorage.setItem(OPTS, JSON.stringify(options));
    } catch {
      /* remembered for this visit */
    }
  });

  function failed(e: unknown) {
    if (e instanceof api.Unpaired) {
      paired = false;
      unpairedNote = "This phone isn't paired any more (revoked on the computer). Pair it again.";
      return;
    }
    error = (e as Error).message;
    announce(error, true);
  }

  async function start() {
    error = "";
    try {
      me = await api.me();
      days = await api.days();
    } catch (e) {
      failed(e);
    }
  }
  $effect(() => {
    if (paired) void start();
  });

  function go(v: View) {
    stack = [...stack, view];
    view = v;
    history.pushState({ depth: stack.length }, "");
    load();
  }
  function back() {
    if (open !== null) {
      open = null;
      return;
    }
    const prev = stack.pop();
    if (prev) {
      stack = [...stack];
      view = prev;
      selecting = false;
      selected = new Set();
    }
  }
  // The phone's back gesture.
  addEventListener("popstate", back);

  async function load() {
    error = "";
    try {
      if (view.kind === "shots") {
        shots = null;
        shots = await view.load();
      } else if (view.kind === "collections" && !colls) colls = await api.collections();
    } catch (e) {
      failed(e);
    }
  }

  function openDay(d: Day) {
    go({ kind: "shots", title: dayTitle(d.name).title, load: async () => (await api.day(d.id)).shots });
  }
  function openCollection(c: { id: string; name: string }) {
    go({ kind: "shots", title: c.name, load: async () => (await api.collection(c.id)).shots });
  }
  function doSearch(e: Event) {
    e.preventDefault();
    const q = query.trim();
    if (q) go({ kind: "shots", title: `“${q}”`, load: async () => (await api.search(q)).shots });
  }

  function openShot(i: number) {
    open = i;
    history.pushState({ loupe: true }, "");
  }

  // Selected shots are fetched as soon as they're picked, so Share can go straight after the tap.
  $effect(() => {
    if (!shots) return;
    for (const s of shots) if (selected.has(s.id)) prepare(s, options).catch(() => {});
  });

  async function shareSelected() {
    if (!shots || sharing) return;
    sharing = true;
    try {
      const files = await Promise.all(shots.filter((s) => selected.has(s.id)).map((s) => prepare(s, { ...options })));
      const r = await share(files);
      if (r === "unsupported") error = "This browser can't share these files together. Share them one at a time.";
      else if (r === "again") announce("Ready: tap Share again.");
      else if (r === "shared") {
        selecting = false;
        selected = new Set();
      }
    } catch (e) {
      failed(e);
    } finally {
      sharing = false;
    }
  }

  function setSize(s: Size) {
    options = { ...options, size: s };
  }
</script>

<div id="sr-polite" class="sr-only" role="status" aria-live="polite" aria-atomic="true"></div>
<div id="sr-alert" class="sr-only" role="alert" aria-live="assertive" aria-atomic="true"></div>

{#if !paired}
  <Pair code={pairCode ?? ""} note={unpairedNote} onpaired={() => { paired = true; unpairedNote = ""; }} />
{:else}
  <div class="app">
    <header class="top">
      {#if stack.length}
        <button class="ghost" onclick={() => history.back()} aria-label="Back">‹</button>
      {/if}
      <h1>{view.kind === "shots" ? view.title : view.kind === "collections" ? "Collections" : (me?.server ?? "Siftshot")}</h1>
      {#if view.kind === "shots" && shots?.length}
        <button class="ghost" onclick={() => { selecting = !selecting; selected = new Set(); }} aria-pressed={selecting}>{selecting ? "Done" : "Select"}</button>
      {/if}
      <button class="ghost" onclick={() => (showOptions = !showOptions)} aria-expanded={showOptions} aria-label="Sharing options">⚙︎</button>
    </header>

    {#if showOptions}
      <section class="options" aria-label="Sharing options">
        <fieldset>
          <legend>Size</legend>
          <label><input type="radio" name="size" checked={options.size === "2048"} onchange={() => setSize("2048")} /> 2048 px (best for Instagram)</label>
          <label><input type="radio" name="size" checked={options.size === "full"} onchange={() => setSize("full")} /> Full size</label>
        </fieldset>
        <label class="wm">
          <input type="checkbox" checked={options.watermark} disabled={!me?.watermarks} onchange={(e) => (options = { ...options, watermark: (e.target as HTMLInputElement).checked })} />
          {me?.watermarks ? `Add my watermark${me.watermarks > 1 ? "s" : ""}` : "Watermark (none switched on in Siftshot › Settings › Watermarks)"}
        </label>
        <p class="small">Shared as a JPEG with your edit, without the place it was taken. Paired as {me?.device.name ?? "this phone"}.</p>
      </section>
    {/if}

    {#if error}<p class="error" role="alert">{error} <button onclick={() => (view.kind === "days" ? start() : load())}>Try again</button></p>{/if}

    {#if view.kind === "days"}
      <form class="search" role="search" onsubmit={doSearch}>
        <label class="sr-only" for="q">Search the library</label>
        <input id="q" type="search" bind:value={query} placeholder="Search: picks of Anna, sunset, 2025" enterkeyhint="search" />
      </form>
      <nav class="tabs" aria-label="Browse">
        <button aria-current="page">Days</button>
        <button onclick={() => go({ kind: "collections" })}>Collections</button>
      </nav>
      {#if !days}
        <p class="wait">Loading…</p>
      {:else if !days.length}
        <p class="wait">No days in the library yet.</p>
      {:else}
        <ul class="days">
          {#each days as d (d.id)}
            {@const t = dayTitle(d.name)}
            <li>
              <button class="day" onclick={() => openDay(d)}>
                {#if d.cover}<img src={d.cover} alt="" loading="lazy" />{:else}<span class="nocover"></span>{/if}
                <span class="words"><strong>{t.title}</strong><span>{t.date}{t.date ? " · " : ""}{d.shots} {d.videos ? "clips" : "shots"}</span></span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    {:else if view.kind === "collections"}
      {#if !colls}
        <p class="wait">Loading…</p>
      {:else if !colls.length}
        <p class="wait">No collections yet. Make them in Siftshot on the computer.</p>
      {:else}
        <ul class="list">
          {#each colls as c (c.id)}<li><button onclick={() => openCollection(c)}>{c.name}</button></li>{/each}
        </ul>
      {/if}
    {:else}
      {#if !shots}
        <p class="wait">Loading…</p>
      {:else if !shots.length}
        <p class="wait">Nothing here.</p>
      {:else}
        <Grid {shots} {selecting} bind:selected onopen={openShot} />
      {/if}
    {/if}

    {#if selecting}
      <footer class="bar">
        <span>{selected.size} of at most {MAX_SHARE}</span>
        <button class="primary" disabled={!selected.size || sharing} onclick={shareSelected}>{sharing ? "Preparing…" : `Share ${selected.size || ""}`}</button>
      </footer>
    {/if}
  </div>
  {#if open !== null && shots}
    <Loupe {shots} bind:index={open} {options} onclose={() => history.back()} />
  {/if}
{/if}

<style>
  .app { padding-bottom: calc(env(safe-area-inset-bottom) + 80px); }
  .top { position: sticky; top: 0; z-index: 5; display: flex; align-items: center; gap: 4px; padding: calc(env(safe-area-inset-top) + 4px) 8px 4px; background: var(--stage); border-bottom: 1px solid var(--stage-raised); }
  h1 { flex: 1; font-size: var(--step-2); margin: 0 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ghost { background: transparent; border-color: transparent; font-size: var(--step-2); }
  .search { padding: 8px 12px 0; }
  .search input { width: 100%; min-height: 44px; padding: 0 12px; background: var(--stage-well); border: 1px solid var(--stage-line); border-radius: var(--r2); }
  .tabs { display: flex; gap: 8px; padding: 8px 12px; }
  .tabs button[aria-current] { border-color: var(--accent); color: var(--accent-text); }
  .days { list-style: none; margin: 0; padding: 4px 12px; display: grid; gap: 10px; }
  .day { display: grid; grid-template-columns: 6rem 1fr; gap: 12px; align-items: center; width: 100%; padding: 0; text-align: left; background: var(--stage-raised); border: 0; border-radius: var(--r3); overflow: hidden; }
  .day img, .nocover { width: 6rem; height: 6rem; object-fit: cover; display: block; background: var(--stage-well); }
  .words { display: grid; gap: 2px; padding-right: 8px; }
  .words span { color: var(--stage-muted); font-size: var(--step-0); }
  .list { list-style: none; margin: 0; padding: 8px 12px; display: grid; gap: 8px; }
  .list button { width: 100%; text-align: left; }
  .wait { color: var(--stage-muted); text-align: center; padding: 32px 16px; }
  .error { color: var(--danger); padding: 8px 16px; }
  .options { padding: 8px 16px 12px; background: var(--stage-raised); display: grid; gap: 8px; }
  fieldset { border: 0; padding: 0; margin: 0; display: grid; gap: 4px; }
  legend { color: var(--stage-muted); font-size: var(--step-0); }
  label { display: flex; align-items: center; gap: 10px; min-height: 44px; }
  input[type="radio"], input[type="checkbox"] { width: 22px; height: 22px; accent-color: var(--accent); }
  .small { margin: 0; color: var(--stage-muted); font-size: var(--step--1); }
  .bar { position: fixed; left: 0; right: 0; bottom: 0; z-index: 6; display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 10px 16px calc(env(safe-area-inset-bottom) + 10px); background: var(--stage-raised); border-top: 1px solid var(--stage-line); }
  .bar .primary { min-width: 9rem; }
</style>
