<script lang="ts">
  // stream MAC (M16): macOS refused Siftshot access to a card (Privacy › Files & Folders ›
  // Removable Volumes). A plain sentence and the way to fix it, until access comes back.
  import { onMount } from "svelte";
  import { commands, events } from "../lib/bindings";
  let volume = $state<string | null>(null);
  onMount(() => {
    const off = events.cardsBlocked.listen(({ payload }) => (volume = payload));
    return () => { off.then((f) => f()); };
  });
</script>
{#if volume !== null}
  <div class="privacy" role="alert" id="cards-blocked">
    <span>macOS isn't letting Siftshot read the card{volume ? ` “${volume}”` : ""}. Allow <b>Removable Volumes</b> for Siftshot in System Settings › Privacy & Security › Files & Folders.</span>
    <button class="btn primary" type="button" onclick={() => commands.openPrivacySettings()}>Open Privacy Settings</button>
  </div>
{/if}
<style>
  .privacy { position: fixed; left: 50%; top: 52px; translate: -50% 0; z-index: 55; display: flex; align-items: center; gap: 12px; max-width: min(720px, 92vw); padding: 10px 12px 10px 16px; border-radius: var(--r3); background: var(--raised); border: 1px solid var(--danger); box-shadow: 0 12px 40px oklch(0 0 0 / 0.35); }
</style>
