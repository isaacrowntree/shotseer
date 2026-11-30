<script lang="ts">
  // Getting the library onto the home screen (Rampset's install card): each browser is told the
  // one way it can, it never nags (gone once dismissed), and the installed app never shows it.
  import { dismissInstall, promptInstall, pwa } from "./pwa.svelte";
</script>

{#if pwa.install}
  <section class="install" aria-labelledby="install-title">
    <h2 id="install-title">Add Siftshot to your Home Screen</h2>
    {#if pwa.install === "prompt"}
      <p>It opens full screen, like an app.</p>
      <button class="primary" onclick={promptInstall}>Install</button>
    {:else if pwa.install === "ios"}
      <p>Tap <strong>Share</strong> <span aria-hidden="true">(the square with an arrow)</span>, then <strong>Add to Home Screen</strong>. It opens full screen, like an app. If it asks for a pairing code the first time, show a new one in Siftshot › Settings › Phone on the computer.</p>
    {:else}
      <p>This app's built-in browser can't add it. Open this page in {pwa.install === "in-app-ios" ? "Safari" : "Chrome"} first.</p>
    {/if}
    <button class="ghost" onclick={dismissInstall}>Not now</button>
  </section>
{/if}

<style>
  .install { margin: 8px 12px; padding: 12px 14px; border: 1px solid var(--stage-line); border-radius: var(--r3); background: var(--stage-raised); display: grid; gap: 8px; }
  h2 { margin: 0; font-size: var(--step-1); }
  p { margin: 0; color: var(--stage-muted); font-size: var(--step-0); }
  .ghost { background: transparent; border-color: transparent; justify-self: start; padding: 0 4px; }
</style>
