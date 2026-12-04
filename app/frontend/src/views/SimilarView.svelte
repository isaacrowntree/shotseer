<script lang="ts">
  // Stream G: photos that look like one photo (Find similar, from a tile's menu or the loupe), most
  // alike first, from the AI's stored vectors (works without the text encoder).
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { problemOf, problemText } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys, targetIn } from "../lib/marks.svelte";
  import { useSelection } from "../lib/selection.svelte";
  import { commands } from "../lib/bindings";
  import { plural } from "../lib/format";
  import { shotMenu } from "../lib/menu.svelte";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import type { Shot } from "../lib/types";
  let { path, name }: { path: string; name: string } = $props();
  let shots = $state<Shot[] | null>(null);
  let error = $state<string | null>(null);
  $effect(() => {
    const p = path;
    shots = null; error = null;
    const stamp = marks.stamp();
    commands.findSimilar(p).then((r) => { if (p === path) { marks.settle(r, stamp); shots = r; } }).catch((e) => {
      if (p !== path) return;
      const why = problemOf(e);
      error = /hasn't been analysed/.test(`${why.sentence} ${why.detail}`)
        ? "This photo hasn't been analysed yet. Siftshot analyses new photos in the background; try again in a moment."
        : problemText(e, "find similar photos");
    });
  });
  const list = $derived(shots ?? []);
  const sel = useSelection(() => list);
  onMount(() => bind(markKeys(targetIn(() => list))));
</script>

<div class="toolbar">
  <h1>Like {name}</h1>
  {#if shots}<span class="meta num" id="similar-count">{plural(shots.length, "photo")}, most alike first</span>{/if}
  <span class="spacer"></span><Zoom />
</div>
{#if error}<div class="empty"><h2>Can't find similar photos yet</h2><p>{error}</p><button class="btn primary" type="button" onclick={() => app.back()}>Back</button></div>
{:else if !shots}<div class="loading"><div class="spinner"></div>Looking for photos like this one…</div>
{:else if !shots.length}<div class="empty"><h2>Nothing much like it</h2><p>No other photo in the library looks close to this one.</p><button class="btn primary" type="button" onclick={() => app.back()}>Back</button></div>
{:else}
  <div class="days"><Grid select label={`Photos like ${name}`}>{#each list as s, i (s.id + i)}<Tile shot={s} {sel} marks={marks.of(s)} oncontextmenu={(e) => shotMenu(e, s, list)} />{/each}</Grid></div>
{/if}
<style>.days { padding: 14px 24px 24px; }</style>
