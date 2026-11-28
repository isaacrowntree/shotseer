<script lang="ts">
  // stream ONBOARD (J12-05): Siftshot couldn't start. The whole window says so, what to do, then the
  // raw detail (D10); Try again, Show logs and Report a problem work without the rest of the app.
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  let trying = $state(false);
  async function retry() {
    trying = true;
    await app.boot().catch(() => {});
    trying = false;
  }
</script>

<div class="boot-error" id="boot-error" role="alert">
  <div class="card">
    <h1>Siftshot couldn't start</h1>
    <p>Something stopped it from reading its settings or your folders. A drive that's still waking up is the usual cause.</p>
    <p class="todo">Try again in a moment. If it keeps happening, report it: the report shows you everything it includes before anything is sent.</p>
    <div class="acts">
      <button class="btn primary" type="button" id="boot-retry" onclick={retry} disabled={trying}>{trying ? "Trying…" : "Try again"}</button>
      <button class="btn" type="button" onclick={() => commands.showLogs().catch(() => {})}>Show logs</button>
      <button class="btn" type="button" id="boot-report" onclick={() => (app.reportOpen = true)}>Report a problem…</button>
    </div>
    <details><summary>Details</summary><code>{app.bootError}</code></details>
  </div>
</div>

<style>
  .boot-error { position: fixed; inset: 0; z-index: 50; display: grid; place-items: center; background: var(--bg); padding: 24px; }
  .card { max-width: 560px; display: grid; gap: 12px; }
  h1 { margin: 0; font: 600 var(--step-3)/1.2 var(--font-display); }
  p { margin: 0; }
  .todo { color: var(--muted); }
  .acts { display: flex; gap: 10px; flex-wrap: wrap; }
  code { display: block; white-space: pre-wrap; color: var(--muted); font-size: var(--step--1); user-select: text; }
</style>
