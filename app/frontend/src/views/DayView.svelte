<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { commands, events } from "../lib/bindings";
  import { dayName, fmtN, plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import Icon from "../components/Icon.svelte";
  import SegmentName from "../components/SegmentName.svelte";
  import type { Cull, LibDay, Segment, Shot, Stream } from "../lib/types";
  let { stream, day }: { stream: Stream; day: LibDay } = $props();

  let shots = $state<Shot[] | null>(null);
  let cull = $state<Record<string, Cull>>({});
  let analysing = $state(false);
  let expanded = $state<Set<number>>(new Set());
  let allOpen = $state(false);
  let filter = $state<"all" | "picks" | "rejects">("all");

  $effect(() => {
    const path = day.path;
    const cached = app.dayCache.get(path);
    shots = cached ?? null; cull = {}; expanded = new Set(); allOpen = false;
    app.loadDay(path).then((fresh) => {
      if (day.path !== path) return;
      if (!cached || fresh.map((x) => x.id).join() !== cached.map((x) => x.id).join()) shots = fresh;
    });
    if (stream === "photos" && !day.outside) {
      analysing = true;
      commands.cullDay(path).then((c) => { if (day.path === path) cull = Object.fromEntries(c.map((x) => [x.id, x])); })
        .catch(() => {}).finally(() => { if (day.path === path) analysing = false; });
    }
  });

  const isRejected = (c?: Cull) => c?.flag === "reject" || (!c?.flag && (c?.blurry || c?.misfire || c?.eyes_closed || c?.soft_face));
  // Faces are measured after the first pass: cull again once they're in for this day
  // (keeping flags set meanwhile).
  $effect(() => {
    const path = day.path;
    if (stream !== "photos" || day.outside) return;
    const off = events.cullFaces.listen(({ payload: p }) => {
      if (p !== path || day.path !== path) return;
      commands.cullDay(path).then((c) => {
        if (day.path === path) cull = Object.fromEntries(c.map((x) => [x.id, { ...x, flag: cull[x.id]?.flag ?? x.flag }]));
      }).catch(() => {});
    });
    return () => { off.then((f) => f()); };
  });
  const isPick = (c?: Cull) => c?.flag === "pick" || (!c?.flag && c?.pick);
  // Bursts collapse to their best frame unless expanded; filters apply on top.
  const visible = $derived.by(() => {
    if (!shots) return [];
    return shots.filter((s) => {
      const c = cull[s.id];
      if (filter === "picks" && !isPick(c)) return false;
      if (filter === "rejects" && !isRejected(c)) return false;
      if (c && c.stack != null && c.stack_size > 1 && !c.best && !allOpen && !expanded.has(c.stack) && filter === "all") return false;
      return true;
    });
  });
  // Segments (numbered sub-folders of the day): one section each, the day folder's own shots first.
  const sections = $derived.by(() => {
    const by = new Map<number, { seg: Segment | null; shots: Shot[] }>();
    for (const s of visible) {
      const n = s.segment?.number ?? 0;
      if (!by.has(n)) by.set(n, { seg: s.segment ?? null, shots: [] });
      by.get(n)!.shots.push(s);
    }
    return [...by.entries()].sort((a, b) => a[0] - b[0]).map(([, v]) => v);
  });
  const ordered = $derived(sections.flatMap((x) => x.shots));
  async function renameSegment(seg: Segment, name: string | null, place: string | null) {
    try {
      await commands.segmentRename(day.path, seg.number, name, place);
      shots = await app.loadDay(day.path);
      commands.cullDay(day.path).then((c) => { cull = Object.fromEntries(c.map((x) => [x.id, x])); }).catch(() => {});
      app.refreshTether();
    } catch (e) { app.showToast(String(e), true); }
  }
  const counts = $derived.by(() => {
    const cs = Object.values(cull);
    return { stacks: new Set(cs.filter((c) => c.stack != null && c.stack_size > 1).map((c) => c.stack)).size,
      picks: cs.filter(isPick).length, rejects: cs.filter(isRejected).length };
  });
  function toggleStack(k: number | null) {
    if (k == null) return;
    const s = new Set(expanded); s.has(k) ? s.delete(k) : s.add(k); expanded = s;
  }
  export async function flag(id: string, f: "pick" | "reject" | null) {
    const c = cull[id];
    if (!c) return;
    const next = c.flag === f ? null : f; // pressing the same key again clears it
    const before = c.flag;
    cull = { ...cull, [id]: { ...c, flag: next } }; // shown at once
    // Saves for one photo run in order (quick P/X/U), so the last key pressed is what's stored.
    const run = (saving.get(c.path) ?? Promise.resolve()).then(async () => { await commands.setFlag(c.path, next); });
    const tail = run.catch(() => {});
    saving.set(c.path, tail);
    try { await run; } catch (e) {
      // Not stored: show what is (unless a later key already changed it again).
      const now = cull[id];
      if (now && now.flag === next) cull = { ...cull, [id]: { ...now, flag: before } };
      app.showToast(String(e), true);
    } finally {
      if (saving.get(c.path) === tail) saving.delete(c.path);
    }
  }
  const saving = new Map<string, Promise<void>>();
  function keys(e: KeyboardEvent) {
    if (document.querySelector("dialog[open]") || (e.target as HTMLElement).matches?.("input, select, textarea")) return;
    const id = app.viewer ? app.viewer.list[app.viewer.index].id : (document.activeElement as HTMLElement | null)?.closest?.(".tile")?.getAttribute("data-id");
    const k = e.key.toLowerCase();
    if (k === "s" && !app.viewer) { e.preventDefault(); allOpen = !allOpen; expanded = new Set(); return; }
    if (!id || !cull[id]) return;
    if (k === "p") { e.preventDefault(); flag(id, "pick"); }
    else if (k === "x") { e.preventDefault(); flag(id, "reject"); }
    else if (k === "u") { e.preventDefault(); flag(id, null); }
  }
  const dn = $derived(dayName(day.name));
</script>

<svelte:document onkeydown={keys} />

<div class="toolbar">
  <button class="btn ghost" type="button" onclick={() => app.showLibrary(stream)}><Icon name="back" /> All days</button>
  <h1>{dn.event || dn.date}{#if dn.event}<span class="sub">{" · "}{dn.date}</span>{/if}</h1>
  <span class="meta num">{day.outside ? `${plural(shots?.length ?? 0, "shot")} · not in your library` : plural(day.shots, stream === "videos" ? "clip" : "shot")}</span>
  {#if analysing}<span class="meta">Analysing…</span>
  {:else if counts.stacks || counts.rejects}<span class="meta num">{plural(counts.stacks, "burst")} · {fmtN(counts.picks)} picks · {fmtN(counts.rejects)} to skip</span>{/if}
  <span class="spacer"></span>
  {#if Object.keys(cull).length}
    <div class="seg" role="group" aria-label="Show">
      {#each [["all", "All"], ["picks", "Picks"], ["rejects", "Skip"]] as [v, t] (v)}<button type="button" aria-pressed={filter === v} onclick={() => (filter = v as typeof filter)}>{t}</button>{/each}
    </div>
    <button class="btn ghost" type="button" aria-pressed={allOpen} onclick={() => { allOpen = !allOpen; expanded = new Set(); }} title="Show every frame of every burst (S)">{allOpen ? "Collapse bursts" : "Show all frames"} <kbd>S</kbd></button>
  {/if}
  <Zoom />
  <button class="btn ghost" type="button" onclick={() => commands.openPath(day.path)}>Open folder</button>
</div>

{#if !shots}
  <div class="loading"><div class="spinner"></div>Reading folder…</div>
{:else}
  <div class="days" class:tethered={app.tether?.running}>
    {#each sections as sec (sec.seg?.number ?? 0)}
      {#if sec.seg}
        <div class="segment-head">
          <span class="num">{String(sec.seg.number).padStart(2, "0")}</span>
          <SegmentName segment={sec.seg} onsave={(n, p) => renameSegment(sec.seg!, n, p)} compact />
          <span class="meta num">{plural(sec.shots.length, stream === "videos" ? "clip" : "shot")}</span>
        </div>
      {:else if sections.length > 1}
        <div class="segment-head"><span class="meta">In the day folder</span></div>
      {/if}
      <Grid>
        {#each sec.shots as s (s.id)}
          {@const c = cull[s.id]}
          <Tile shot={s} onopen={() => (app.viewer = { list: ordered, index: ordered.indexOf(s) })}
            cull={c ? { ...c, collapsed: !allOpen && !expanded.has(c.stack ?? -1) } : null} onexpand={() => toggleStack(c?.stack ?? null)} />
        {/each}
      </Grid>
    {/each}
    <div class="keys"><span><kbd>← → ↑ ↓</kbd> move</span>{#if app.tether?.running}<span><kbd>Space</kbd> new segment</span><span><kbd>Enter</kbd> view</span>{:else}<span><kbd>Space</kbd> view</span>{/if}<span><kbd>P</kbd> pick</span><span><kbd>X</kbd> reject</span><span><kbd>U</kbd> clear</span><span><kbd>S</kbd> bursts</span></div>
  </div>
{/if}

<style>
  .days { padding: 14px 24px 24px; }
  .days.tethered { padding-bottom: 90px; } /* room for the tether bar */
  .segment-head { display: flex; align-items: center; gap: 10px; margin: 22px 0 10px; }
  .segment-head:first-child { margin-top: 4px; }
  .segment-head .num { font: 600 var(--step-1) var(--font-display); color: var(--accent); min-width: 2ch; }
  .sub { color: var(--muted); font-weight: 400; }
  .keys { display: flex; gap: 12px; flex-wrap: wrap; color: var(--faint); font-size: var(--step--1); padding-top: 24px; }
  .btn[aria-pressed="true"] { color: var(--fg); background: var(--raised); }
</style>
