<script lang="ts">
  import { app } from "../lib/state.svelte";
</script>
<div id="toast" class="toast" class:err={app.toast?.err} class:above-bar={app.tether?.enabled} role="status" aria-live="polite" hidden={!app.toast}>
  {#if app.toast}<span>{app.toast.msg}</span>{#if app.toast.action}<button class="btn" type="button" onclick={() => { const run = app.toast!.action![1]; app.hideToast(); run(); }}>{app.toast.action[0]}</button>{/if}{/if}
</div>
<style>
  .toast { position: fixed; left: 50%; bottom: 22px; translate: -50% 0; z-index: 60; display: flex; align-items: center; gap: 12px; padding: 10px 12px 10px 16px; border-radius: 10px; background: var(--raised); border: 1px solid var(--line); box-shadow: 0 12px 40px oklch(0 0 0 / 0.35); }
  .toast.err { border-color: var(--danger); }
  /* Above the tether bar, never over it (stream C2: position only). */
  .toast.above-bar { bottom: 84px; }
</style>
