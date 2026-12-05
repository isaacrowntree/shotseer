<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { commands } from "../lib/bindings";
  import { thumbUrl } from "../lib/api";
  import { MONTHS, dayName, groupBy, os, plural, store } from "../lib/format";
  import type { LibDay, Stream } from "../lib/types";
  import { onMount } from "svelte";
  import { offerRejects, trashRejects } from "../lib/rejects.svelte"; // rejects to the Trash from anywhere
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
  // stream ONBOARD (J12-06/09, J1-09): an unreachable library says what to do and offers it.
  let retrying = $state(false);
  async function retry() { retrying = true; await app.refreshLibraries(); retrying = false; }
  async function locate() {
    const picked = await commands.pickFolder(`Where is your ${stream} folder now?`, null);
    if (!picked || !app.settings) return;
    const found = await commands.inspectLibrary(picked).catch((e) => { say.fail("read that folder", e); return null; });
    if (!found) return;
    const next = { ...$state.snapshot(app.settings), [stream]: { ...$state.snapshot(app.settings[stream]), dest: picked } };
    try { await app.saveSettings(next as typeof app.settings, app.info!.autostart); } catch (e) { say.fail("save the new library folder", e); return; }
    say.note(`Using ${picked}: ${found.photos.toLocaleString()} photos, ${found.clips.toLocaleString()} clips.`);
  }
  // Photos already on disk (a card copied to a folder, an old camera folder): opened where they are
  // (File › Open Folder…); importing from a folder rather than a card is stream G's drop-a-folder.
  async function openFolder() {
    const p = await commands.pickFolder("Open a folder of photos or clips", null);
    if (p) app.openPath(p);
  }
  // Stream G2 (J4-13): a year view. The years are links at the top; one opens that year as month
  // sections (each heading opens the month), "All years" goes back to every day. Remembered per stream.
  const years = $derived([...groupBy(days, (d) => d.year).keys()]);
  let year = $state<string | null>(null);
  $effect(() => { year = store.get<string | null>(`libYear:${stream}`, null); });
  const inYear = $derived(year && years.includes(year) ? year : null);
  function pickYear(y: string | null) { year = y; store.set(`libYear:${stream}`, y); }
  // Rejects to the Trash: the year shown, else the whole library.
  const scope = () => days.length ? { days: days.filter((d) => !inYear || d.year === inYear).map((d) => d.path), where: inYear ?? `the whole ${stream} library` } : null;
  onMount(() => offerRejects(scope));
  function trashHere() { const s = scope(); if (s) trashRejects(s); }
  const months = $derived.by(() => {
    if (!inYear) return [];
    const ydays = days.filter((d) => d.year === inYear);
    return [...groupBy(ydays, (d) => /^(\d{4}-\d{2})-/.exec(d.name)?.[1] ?? `${d.year}-??`).entries()].map(([key, mdays]) => {
      const mm = +key.slice(5, 7);
      return { key, label: mm ? MONTHS[mm - 1] : "Other", days: mdays, shots: mdays.reduce((a, d) => a + d.shots, 0) };
    });
  });
  const privacy = $derived(!!app.libError[stream]?.includes("Privacy & Security"));
</script>

<div class="toolbar">
  <h1>{stream === "photos" ? "Photos" : "Videos"}</h1>
  <span class="meta mono">{p?.dest ?? ""}</span>
  {#if days.length}<span class="meta num">{plural(total, noun)} · {plural(days.length, "day")}</span>{/if}
  <span class="spacer"></span>
  {#if days.length}<button class="btn ghost" id="library-trash-rejects" type="button" onclick={trashHere}>Move rejects{inYear ? ` from ${inYear}` : ""} to {os.trash}…</button>{/if}
  {#if p?.dest}<button class="btn ghost" type="button" onclick={() => commands.openPath(p.dest!)}>Open folder</button>{/if}
</div>

{#if p?.dest && app.libError[stream]}
  <div class="unreachable" id="library-unreachable" role="status">
    <p>{days.length ? `Can't reach the ${stream} folder: showing the days from when it was last read. ` : ""}{app.libError[stream]}</p>
    <div class="acts">
      <button class="btn" type="button" id="library-retry" onclick={retry} disabled={retrying}>{retrying ? "Looking…" : "Try again"}</button>
      {#if privacy}<button class="btn primary" type="button" onclick={() => commands.openPrivacySettings()}>Open Privacy Settings</button>
      {:else}<button class="btn" type="button" id="library-locate" onclick={locate}>Choose the folder…</button>{/if}
    </div>
  </div>
{/if}
{#if p?.dest && !days.length && app.libError[stream]}
  <!-- Unreachable and never read this session: the note above says why, no "nothing yet" -->
{:else if !p?.dest || !days.length}
  <div class="empty">
    <div class="frame" aria-hidden="true"><i></i><i></i><i></i><i></i></div>
    <h2>{p?.dest ? `Nothing in ${stream} yet` : `Choose where ${stream} go`}</h2>
    <p id="library-empty-hint">{p?.dest ? `Insert a camera card (or plug in a card reader) and it appears under Devices on the left. Shotseer copies it into ${p.dest}, one folder per shooting day.` : "Open Settings to pick a folder. Shotseer files everything by the day it was shot."}</p>
    {#if !p?.dest}<button class="btn primary" type="button" onclick={() => (app.settingsOpen = "library")}>Open Settings</button>
    {:else}<div class="acts"><button class="btn" type="button" id="library-open-folder" onclick={openFolder}>Open a folder…</button>
      {#if app.tidy.old?.dumps.length}<button class="btn" type="button" onclick={() => app.tidy.show()}>Tidy {app.tidy.old.dumps.length} old camera folders</button>{/if}</div>{/if}
  </div>
{:else}
  {#snippet card(d: LibDay)}
    {@const tx = text(d)}
    <button class="day-card" type="button" onclick={() => app.showDay(stream, d)}>
      <div class="cover">{#if d.cover}<img src={thumbUrl(d.cover, 520)} alt="" loading="lazy" decoding="async" onload={(e) => (e.currentTarget as HTMLElement).classList.add("loaded")} onerror={(e) => (e.currentTarget as HTMLElement).classList.add("loaded")} />{/if}</div>
      <span class="t">{tx.t}</span><span class="s">{tx.s}</span>
    </button>
  {/snippet}
  {#if years.length}
    <nav class="years" id="library-years" aria-label="Years">
      <button type="button" class="chip" aria-current={inYear ? undefined : "true"} onclick={() => pickYear(null)}>All years</button>
      {#each years as y (y)}<button type="button" class="chip num" data-year={y} aria-current={inYear === y ? "true" : undefined} onclick={() => pickYear(y)}>{y}</button>{/each}
    </nav>
  {/if}
  {#if inYear}
    <div class="cards" id="year-view">
      <h2 class="year-title">{inYear}</h2>
      {#each months as m (m.key)}
        <h3 class="month-title"><button type="button" class="link" data-month={m.key} title="Show the whole month"
          onclick={() => app.showMonth(stream, { key: m.key, label: m.label, year: inYear, days: m.days })}>{m.label}</button>
          <span class="s">{plural(m.days.length, "day")} · {plural(m.shots, noun)}</span></h3>
        {#each m.days as d (d.path)}{@render card(d)}{/each}
      {/each}
    </div>
  {:else}
    <div class="cards">
      {#each [...groupBy(days, (d) => d.year)] as [y, list] (y)}
        <h2 class="year-title">{y}</h2>
        {#each list as d (d.path)}{@render card(d)}{/each}
      {/each}
    </div>
  {/if}
{/if}

<style>
  .unreachable { margin: 14px 24px 0; padding: 10px 14px; border-radius: var(--r2); background: var(--raised); color: var(--fg); display: grid; gap: 8px; }
  .unreachable p { margin: 0; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: 14px; padding: 18px 24px 48px; }
  .year-title { grid-column: 1 / -1; margin: 18px 0 0; font: 600 var(--step-2) var(--font-display); font-variant-numeric: tabular-nums; }
  .year-title:first-child { margin-top: 0; }
  .month-title { grid-column: 1 / -1; margin: 10px 0 0; display: flex; gap: 10px; align-items: baseline; font: 600 var(--step-1) var(--font-display); }
  .month-title .s { font-weight: 400; }
  .years { display: flex; flex-wrap: wrap; gap: 6px; padding: 12px 24px 0; }
  .years .chip { padding: 3px 10px; border-radius: var(--r3); background: var(--raised); border: 1px solid var(--line); color: var(--fg); font-size: var(--step--1); }
  /* The year shown: neutral and solid (the violet is your pick, focus and the one primary action). */
  .years .chip[aria-current="true"] { background: var(--fg); color: var(--bg); border-color: var(--fg); font-weight: 600; }
  .years .chip:not([aria-current="true"]):hover { border-color: var(--control-border); }
  .day-card { display: grid; gap: 8px; padding: 0; border: 0; background: none; text-align: left; cursor: default; }
  .cover { aspect-ratio: 3 / 2; border-radius: var(--r2); background: var(--well); overflow: hidden; }
  .cover img { width: 100%; height: 100%; object-fit: cover; display: block; opacity: 0; transition: opacity var(--t-glide) var(--ease-out), transform var(--t-zoom) var(--ease-out); }
  .cover img:global(.loaded) { opacity: 1; }
  .day-card:hover .cover img { transform: scale(1.03); }
  .t { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .s { color: var(--muted); font-size: var(--step--1); font-variant-numeric: tabular-nums; }
  .frame { width: 88px; height: 64px; position: relative; margin-bottom: 8px; }
  .frame i { position: absolute; width: 18px; height: 18px; border: 0 solid var(--faint); }
  .frame i:nth-child(1) { left: 0; top: 0; border-width: 3px 0 0 3px; }
  .frame i:nth-child(2) { right: 0; top: 0; border-width: 3px 3px 0 0; }
  .frame i:nth-child(3) { left: 0; bottom: 0; border-width: 0 0 3px 3px; }
  .frame i:nth-child(4) { right: 0; bottom: 0; border-width: 0 3px 3px 0; }
</style>
