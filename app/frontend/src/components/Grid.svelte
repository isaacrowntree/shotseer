<script lang="ts">
  // Justified rows: each shot keeps its shape; rows fill the width like a contact sheet. A listbox of
  // tiles (options) when the view has a selection (D1): screen readers switch to focus mode, so single
  // keys (P, X, 0–5) reach the app, and the grid is one tab stop (the tiles' roving tabindex).
  import type { Snippet } from "svelte";
  let { children, label = "Photos", select = false }: { children: Snippet; label?: string; select?: boolean } = $props();
</script>

<div class="grid" role={select ? "listbox" : undefined} aria-multiselectable={select ? true : undefined} aria-label={select ? label : undefined}>{@render children()}</div>

<style>
  .grid { display: flex; flex-wrap: wrap; gap: 6px; }
  .grid::after { content: ""; flex-grow: 1e4; }
</style>
