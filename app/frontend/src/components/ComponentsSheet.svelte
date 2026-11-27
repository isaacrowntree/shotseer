<script lang="ts">
  // Downloadable parts (like SVP's installer): ffmpeg, the AI runtime (CUDA on NVIDIA) and the AI model,
  // fetched at their latest versions. Opens on first run when something's missing, and from Settings.
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";

  let dlg: HTMLDialogElement;
  $effect(() => { dlg.showModal(); });
  const c = $derived(app.comp);
  const todo = $derived((c.rows ?? []).filter((r) => r.action === "install" || r.action === "update"));
  const bytes = $derived(todo.reduce((a, r) => a + r.size, 0));
  const gb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(b / 1e6))} MB`);
  const label: Record<string, string> = { ok: "Up to date", install: "Not installed", update: "Update available", system: "Already on this PC", error: "Unavailable" };
  function close() { if (!c.installing) { dlg.close(); app.comp.open = false; } }
</script>

<dialog id="components" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); close(); }}>
  <header>
    <h1>Updates</h1>
    <p>Siftshot keeps itself and what it needs at the latest versions: ffmpeg for video previews, and the AI behind search, tags and your taste model, set up for your graphics card. It checks once a day and asks before installing anything.</p>
  </header>
  <div class="body">
    {#if c.checking && !c.rows}
      <div class="loading"><div class="spinner"></div>Checking for the latest versions…</div>
    {/if}
    {#if c.app}
      {@const a = c.app}
      <section class="row" data-component="app">
        <div class="head">
          <h2>Siftshot</h2>
          <span class="state {a.available ? 'update' : 'ok'}">{a.self_built ? "Built from source" : a.pending ? "Restart to finish updating" : a.available ? "Update available" : a.installed ? "Up to date" : "Development build"}</span>
        </div>
        <dl>
          <dt>Installed</dt><dd class="mono">{a.current}</dd>
          {#if a.available}<dt>Latest</dt><dd class="mono">{a.available}</dd>{/if}
          {#if a.self_built}<dt></dt><dd class="note" id="self-built">Built from source: update with <code>git pull &amp;&amp; ./build-mac.sh</code>.</dd>
          {:else if !a.installed}<dt></dt><dd class="note">Not installed by the Siftshot installer, so it can't update itself.</dd>{/if}
        </dl>
        {#if c.appProgress !== null}
          <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={c.appProgress}><span style:width={`${c.appProgress}%`}></span></div>
          <span class="what">{c.appProgress < 100 ? `Downloading… ${c.appProgress}%` : "Restarting into the new version…"}</span>
        {:else if a.available}
          <button class="btn primary small" type="button" id="app-update" onclick={() => app.comp.updateApp()} disabled={c.installing}>Update and restart</button>
        {/if}
      </section>
    {/if}
    {#each c.rows ?? [] as r (r.id)}
      {@const pr = c.progress[r.id]}
      <section class="row" data-component={r.id}>
        <div class="head">
          <h2>{r.title}</h2>
          <span class="state {r.action}">{label[r.action]}</span>
        </div>
        <p class="purpose">{r.purpose}</p>
        <dl>
          {#if r.installed}<dt>Installed</dt><dd class="mono">{r.installed}</dd>{/if}
          {#if r.latest && r.latest !== r.installed}<dt>Latest</dt><dd class="mono">{r.latest}{r.size && (r.action === "install" || r.action === "update") ? ` · ${gb(r.size)}` : ""}</dd>{/if}
          {#if r.note}<dt></dt><dd class="note">{r.note}</dd>{/if}
        </dl>
        {#if pr && c.installing}
          <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax={pr.total} aria-valuenow={pr.got}><span style:width={`${Math.min(100, (100 * pr.got) / Math.max(1, pr.total))}%`}></span></div>
          <span class="what">{pr.what || `${gb(pr.got)} of ${gb(pr.total)}`}</span>
        {/if}
      </section>
    {/each}
    {#if c.error}<p class="err" role="alert">{c.error}</p>{/if}
    {#if c.done && !c.restart}<p class="ok" role="status">Everything is installed and up to date.</p>{/if}
    {#if c.restart}<p class="ok" role="status">Installed. Restart Siftshot to switch to the new AI runtime.</p>{/if}
  </div>
  <footer>
    <button class="btn" type="button" onclick={close} disabled={c.installing}>{todo.length && !c.done ? "Later" : "Close"}</button>
    {#if c.restart}
      <button class="btn primary" type="button" onclick={() => commands.restartApp().catch((e) => app.showToast(String(e), true))}>Restart Siftshot</button>
    {:else if todo.length}
      <button class="btn primary" type="button" id="components-install" onclick={() => app.comp.install()} disabled={c.installing || c.checking}>
        {c.installing ? "Installing…" : `${todo.some((r) => r.action === "install") ? "Install" : "Update"} (${gb(bytes)})`}
      </button>
    {/if}
  </footer>
</dialog>

<style>
  .sheet { width: min(620px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { display: grid; grid-template-rows: auto 1fr auto; }
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  header p { margin: 0; color: var(--muted); max-width: 62ch; }
  .body { overflow: auto; padding: 10px 24px 14px; display: grid; gap: 14px; }
  .row { display: grid; gap: 4px; padding: 12px 14px; border: 1px solid var(--line); border-radius: 10px; background: var(--well); }
  .head { display: flex; align-items: baseline; gap: 10px; }
  h2 { margin: 0; font: 600 var(--step-0) var(--font-display); }
  .state { margin-left: auto; font-size: var(--step--1); color: var(--muted); }
  .state.install, .state.update { color: var(--accent); font-weight: 600; }
  .state.error { color: var(--danger, oklch(0.65 0.2 25)); }
  .purpose { margin: 0; color: var(--muted); }
  dl { margin: 4px 0 0; display: grid; grid-template-columns: auto 1fr; gap: 2px 12px; font-size: var(--step--1); }
  dt { color: var(--faint); }
  dd { margin: 0; min-width: 0; overflow-wrap: anywhere; }
  .mono { font-family: var(--font-mono); }
  .note { color: var(--muted); }
  .bar { height: 6px; border-radius: 99px; background: var(--line); overflow: hidden; margin-top: 6px; }
  .bar span { display: block; height: 100%; background: var(--accent); transition: width 0.2s; }
  .small { justify-self: start; margin-top: 6px; }
  .what { font-size: var(--step--1); color: var(--muted); font-variant-numeric: tabular-nums; }
  .err { color: var(--danger, oklch(0.65 0.2 25)); margin: 0; }
  .ok { color: var(--accent); margin: 0; }
  .loading { display: flex; gap: 10px; align-items: center; color: var(--muted); }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
</style>
