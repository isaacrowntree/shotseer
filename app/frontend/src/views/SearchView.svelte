<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import PersonChip from "../components/PersonChip.svelte"; // stream PEOPLE
  import { people } from "../lib/people.svelte";
  import type { SearchResult } from "../lib/types";
  let { query }: { query: string } = $props();
  let res = $state<SearchResult | null>(null);
  let error = $state<string | null>(null);
  $effect(() => {
    const q = query;
    res = null; error = null;
    commands.searchTag(q).then((r) => { if (q === query) res = r; }).catch((e) => (error = String(e)));
  });
  const shots = $derived(res ? res.shots.filter((s) => people.matches(s)) : []); // stream PEOPLE: person filter
  $effect(() => { if (res) perfMark("view:search", { shots: res.shots.length }); }); // perf trace (lib/perf.ts)
</script>

<div class="toolbar">
  <h1>“{query}”</h1>
  {#if res}<span class="meta num">{res.tag ? `${plural(res.shots.length, "shot")} tagged ${res.tag}` : "No tag matches that word yet"}</span>{/if}
  <span class="spacer"></span><PersonChip /><Zoom />
</div>
{#if error}<div class="empty"><h2>Search isn't available</h2><p>{error}</p></div>
{:else if !res}<div class="loading"><div class="spinner"></div>Searching your library…</div>
{:else if !shots.length}<div class="empty"><h2>Nothing found</h2><p>{app.ai.indexed ? "Try another word: surfing, sunset, salsa, portrait, beach, stage lighting…" : "Siftshot is still analysing your library. Search works on analysed photos."}</p></div>
{:else}
  <div class="days"><Grid>{#each shots as s, i (s.id + i)}<Tile shot={s} onopen={() => (app.viewer = { list: shots, index: i })} />{/each}</Grid></div>
{/if}
<style>.days { padding: 14px 24px 24px; }</style>
