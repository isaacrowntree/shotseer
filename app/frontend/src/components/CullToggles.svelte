<script lang="ts">
  // Stream E (E2): the culling loop's switches, shown where you cull: Auto-advance (J3-10: after a
  // flag, stars or a label, on to the next photo; Caps Lock does the same) and, while tethering in the
  // loupe, Show latest (each new frame from the camera is shown as it lands).
  import { app } from "../lib/state.svelte";
  import { cull } from "../lib/cull.svelte";
  let { latest = false }: { latest?: boolean } = $props();
</script>

<button class="btn ghost" type="button" id={latest ? "loupe-advance" : "auto-advance"} aria-pressed={cull.autoAdvance} onclick={() => cull.toggleAdvance()}
  title="After P, X, U, a star or a label, go on to the next photo (Caps Lock does the same while it's on)">Auto-advance</button>
{#if latest && app.tether?.running}<button class="btn ghost" type="button" id="show-latest" aria-pressed={cull.showLatest} onclick={() => cull.toggleLatest()}
  title="Show each new frame from the camera as it arrives">Show latest</button>{/if}
