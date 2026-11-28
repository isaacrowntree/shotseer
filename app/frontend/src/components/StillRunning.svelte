<script lang="ts">
  // stream ONBOARD (J1-07): the window's first close. Closing leaves Siftshot running to notice cards;
  // say so once, with where its icon is, and let the user hide the window or quit. Not asked again.
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { platform } from "../lib/format";
  let dlg: HTMLDialogElement;
  $effect(() => { dlg.showModal(); });
  function answer(quit: boolean) {
    dlg.close();
    app.stillRunning = null;
    commands.firstCloseAnswer(quit).catch(() => {});
  }
</script>

<dialog id="still-running" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); answer(false); }}>
  <header>
    <h1>Siftshot keeps running</h1>
    <p>{app.stillRunning}</p>
  </header>
  <footer>
    <button class="btn" type="button" id="still-quit" onclick={() => answer(true)}>Quit Siftshot</button>
    <button class="btn primary" type="button" id="still-hide" onclick={() => answer(false)}>Close the window</button>
  </footer>
  <p class="hint">{platform === "mac" ? "Quit any time with ⌘Q or from the menu bar icon." : "Quit any time from the icon's menu or File › Quit Siftshot."} This is only asked once.</p>
</dialog>

<style>
  .sheet { width: min(470px, calc(100vw - 32px)); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  p { margin: 0; color: var(--muted); }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 8px; }
  .hint { padding: 0 24px 16px; font-size: var(--step--1); }
</style>
