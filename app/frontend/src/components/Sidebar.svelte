<script lang="ts">
  import { app, sameCard, shotsWords } from "../lib/state.svelte";
  import { onResize } from "../lib/observe";
  import { fmtBytes, fmtN, platform } from "../lib/format";
  import Panel from "./Panel.svelte";
  import NavItem from "./NavItem.svelte";
  import DateTree from "./DateTree.svelte";
  import Icon from "./Icon.svelte";
  import ReachBadge from "./ReachBadge.svelte"; // stream DESKUI: Linux has no title bar of ours; the badge sits here
  import HealthBar from "./HealthBar.svelte"; // stream ONBOARD
  import { people } from "../lib/people.svelte"; // stream PEOPLE
  import type { Stream } from "../lib/types";

  const v = $derived(app.view);
  // The date tree hangs under the library you're browsing.
  const treeStream = $derived<Stream>(v.kind === "library" ? v.stream : "photos");
  const total = (s: Stream) => app.lib[s].reduce((a, d) => a + d.shots, 0);
  let q = $state("");
  // Stream G (J10-20, J4-04): libraries that aren't plugged in, under Library (browsed in Collections).
  import { commands } from "../lib/bindings";
  import type { OfflineLibrary } from "../lib/types";
  let offline = $state<OfflineLibrary[]>([]);
  $effect(() => { void app.lib.photos.length; commands.offlineLibraries().then((o) => (offline = o)).catch(() => {}); });
  const driveName = (root: string) => root.replace(/[\\/]+$/, "").split(/[\\/]/).filter(Boolean).slice(-2).join("/") || root;
  // Safelight stage mode: with the loupe, Edit or Compare open, the sidebar darkens with the stage.
  const stage = $derived(!!app.viewer || !!app.compare);
  // The nav fades out at its bottom edge while there's more below (never a hard cut at Settings).
  let nav = $state<HTMLElement>();
  let more = $state(false);
  function edge() { if (nav) more = nav.scrollTop + nav.clientHeight < nav.scrollHeight - 2; }
  $effect(() => {
    const n = nav;
    if (!n) return;
    const stopSize = onResize([n, ...n.children], edge);
    edge();
    return stopSize;
  });
</script>

<aside class="sidebar chrome" class:on-stage={stage} aria-label="Sources">
  <div class="brand"><img src="/logo.svg" alt="" width="22" height="22" /><span>Shotseer</span>{#if platform === "linux"}<span class="grow"></span><ReachBadge />{/if}</div>
  <nav bind:this={nav} class:more onscroll={edge}>
    <Panel id="devices" title="Devices">
      <ul id="cards" class="nav-list">
        {#each app.cards.length > 1 ? [app.allCards()!, ...app.cards] : app.cards as c (c.root)}
          {@const n = app.imp && sameCard(app.imp.card, c) && app.imp.preview && !app.imp.removed ? app.imp.preview.new_shots : 0}
          <li class="card">
            <NavItem icon="card" cls="wrap" current={v.kind === "import" && v.root === c.root} onclick={() => app.openImport(c)} attrs={{ "data-card": c.root }}>
              {c.label}
            </NavItem>
            <!-- The count and Eject share the row's end: Eject replaces the count on hover or focus (J2-10),
                 so neither covers the other or the name, at any text size. -->
            {#if n || !c.root.includes("|")}<span class="end">
              {#if n}<span class="pill num">{fmtN(n)}</span>{/if}
              {#if !c.root.includes("|")}
                <button class="eject" type="button" title={`Eject ${c.label}`} aria-label={`Eject ${c.label}`} data-eject={c.root}
                  disabled={!!app.running} onclick={() => app.ejectCard(c)}>⏏</button>
              {/if}
            </span>{/if}
          </li>
        {:else}
          <li class="nav-empty">Insert a camera card to import</li>
        {/each}
        <!-- Stream SAFE-CARD: the copy's progress from any view (J2-12), then the last import (J2-11). -->
        {#if app.running?.progress}
          {@const r = app.running}
          {@const pr = r.progress!}
          <li class="importing" id="sidebar-import">
            <button type="button" onclick={() => app.openImport(r.card)} title={`Back to ${r.card.label}`}>
              <span>Importing {fmtN(pr.files_done)} / {fmtN(pr.files_total)} files{r.speed?.left != null ? ` · ${Math.max(1, Math.round(r.speed.left / 60))} min left` : ""}</span>
              <span class="bar" class:stalled={r.speed?.stalled}><i style:width={`${pr.bytes_total ? (100 * pr.bytes_done) / pr.bytes_total : 0}%`}></i></span>
            </button>
          </li>
        {:else if app.lastImport}
          {@const l = app.lastImport}
          <li class="importing last" id="sidebar-last-import">
            <button type="button" onclick={() => (app.cards.some((c) => sameCard(c, l.card)) ? app.openImport(l.card) : app.showImported(l.done))}
              title={l.done.verdict.text}>
              <span>Last import: {shotsWords(l.done.photos, l.done.clips)}{l.done.bytes ? ` · ${fmtBytes(l.done.bytes)}` : ""}</span>
              <span class="sub {l.done.verdict.level}">{l.done.stopped ? "Stopped early" : l.done.verdict.level === "Safe" ? `${l.card.label}: safe to format` : l.done.verdict.level === "OneCopy" ? `${l.card.label}: one copy only` : `${l.card.label}: not safe to format`}</span>
            </button>
          </li>
        {/if}
      </ul>
    </Panel>

    <Panel id="library" title="Library">
      <form class="search" role="search" onsubmit={(e) => { e.preventDefault(); app.search(q); }}>
        <!-- stream ONBOARD (J12-08): never disabled; without the AI, focusing it offers the install. -->
        <!-- stream G (J4-01/J4-02): names, keywords, captions and dates always; what's in photos with the AI. -->
        <input type="search" id="search" placeholder={app.ai.available ? "Search: beach baptism, picks 2025…" : "Search: day names, picks 2025…"} bind:value={q} aria-label="Search the library"
          title={app.ai.available ? "Day names, keywords, captions, people, dates, “picks”, “5 stars”, “85mm”, and what's in the photos" : "Day names, keywords, captions, people, dates, “picks”, “5 stars”, “85mm” (install the AI to also find what's in photos)"} />
      </form>
      <ul id="libraries" class="nav-list">
        {#each ["photos", "videos"] as const as s (s)}
          <li>
            <NavItem icon={s} current={v.kind === "library" && v.stream === s && !v.day && !v.month} onclick={() => app.showLibrary(s)}
              count={app.lib[s].length ? fmtN(total(s)) : ""} attrs={{ "data-lib": s }}>
              {s === "photos" ? "Photos" : "Videos"}<span class="sub">{app.settings?.[s]?.dest || "No folder yet"}</span>
            </NavItem>
            {#if treeStream === s && app.lib[s].length}<DateTree stream={s} />{/if}
          </li>
        {/each}
        <!-- stream G: smart collections (stream LIB's view), reachable at last. -->
        <li><NavItem icon="collections" current={v.kind === "collections"} onclick={() => app.showCollections()} attrs={{ "data-collections": "1" }}>Collections</NavItem></li>
        {#each offline as lib (lib.id)}
          <li class="offline" title={`Not plugged in: last seen ${lib.seen.replace("T", " ").slice(0, 16)} at ${lib.root}`}>
            <NavItem icon="drive" current={v.kind === "collections" && v.id === `offline:${lib.id}`} onclick={() => app.showCollections(`offline:${lib.id}`)} attrs={{ "data-offline": lib.id }}>
              {driveName(lib.root)}<span class="sub">Not plugged in · {lib.days.length} days</span>
            </NavItem>
          </li>
        {/each}
        <li><NavItem icon="map" current={v.kind === "map"} onclick={() => app.navigate({ kind: "map" })} attrs={{ "data-map": "1" }}>Map</NavItem></li>
        <li><NavItem icon="people" current={v.kind === "people"} onclick={() => { people.init(); app.navigate({ kind: "people" }); }}
          count={people.status?.enabled && people.visible.length ? fmtN(people.visible.length) : ""} attrs={{ "data-people": "1" }}>People</NavItem></li>
      </ul>
    </Panel>

    <Panel id="sync-panel" title="Sync">
      <ul id="sync-nav" class="nav-list">
        <li><NavItem icon="sync" current={v.kind === "sync"} onclick={() => app.sync.show()} attrs={{ "data-sync": "1" }}>
          {app.sync.status?.role === "main" ? "Main library" : app.sync.status?.role === "travel" ? `Send to ${app.sync.status.peers[0]?.name ?? "main library"}` : "Main library & travel"}
          <!-- stream G (J1-13): say what it's for before it's set up. -->
          {#if !app.sync.status?.role || app.sync.status.role === "standalone"}<span class="sub">Send photos from a laptop to your main computer</span>{/if}
        </NavItem></li>
      </ul>
    </Panel>

    <Panel id="tidy" title="Tidy up" hidden={!app.tidy.old?.library} attrs={{ id: "tidy-section" }}>
      <ul id="tidy" class="nav-list">
        <li><NavItem icon="tidy" current={v.kind === "tidy"} onclick={() => app.tidy.show()} count={app.tidy.old?.dumps.length ? fmtN(app.tidy.old.dumps.length) : undefined}>Old imports</NavItem></li>
      </ul>
    </Panel>
  </nav>
  {#if people.progress}
    {@const [d, t] = people.progress}
    <div class="ai" title="Shotseer is looking for faces in your photos, on this computer.">
      <span>Finding people {fmtN(d)} / {fmtN(t)}</span><div class="bar"><i style:width={`${(100 * d) / Math.max(t, 1)}%`}></i></div>
    </div>
  {/if}
  {#if app.ai.progress}
    {@const [d, t] = app.ai.progress}
    <div class="ai" title="Shotseer is analysing your photos on this computer for search, tags and suggestions.">
      <span>Analysing photos {fmtN(d)} / {fmtN(t)}</span><div class="bar"><i style:width={`${(100 * d) / Math.max(t, 1)}%`}></i></div>
    </div>
  {/if}
  <HealthBar />
  <button id="open-settings" class="settings" type="button" onclick={() => (app.settingsOpen = "normal")}>
    <Icon name="settings" />
    Settings
  </button>
</aside>

<style>
  /* A container, so large text (200%) squeezes the sidebar's extras first, not the content beside it. */
  .sidebar { container: sidebar / inline-size; display: flex; flex-direction: column; gap: 4px; background: var(--panel); color: var(--fg); border-right: 1px solid var(--line); padding: 12px 10px 10px; min-height: 0;
    transition: background-color var(--t-glide) var(--ease-out), color var(--t-glide) var(--ease-out); }
  /* On the stage the edge is quiet (the stage's line is for controls). */
  .sidebar.on-stage { border-right-color: var(--stage-raised); }
  .brand { display: flex; align-items: center; gap: 9px; padding: 2px 8px 8px; font: 600 var(--step-1) var(--font-display); }
  .brand .grow { flex: 1; }
  :global(:root.windows) .brand, :global(:root.mac) .brand { display: none; } /* the title bar carries the name */
  nav { flex: 1; overflow: hidden auto; min-height: 0; display: flex; flex-direction: column; gap: 2px; }
  nav.more { mask-image: linear-gradient(to bottom, black calc(100% - 2.5rem), transparent); }
  .nav-list { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: minmax(0, 1fr); gap: 1px; }
  .nav-list > li { min-width: 0; position: relative; }
  .nav-list > li.card { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; }
  .end { display: grid; place-items: center; padding-right: 4px; }
  .end > * { grid-area: 1 / 1; }
  .pill { background: var(--accent); color: var(--accent-ink); border-radius: 99px; padding: 0 7px; font-weight: 600; font-size: var(--step--1); pointer-events: none; transition: opacity var(--t-quick) var(--ease-out); }
  .eject { min-width: var(--target); min-height: var(--target); border: 0; border-radius: var(--r2); background: var(--raised); color: var(--muted); cursor: default; opacity: 0; transition: opacity var(--t-quick) var(--ease-out); }
  .card:is(:hover, :focus-within) .eject { opacity: 1; }
  .card:is(:hover, :focus-within) .pill { opacity: 0; }
  .eject:hover { color: var(--fg); }
  .importing button { display: grid; gap: 4px; width: 100%; padding: 6px 8px; border: 0; background: none; color: var(--muted); font-size: var(--step--1); text-align: left; cursor: default; border-radius: var(--r2); }
  .importing button:hover { background: var(--raised); color: var(--fg); }
  .importing .bar { height: 3px; border-radius: 99px; background: var(--well); overflow: hidden; }
  .importing .bar i { display: block; height: 100%; background: var(--accent); }
  .importing .bar.stalled i { background: var(--danger); }
  .importing .sub { color: var(--danger); }
  .importing .sub.Safe { color: var(--muted); }
  .importing .sub.OneCopy { color: var(--warn); }
  .offline :global(.nav-item) { opacity: 0.7; }
  .nav-empty { padding: 6px 8px; color: var(--faint); font-size: var(--step--1); }
  .search input { width: 100%; padding: 6px 9px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); margin: 2px 0 6px; }
  .search input:focus { border-color: var(--accent-text); }
  .ai { display: grid; gap: 4px; padding: 6px 8px; font-size: var(--step--1); color: var(--muted); }
  .ai .bar { height: 3px; border-radius: 99px; background: var(--well); overflow: hidden; }
  .ai .bar i { display: block; height: 100%; background: var(--accent); }
  .settings { display: flex; align-items: center; gap: 9px; width: 100%; padding: 11px 8px 7px; margin-top: 6px; border: 0; border-top: 1px solid var(--line); background: none; cursor: default; text-align: left; }
  .settings:hover { color: var(--fg); background: var(--raised); }
  .settings :global(.icon) { color: var(--muted); }
  /* Narrow for its text (large text sizes): second lines and the brand go; the names stay. */
  @container sidebar (max-width: 11rem) {
    .nav-list > li:not(.importing) .sub, .brand span { display: none; }
  }
</style>
