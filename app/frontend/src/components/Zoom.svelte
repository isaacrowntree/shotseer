<script lang="ts">
  import { app } from "../lib/state.svelte";
</script>
<label class="zoom"><span>Size</span>
  <input id="zoom" type="range" min="96" max="360" step="8" value={app.tile} aria-label="Thumbnail size"
    oninput={(e) => app.setTile(+(e.currentTarget as HTMLInputElement).value)} />
</label>
<style>
  .zoom { display: flex; align-items: center; gap: 8px; color: var(--muted); }
  input { width: 110px; accent-color: var(--accent); }
</style>
