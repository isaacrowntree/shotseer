<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  // A whole month: day sections that load as they scroll into view.
  import { onMount, untrack } from "svelte";
  import { app } from "../lib/state.svelte";
  import { problemText } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys, targetIn } from "../lib/marks.svelte";
  import { useSelection } from "../lib/selection.svelte"; // stream A2 (named hunk): selection, D1
  import { dayName, os, plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import Icon from "../components/Icon.svelte";
  import PersonChip from "../components/PersonChip.svelte"; // stream PEOPLE
  import { people } from "../lib/people.svelte";
  import { shotMenu } from "../lib/menu.svelte"; // stream G (named hunk): the photo menu
  import type { LibDay, Shot, Stream } from "../lib/types";
  import FlagFilter from "../components/FlagFilter.svelte"; // the day view's Show toolbar
  import { FILTERS, monthFilter, passes, type Filter } from "../lib/flagfilter";
  import { offerRejects, rejectsAmong, trashRejects } from "../lib/rejects.svelte"; // rejects to the Trash from anywhere
  let { stream, month }: { stream: Stream; month: { key: string; label: string; year: string; days: LibDay[] } } = $props();

  let loaded = $state<Record<string, Shot[]>>({});
  let failed = $state<Record<string, string>>({});
  const order = $derived([...month.days].reverse());
  // Which photos by your marks (the day view's toolbar), remembered per month for the session; the
  // loupe and Edit step through what it lets through (the selection's list is `all`).
  const MONTH_FILTERS: Filter[] = ["all", "picks", "rejects", "unflagged", "rated", "edited"];
  let filter = $state<Filter>(monthFilter.get(untrack(() => `${stream}:${month.key}`)));
  $effect(() => monthFilter.set(`${stream}:${month.key}`, filter));
  // stream PEOPLE: the person filter applies to every day of the month.
  const shown = (path: string) => (loaded[path] ?? []).filter((s) => people.matches(s) && passes(filter, s, marks.of(s)));
  const all = $derived(order.flatMap((d) => shown(d.path)));
  const sel = useSelection(() => all);
  const total = $derived(month.days.reduce((a, d) => a + d.shots, 0));
  // Rejects to the Trash: the whole month's (every day, loaded or not); the count is the loaded days'.
  const scope = () => ({ days: month.days.map((d) => d.path), where: `${month.label} ${month.year}` });
  const seenRejects = $derived(rejectsAmong(Object.values(loaded).flat()).length);
  onMount(() => offerRejects(scope));
  let moved = untrack(() => app.rejectsMoved);
  $effect(() => {
    const m = app.rejectsMoved;
    if (m === moved) return;
    moved = m;
    untrack(() => Object.keys(loaded)).forEach(async (path) => {
      try { const shots = await app.loadDay(path); loaded = { ...loaded, [path]: shots }; } catch { /* the day's own error shows next time */ }
    });
  });

  function lazy(node: HTMLElement, path: string) {
    const io = new IntersectionObserver(async (es) => {
      if (!es.some((e) => e.isIntersecting)) return;
      io.disconnect();
      try {
        const shots = app.dayCache.get(path) ?? (await app.loadDay(path));
        loaded = { ...loaded, [path]: shots };
      } catch (e) { failed = { ...failed, [path]: problemText(e, "read this day") }; }
    }, { root: node.closest("main"), rootMargin: "800px" });
    io.observe(node);
    return { destroy: () => io.disconnect() };
  }
  // Flags, stars and labels work here as in a day, in the grid and the loupe (R18).
  onMount(() => bind(markKeys(targetIn(() => all))));
  $effect(() => perfMark("view:month", { days: month.days.length })); // perf trace (lib/perf.ts)
</script>

<div class="toolbar">
  <button class="btn ghost" type="button" onclick={() => app.showLibrary(stream)}><Icon name="back" /> All days</button>
  <h1>{month.label} {month.year}</h1>
  <span class="meta num">{plural(total, stream === "videos" ? "clip" : "photo")} · {plural(month.days.length, "day")}</span>
  <span class="spacer"></span>
  <FlagFilter bind:value={filter} only={MONTH_FILTERS} />
  <button class="btn ghost" id="month-trash-rejects" type="button" onclick={() => trashRejects(scope())}>Move {seenRejects ? plural(seenRejects, "reject") : "rejects"} to {os.trash}…</button>
  {#if stream === "photos"}<PersonChip />{/if}
  <Zoom />
</div>
<div class="days">
  {#each order as d (d.path)}
    {@const dn = dayName(d.name)}
    <section class="day" use:lazy={d.path}>
      <header class="day-head">
        <h2><button class="link" type="button" onclick={() => app.showDay(stream, d)}>{dn.event ? `${dn.date} · ${dn.event}` : dn.date}</button></h2>
        <span class="meta">{plural(d.shots, stream === "videos" ? "clip" : "photo")}</span>
      </header>
      {#if loaded[d.path] && filter !== "all" && !shown(d.path).length}
        <p class="none">No {FILTERS.find(([v]) => v === filter)?.[1].toLowerCase()} in this day.</p>
      {:else if loaded[d.path]}
        <Grid select label={dn.date}>
          {#each shown(d.path) as s (s.id)}
            <Tile shot={s} {sel} marks={marks.of(s)} oncontextmenu={(e) => shotMenu(e, s, shown(d.path))} />
          {/each}
        </Grid>
      {:else if failed[d.path]}
        <div class="wait">{failed[d.path]}</div>
      {:else}
        <div class="wait">…</div>
      {/if}
    </section>
  {/each}
</div>

<style>
  .days { padding: 4px 24px 48px; }
  .day { content-visibility: auto; contain-intrinsic-size: auto 600px; }
  .day-head { position: sticky; top: 63px; z-index: 2; display: flex; align-items: baseline; gap: 12px; padding: 18px 0 10px; background: linear-gradient(var(--bg) 70%, transparent); }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .link { border: 0; background: none; padding: 0; font: inherit; color: inherit; cursor: default; }
  .link:hover { text-decoration: underline; text-underline-offset: 3px; }
  .meta { color: var(--muted); }
  .none { margin: 0 0 8px; color: var(--muted); }
  .wait { min-height: 160px; display: grid; place-items: center; color: var(--faint); }
</style>
