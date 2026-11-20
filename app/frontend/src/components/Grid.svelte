<script lang="ts">
  // Justified rows: each shot keeps its shape; rows fill the width like a contact sheet.
  import type { Snippet } from "svelte";
  let { children }: { children: Snippet } = $props();
</script>

<div class="grid">{@render children()}</div>

<style>
  .grid { display: flex; flex-wrap: wrap; gap: 6px; }
  .grid::after { content: ""; flex-grow: 1e4; }
</style>
