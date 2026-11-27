<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { thumbUrl } from "../lib/api";
  import { dayName, groupBy, plural } from "../lib/format";
  import type { LibDay, Stream } from "../lib/types";
  let { stream }: { stream: Stream } = $props();
  const p = $derived(app.settings?.[stream]);
  const days = $derived(app.lib[stream]);
  const total = $derived(days.reduce((a, d) => a + d.shots, 0));
  const noun = $derived(stream === "videos" ? "clip" : "shot");
  function text(d: LibDay) {
    const m = /^(\d{4}-\d{2}-\d{2})[ _-]*(.*)$/.exec(d.name);
    if (!m) return { t: d.name, s: plural(d.shots, noun) };
    const date = dayName(d.name, false).date;
    return { t: m[2] || date, s: `${m[2] ? `${date} · ` : `${m[1]} · `}${plural(d.shots, noun)}` };
  }
  $effect(() => perfMark("view:library", { days: days.length })); // perf trace (lib/perf.ts)
</script>

<div class="toolbar">
  <h1>{stream === "photos" ? "Photos" : "Videos"}</h1>
  <span class="meta mono">{p?.dest ?? ""}</span>
  {#if days.length}<span class="meta num">{plural(total, noun)} · {plural(days.length, "day")}</span>{/if}
  <span class="spacer"></span>
  {#if p?.dest}<button class="btn ghost" type="button" onclick={() => commands.openPath(p.dest!)}>Open folder</button>{/if}
</div>

{#if p?.dest && app.libError[stream]}
  <p class="unreachable" id="library-unreachable" role="status">{days.length ? `Can't reach the ${stream} folder: showing the days from when it was last read. ` : ""}{app.libError[stream]}</p>
{/if}
{#if p?.dest && !days.length && app.libError[stream]}
  <!-- Unreachable and never read this session: the note above says why, no "nothing yet" -->
{:else if !p?.dest || !days.length}
  <div class="empty">
    <div class="frame" aria-hidden="true"><i></i><i></i><i></i><i></i></div>
    <h2>{p?.dest ? `Nothing in ${stream} yet` : `Choose where ${stream} go`}</h2>
    <p>{p?.dest ? `Insert a Sony card and Siftshot will offer to import it into ${p.dest}, one folder per shooting day.` : "Open Settings to pick a folder. Siftshot files everything by the day it was shot."}</p>
    {#if !p?.dest}<button class="btn primary" type="button" onclick={() => (app.settingsOpen = "normal")}>Open Settings</button>{/if}
  </div>
{:else}
  <div class="cards">
    {#each [...groupBy(days, (d) => d.year)] as [year, list] (year)}
      <h2 class="year-title">{year}</h2>
      {#each list as d (d.path)}
        {@const tx = text(d)}
        <button class="day-card" type="button" onclick={() => app.showDay(stream, d)}>
          <div class="cover">{#if d.cover}<img src={thumbUrl(d.cover, 520)} alt="" loading="lazy" decoding="async" onload={(e) => (e.currentTarget as HTMLElement).classList.add("loaded")} onerror={(e) => (e.currentTarget as HTMLElement).classList.add("loaded")} />{/if}</div>
          <span class="t">{tx.t}</span><span class="s">{tx.s}</span>
        </button>
      {/each}
    {/each}
  </div>
{/if}

<style>
  .unreachable { margin: 14px 24px 0; padding: 10px 14px; border-radius: 6px; background: var(--raised); color: var(--fg); }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: 14px; padding: 18px 24px 48px; }
  .year-title { grid-column: 1 / -1; margin: 18px 0 0; font: 600 var(--step-2) var(--font-display); font-variant-numeric: tabular-nums; }
  .year-title:first-child { margin-top: 0; }
  .day-card { display: grid; gap: 8px; padding: 0; border: 0; background: none; text-align: left; cursor: default; }
  .cover { aspect-ratio: 3 / 2; border-radius: 6px; background: var(--well); overflow: hidden; }
  .cover img { width: 100%; height: 100%; object-fit: cover; display: block; opacity: 0; transition: opacity 0.25s, transform 0.4s; }
  .cover img:global(.loaded) { opacity: 1; }
  .day-card:hover .cover img { transform: scale(1.03); }
  .t { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .s { color: var(--muted); font-size: var(--step--1); font-variant-numeric: tabular-nums; }
  .frame { width: 88px; height: 64px; position: relative; margin-bottom: 8px; }
  .frame i { position: absolute; width: 18px; height: 18px; border: 0 solid var(--accent); }
  .frame i:nth-child(1) { left: 0; top: 0; border-width: 3px 0 0 3px; }
  .frame i:nth-child(2) { right: 0; top: 0; border-width: 3px 3px 0 0; }
  .frame i:nth-child(3) { left: 0; bottom: 0; border-width: 0 0 3px 3px; }
  .frame i:nth-child(4) { right: 0; bottom: 0; border-width: 0 3px 3px 0; }
</style>
