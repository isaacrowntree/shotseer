<script lang="ts">
  // Shotseer's phone library (ADR 0025): the whole library as one timeline (Library), days,
  // collections and search, a loupe, and the phone's share sheet. Picks only by default (the
  // Picks / All switch, remembered per paired phone), filtered by the computer. Read-only: marks
  // are shown, never changed here.
  import { tick } from "svelte";
  import * as api from "./api";
  import type { Day, Me, Shot } from "./api";
  import Grid from "./Grid.svelte";
  import Loupe from "./Loupe.svelte";
  import Pair from "./Pair.svelte";
  import Timeline from "./Timeline.svelte";
  import Install from "./Install.svelte";
  import { type ShareOptions, type Size, EDGE, MAX_SHARE, codeFromHash, dayTitle, onResume, picksFrom, picksKey, swipeBack } from "./logic";
  import { pwa } from "./pwa.svelte";
  import { prepare, share } from "./share";
  import { announce } from "../lib/announce";

  type Tab = "library" | "days" | "collections" | "search";
  type Pushed = { key: string; title: string; load: (picks: boolean) => Promise<Shot[]> };

  const OPTS = "shotseer.share";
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
  let tab = $state<Tab>("library");
  let stack = $state<Pushed[]>([]);
  let days = $state<Day[] | null>(null);
  let colls = $state<{ id: string; name: string }[] | null>(null);
  let shots = $state<Shot[] | null>(null);
  let error = $state("");
  let open = $state<{ shots: Shot[]; index: number } | null>(null);
  let options = $state<ShareOptions>(loadOptions());
  let showOptions = $state(false);
  let selecting = $state(false);
  let selected = $state(new Map<string, Shot>());
  let sharing = $state(false);
  let query = $state("");
  let picks = $state(true);
  let epoch = $state(0);
  let topH = $state(0);
  let loadedAt = Date.now();
  let hiddenAt = 0;

  const top = $derived(stack.length ? stack[stack.length - 1] : null);
  /** Each tab's title; the library's is the computer's name. */
  const TAB_TITLES: Record<Tab, string | null> = { library: null, days: "Days", collections: "Collections", search: "Search" };
  const title = $derived(top ? top.title : (TAB_TITLES[tab] ?? me?.server ?? "Shotseer"));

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
      me = null;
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
      try {
        picks = picksFrom(localStorage.getItem(picksKey(me.device.id)));
      } catch {
        /* the default: picks only */
      }
    } catch (e) {
      failed(e);
    }
  }
  $effect(() => {
    if (paired) void start();
  });

  function setPicks(v: boolean) {
    if (v === picks) return;
    picks = v;
    try {
      if (me) localStorage.setItem(picksKey(me.device.id), v ? "picks" : "all");
    } catch {
      /* this visit only */
    }
    selected = new Map();
    days = null;
    announce(v ? "Showing picks only" : "Showing all photos");
  }

  // Each tab's list, loaded when first shown and again when the filter changes.
  $effect(() => {
    if (!paired || !me) return;
    const p = picks;
    if (tab === "days" && !days) api.days(p).then((d) => (days = d), failed);
    if (tab === "collections" && !colls) api.collections().then((c) => (colls = c), failed);
  });
  $effect(() => {
    const t = top;
    const p = picks;
    if (!t) return;
    shots = null;
    t.load(p).then((s) => {
      if (top === t) shots = s;
    }, failed);
  });

  // ---------- moving between views: history, scroll positions, swipe back ----------

  const scrolls = new Map<string, number>();
  const where = () => (top ? `${tab}/${top.key}` : tab);
  async function restore() {
    await tick();
    scrollTo({ top: scrolls.get(where()) ?? 0, behavior: "instant" });
  }

  function go(v: Pushed) {
    scrolls.set(where(), scrollY);
    stack = [...stack, v];
    selecting = false;
    selected = new Map();
    history.pushState({ depth: stack.length }, "");
    void restore();
  }
  function back() {
    if (open !== null) {
      open = null;
      return;
    }
    if (!stack.length) return;
    stack = stack.slice(0, -1);
    selecting = false;
    selected = new Map();
    void restore();
  }
  // The phone's back gesture and the Back button both come here through history.
  addEventListener("popstate", back);

  function switchTab(t: Tab) {
    if (t === tab && !stack.length) return scrollTo({ top: 0, behavior: "smooth" });
    scrolls.set(where(), scrollY);
    // Leaving a pushed view by its tab: drop the views (and their history entries).
    if (stack.length) history.go(-stack.length);
    stack = [];
    tab = t;
    selecting = false;
    selected = new Map();
    void restore();
  }

  function openDay(d: Day) {
    go({ key: `d:${d.id}`, title: dayTitle(d.name).title, load: async (p) => (await api.day(d.id, p)).shots });
  }
  function openCollection(c: { id: string; name: string }) {
    go({ key: `c:${c.id}`, title: c.name, load: async (p) => (await api.collection(c.id, p)).shots });
  }
  function doSearch(e: Event) {
    e.preventDefault();
    const q = query.trim();
    if (q) go({ key: `s:${q}`, title: `“${q}”`, load: async (p) => (await api.search(q, p)).shots });
  }

  function openShots(list: Shot[], i: number) {
    open = { shots: list, index: i };
    history.pushState({ loupe: true }, "");
  }

  /** Interactive swipe-back from the left edge (a Home Screen app has no browser back gesture). */
  function edgeBack(node: HTMLElement) {
    let g: { x0: number; y0: number; dx: number; lastX: number; lastT: number; v: number; locked: boolean | null } | null = null;
    const set = (x: number, transition: string) => {
      node.style.transition = transition;
      node.style.transform = x ? `translateX(${x}px)` : "";
    };
    const startT = (e: TouchEvent) => {
      g = null;
      const t = e.touches[0];
      if (!stack.length || open || e.touches.length > 1 || t.clientX > EDGE) return;
      g = { x0: t.clientX, y0: t.clientY, dx: 0, lastX: t.clientX, lastT: e.timeStamp, v: 0, locked: null };
    };
    const moveT = (e: TouchEvent) => {
      if (!g) return;
      const t = e.touches[0];
      const dx = t.clientX - g.x0;
      const dy = t.clientY - g.y0;
      if (g.locked === null && Math.abs(dx) + Math.abs(dy) > 8) {
        g.locked = Math.abs(dx) > Math.abs(dy);
        if (!g.locked) return void (g = null);
      }
      if (!g.locked) return;
      e.preventDefault();
      g.v = (t.clientX - g.lastX) / Math.max(1, e.timeStamp - g.lastT);
      g.lastX = t.clientX;
      g.lastT = e.timeStamp;
      g.dx = Math.max(0, dx);
      set(g.dx, "none");
    };
    const endT = () => {
      const s = g;
      g = null;
      if (!s?.locked) return;
      const w = node.offsetWidth || innerWidth;
      if (swipeBack(s.dx, s.v, w)) {
        set(w, "transform 200ms cubic-bezier(0.32, 0, 0.67, 0)");
        setTimeout(() => {
          set(0, "none");
          history.back();
        }, 190);
      } else set(0, "transform 300ms cubic-bezier(0.2, 0.9, 0.3, 1)");
    };
    const cancelT = () => {
      if (g?.locked) set(0, "transform 300ms ease-out");
      g = null;
    };
    node.addEventListener("touchstart", startT, { passive: true });
    node.addEventListener("touchmove", moveT, { passive: false });
    node.addEventListener("touchend", endT);
    node.addEventListener("touchcancel", cancelT);
    return {
      destroy() {
        node.removeEventListener("touchstart", startT);
        node.removeEventListener("touchmove", moveT);
        node.removeEventListener("touchend", endT);
        node.removeEventListener("touchcancel", cancelT);
      },
    };
  }

  // ---------- coming back: a frozen Home Screen app is thawed, not reopened ----------

  function reloadAll() {
    loadedAt = Date.now();
    days = null;
    colls = null;
    epoch++; // the timeline lays out and fetches again: fresh signed addresses
    if (top) {
      const t = top;
      t.load(picks).then((s) => (top === t ? (shots = s) : null), failed);
    }
  }
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") return void (hiddenAt = Date.now());
    if (!paired || !hiddenAt) return;
    const what = onResume(Date.now() - hiddenAt, Date.now() - loadedAt);
    // A revoke on the computer shows now, not at the next tap.
    if (what !== "nothing") api.me().then((m) => (me = m), failed);
    if (what === "reload") reloadAll();
  });
  addEventListener("online", () => {
    if (paired && error) {
      error = "";
      reloadAll();
    }
  });

  // ---------- sharing ----------

  // Selected shots are fetched as soon as they're picked, so Share can go straight after the tap
  // (iOS allows the share sheet only straight after one).
  $effect(() => {
    for (const s of selected.values()) prepare(s, options).catch(() => {});
  });

  async function shareSelected() {
    if (sharing || !selected.size) return;
    sharing = true;
    try {
      const files = await Promise.all([...selected.values()].map((s) => prepare(s, { ...options })));
      const r = await share(files);
      if (r === "unsupported") error = "This browser can't share these files together. Share them one at a time.";
      else if (r === "again") announce("Ready: tap Share again.");
      else if (r === "shared") {
        selecting = false;
        selected = new Map();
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
  function retry() {
    error = "";
    if (!me) void start();
    reloadAll();
  }
</script>

<div id="sr-polite" class="sr-only" role="status" aria-live="polite" aria-atomic="true"></div>
<div id="sr-alert" class="sr-only" role="alert" aria-live="assertive" aria-atomic="true"></div>

{#if !paired}
  <Pair code={pairCode ?? ""} note={unpairedNote} onpaired={() => { paired = true; unpairedNote = ""; epoch++; }} />
{:else}
  <div class="app" use:edgeBack style:--top-h={`${topH}px`}>
    <header class="top" bind:clientHeight={topH}>
      <div class="bar">
        {#if stack.length}
          <button class="ghost" onclick={() => history.back()} aria-label="Back">‹</button>
        {/if}
        <h1>{title}</h1>
        {#if (top && shots?.length) || (!top && tab === "library")}
          <button class="ghost text" onclick={() => { selecting = !selecting; selected = new Map(); }} aria-pressed={selecting}>{selecting ? "Done" : "Select"}</button>
        {/if}
        <button class="ghost" onclick={() => (showOptions = !showOptions)} aria-expanded={showOptions} aria-label="Sharing options">⚙︎</button>
      </div>
      {#if tab !== "collections" || top}
        <div class="filter" role="group" aria-label="Show">
          <button aria-pressed={picks} onclick={() => setPicks(true)}>Picks</button>
          <button aria-pressed={!picks} onclick={() => setPicks(false)}>All</button>
        </div>
      {/if}
      {#if !pwa.online}
        <p class="banner" role="status">This phone is offline. Pictures seen lately still show; the rest comes back with the connection.</p>
      {/if}
      {#if pwa.updated}
        <p class="banner">Shotseer on this phone was updated. <button onclick={() => location.reload()}>Reload</button></p>
      {/if}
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
          {me?.watermarks ? `Add my watermark${me.watermarks > 1 ? "s" : ""}` : "Watermark (none switched on in Shotseer › Settings › Watermarks)"}
        </label>
        <p class="small">Shared as a JPEG with your edit, without the place it was taken. Paired as {me?.device.name ?? "this phone"}.</p>
      </section>
    {/if}

    {#if error}<p class="error" role="alert">{error} <button onclick={retry}>Try again</button></p>{/if}

    {#if me}
      <!-- The timeline stays mounted under the other views, so coming back keeps its place and its pictures. -->
      <div hidden={tab !== "library" || !!top}>
        {#if tab === "library" && !top}<Install />{/if}
        {#key epoch}
          <Timeline
            {picks}
            active={tab === "library" && !top && open === null}
            selecting={selecting && tab === "library" && !top}
            bind:selected
            onopen={openShots}
            onerror={failed}
            onall={() => setPicks(false)}
          />
        {/key}
      </div>
    {:else if !error}
      <p class="wait">Loading…</p>
    {/if}

    {#if top}
      {#if !shots}
        <p class="wait">Loading…</p>
      {:else if !shots.length}
        <p class="wait">{picks ? "No picks here. Show All to see every photo." : "Nothing here."}</p>
      {:else}
        <Grid {shots} {selecting} bind:selected onopen={(i) => shots && openShots(shots, i)} />
      {/if}
    {:else if tab === "days"}
      {#if !days}
        <p class="wait">Loading…</p>
      {:else if !days.length}
        <p class="wait">{picks ? "No days with picks yet." : "No days in the library yet."}</p>
      {:else}
        <ul class="days">
          {#each days as d (d.id)}
            {@const t = dayTitle(d.name)}
            <li>
              <button class="day" onclick={() => openDay(d)}>
                {#if d.cover}<img src={d.cover} alt="" loading="lazy" />{:else}<span class="nocover"></span>{/if}
                <span class="words"><strong>{t.title}</strong><span>{t.date}{t.date ? " · " : ""}{d.shots} {picks ? (d.shots === 1 ? "pick" : "picks") : d.videos ? "clips" : "shots"}</span></span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    {:else if tab === "collections"}
      {#if !colls}
        <p class="wait">Loading…</p>
      {:else if !colls.length}
        <p class="wait">No collections yet. Make them in Shotseer on the computer.</p>
      {:else}
        <ul class="list">
          {#each colls as c (c.id)}<li><button onclick={() => openCollection(c)}>{c.name}</button></li>{/each}
        </ul>
      {/if}
    {:else if tab === "search"}
      <form class="search" role="search" onsubmit={doSearch}>
        <label class="sr-only" for="q">Search the library</label>
        <input id="q" type="search" bind:value={query} placeholder="Search: picks of Anna, sunset, 2025" enterkeyhint="search" />
      </form>
    {/if}

    {#if selecting}
      <footer class="dock">
        <span>{selected.size} of at most {MAX_SHARE}</span>
        <button class="primary" disabled={!selected.size || sharing} onclick={shareSelected}>{sharing ? "Preparing…" : `Share ${selected.size || ""}`}</button>
      </footer>
    {:else}
      <nav class="dock tabs" aria-label="Browse">
        {#each [["library", "Library"], ["days", "Days"], ["collections", "Collections"], ["search", "Search"]] as [t, name] (t)}
          <button aria-current={tab === t ? "page" : undefined} onclick={() => switchTab(t as Tab)}>{name}</button>
        {/each}
      </nav>
    {/if}
  </div>
  {#if open !== null}
    <Loupe shots={open.shots} bind:index={open.index} {options} onclose={() => history.back()} />
  {/if}
{/if}

<style>
  .app { padding-bottom: calc(env(safe-area-inset-bottom) + 80px); min-height: 100dvh; background: var(--stage); }
  .top { position: sticky; top: 0; z-index: 5; padding: env(safe-area-inset-top) env(safe-area-inset-right) 0 env(safe-area-inset-left); background: var(--stage); border-bottom: 1px solid var(--stage-raised); }
  .bar { display: flex; align-items: center; gap: 4px; padding: 4px 8px; }
  h1 { flex: 1; font-size: var(--step-2); margin: 0 8px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ghost { background: transparent; border-color: transparent; font-size: var(--step-2); }
  .ghost.text { font-size: var(--step-1); }
  .filter { display: grid; grid-template-columns: 1fr 1fr; margin: 0 12px 8px; border: 1px solid var(--stage-line); border-radius: var(--r2); overflow: hidden; }
  .filter button { min-height: 36px; border: 0; border-radius: 0; background: transparent; }
  .filter button[aria-pressed="true"] { background: var(--accent); color: var(--accent-ink); font-weight: 600; }
  .banner { margin: 0; padding: 6px 12px; font-size: var(--step-0); background: var(--stage-raised); color: var(--stage-fg); display: flex; gap: 8px; align-items: center; justify-content: space-between; }
  .search { padding: 12px; }
  .search input { width: 100%; min-height: 44px; padding: 0 12px; background: var(--stage-well); border: 1px solid var(--stage-line); border-radius: var(--r2); }
  .days { list-style: none; margin: 0; padding: 8px calc(env(safe-area-inset-right) + 12px) 8px calc(env(safe-area-inset-left) + 12px); display: grid; gap: 10px; }
  .day { display: grid; grid-template-columns: 6rem 1fr; gap: 12px; align-items: center; width: 100%; padding: 0; text-align: left; background: var(--stage-raised); border: 0; border-radius: var(--r3); overflow: hidden; }
  .day img, .nocover { width: 6rem; height: 6rem; object-fit: cover; display: block; background: var(--stage-well); }
  .words { display: grid; gap: 2px; padding-right: 8px; }
  .words span { color: var(--stage-muted); font-size: var(--step-0); }
  .list { list-style: none; margin: 0; padding: 8px calc(env(safe-area-inset-right) + 12px) 8px calc(env(safe-area-inset-left) + 12px); display: grid; gap: 8px; }
  .list button { width: 100%; text-align: left; }
  .wait { color: var(--stage-muted); text-align: center; padding: 32px 16px; }
  .error { color: var(--danger); padding: 8px 16px; }
  .options { padding: 8px 16px 12px; background: var(--stage-raised); display: grid; gap: 8px; }
  fieldset { border: 0; padding: 0; margin: 0; display: grid; gap: 4px; }
  legend { color: var(--stage-muted); font-size: var(--step-0); }
  label { display: flex; align-items: center; gap: 10px; min-height: 44px; }
  input[type="radio"], input[type="checkbox"] { width: 22px; height: 22px; accent-color: var(--accent); }
  .small { margin: 0; color: var(--stage-muted); font-size: var(--step--1); }
  .dock {
    position: fixed; left: 0; right: 0; bottom: 0; z-index: 6; display: flex; justify-content: space-between; align-items: center; gap: 12px;
    padding: 10px calc(env(safe-area-inset-right) + 16px) calc(env(safe-area-inset-bottom) + 10px) calc(env(safe-area-inset-left) + 16px);
    background: var(--stage-raised); border-top: 1px solid var(--stage-line);
  }
  .dock .primary { min-width: 9rem; }
  .tabs { gap: 4px; padding-left: calc(env(safe-area-inset-left) + 4px); padding-right: calc(env(safe-area-inset-right) + 4px); }
  .tabs button { flex: 1; border-color: transparent; background: transparent; padding: 0 4px; }
  .tabs button[aria-current] { color: var(--accent-text); font-weight: 600; }
</style>
