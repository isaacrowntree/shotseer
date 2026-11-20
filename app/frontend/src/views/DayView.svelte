<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { api } from "../lib/api";
  import { dayName, plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import Icon from "../components/Icon.svelte";
  import type { LibDay, Shot, Stream } from "../lib/types";
  let { stream, day }: { stream: Stream; day: LibDay } = $props();

  let shots = $state<Shot[] | null>(null);
  $effect(() => {
    const path = day.path;
    const cached = app.dayCache.get(path);
    shots = cached ?? null;
    // Instant from memory; refresh quietly and redraw only if the folder changed.
    app.loadDay(path).then((fresh) => {
      if (day.path !== path) return;
      if (!cached || fresh.map((x) => x.id).join() !== cached.map((x) => x.id).join()) shots = fresh;
    });
  });
  const dn = $derived(dayName(day.name));
</script>

<div class="toolbar">
  <button class="btn ghost" type="button" onclick={() => app.showLibrary(stream)}><Icon name="back" /> All days</button>
  <h1>{dn.event || dn.date}{#if dn.event}<span class="sub">{" · "}{dn.date}</span>{/if}</h1>
  <span class="meta num">{day.outside ? `${plural(shots?.length ?? 0, "shot")} · not in your library` : plural(day.shots, stream === "videos" ? "clip" : "shot")}</span>
  <span class="spacer"></span>
  <Zoom />
  <button class="btn ghost" type="button" onclick={() => api.openPath(day.path)}>Open folder</button>
</div>

{#if !shots}
  <div class="loading"><div class="spinner"></div>Reading folder…</div>
{:else}
  <div class="days">
    <Grid>
      {#each shots as s, i (s.id)}
        <Tile shot={s} onopen={() => (app.viewer = { list: shots!, index: i })} />
      {/each}
    </Grid>
    <div class="keys"><span><kbd>← → ↑ ↓</kbd> move</span><span><kbd>Space</kbd> view</span><span><kbd>Esc</kbd> close</span></div>
  </div>
{/if}

<style>
  .days { padding: 14px 24px 24px; }
  .sub { color: var(--muted); font-weight: 400; }
  .keys { display: flex; gap: 12px; color: var(--faint); font-size: var(--step--1); padding-top: 24px; }
</style>
