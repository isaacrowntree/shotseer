<script lang="ts">
  // Updates & components (one name everywhere): Shotseer itself and its optional downloads (ffmpeg,
  // the AI runtime and model, face models, lens profiles), fetched at their latest versions.
  // stream ONBOARD (J12-01/03/11/14/17): closable while installing (progress carries on in the sidebar),
  // Cancel, Try again, plain sentences with the raw detail behind "Details", Reinstall / Remove per row.
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { commands } from "../lib/bindings";
  import { os } from "../lib/format";
  import type { ComponentStatus } from "../lib/types";

  let dlg: HTMLDialogElement;
  $effect(() => { dlg.showModal(); });
  const c = $derived(app.comp);
  const todo = $derived((c.rows ?? []).filter((r) => r.action === "install" || r.action === "update"));
  const bytes = $derived(todo.reduce((a, r) => a + r.size, 0));
  const failed = $derived((c.rows ?? []).filter((r) => r.problem));
  // Every failed check is the network: one sentence for all of them instead of one per row.
  const offline = $derived(failed.length > 0 && failed.every((r) => r.problem?.kind === "offline"));
  const gb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(b / 1e6))} MB`);
  const here = os.thisComputer;
  const label: Record<string, string> = { ok: "Up to date", install: "Not installed", update: "Update available", system: `Already on ${here}`, error: "Unavailable" };
  const appLabel: Record<string, string> = {
    "self-built": "Built from source", pending: "Restart to finish updating", available: "Update available", "up-to-date": "Up to date",
    "check-failed": "Couldn't check", "not-installed": "Can't update itself", dev: "Development build",
  };
  /** Closing never stops an install: it carries on, shown at the foot of the sidebar. */
  function close() {
    if (!c.installing && todo.length && !c.done) c.later();
    dlg.close();
    app.comp.open = false;
  }
  const problemOf = (r: ComponentStatus) => c.problems.find((p) => p.id === r.id)?.problem ?? r.problem;
  const removable = (r: ComponentStatus) => !r.built_in && !!r.installed && r.action !== "system";
</script>

<dialog id="components" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); close(); }}>
  <header>
    <h1>Updates & components</h1>
    <p>Shotseer and the optional parts it downloads, each at its latest version: ffmpeg for video, the AI behind search, tags and your taste, face checks and lens profiles. It checks once a day and never installs anything without asking.</p>
  </header>
  <div class="body">
    {#if c.checking && !c.rows}
      <div class="loading"><div class="spinner"></div>Checking for the latest versions…</div>
    {/if}
    {#if offline}
      <div class="banner" role="status" id="components-offline">
        <b>You're offline, or the download sites can't be reached.</b> Shotseer works without these: import, culling, stars and Lightroom sidecars all do. Connect, then Try again.
      </div>
    {/if}
    {#if c.app}
      {@const a = c.app}
      <section class="row" data-component="app">
        <div class="head">
          <h2>Shotseer</h2>
          <span class="state" class:update={a.status === "available" || a.status === "pending"} class:error={a.status === "check-failed"} id="app-status">{appLabel[a.status] ?? a.status}</span>
        </div>
        <dl>
          <dt>Installed</dt><dd class="mono">{a.current}</dd>
          {#if a.available}<dt>Latest</dt><dd class="mono">{a.available}</dd>{/if}
          {#if a.self_built}<dt></dt><dd class="note" id="self-built">Built from source: update with <code>git pull &amp;&amp; ./build-mac.sh</code>.</dd>
          {:else if a.note && a.status !== "available"}<dt></dt><dd class="note" id="app-note">{a.note}</dd>{/if}
          {#if a.error}<dt></dt><dd><details><summary>Details</summary><code class="raw">{a.error}</code></details></dd>{/if}
        </dl>
        {#if c.appProgress !== null}
          <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={c.appProgress}><span style:--f={(c.appProgress / 100).toFixed(3)}></span></div>
          <span class="what">{c.appProgress < 100 ? `Downloading… ${c.appProgress}%` : "Restarting into the new version…"}</span>
        {:else if a.status === "available"}
          <button class="btn primary small" type="button" id="app-update" onclick={() => app.comp.updateApp()} disabled={c.installing}>Update and restart</button>
        {:else if a.status === "pending"}
          <button class="btn primary small" type="button" onclick={() => commands.restartApp().catch((e) => say.fail("restart Shotseer", e))}>Restart now</button>
        {/if}
      </section>
    {/if}
    {#each c.rows ?? [] as r (r.id)}
      {@const pr = c.progress[r.id]}
      {@const p = problemOf(r)}
      <section class="row" data-component={r.id}>
        <div class="head">
          <h2>{r.title}</h2>
          <span class="state {r.action}">{r.built_in ? "Built in" : label[r.action]}</span>
        </div>
        <p class="purpose">{r.purpose}</p>
        {#if !r.installed && !r.built_in}<p class="without">{r.without}</p>{/if}
        <dl>
          {#if r.installed && !r.built_in}<dt>Installed</dt><dd class="mono">{r.installed}</dd>{/if}
          {#if r.latest && r.latest !== r.installed}<dt>Latest</dt><dd class="mono">{r.latest}{r.size && (r.action === "install" || r.action === "update") ? ` · ${gb(r.size)}` : ""}</dd>{/if}
          {#if p && !offline}<dt></dt><dd class="note problem" data-kind={p.kind}>{p.sentence} {p.todo}</dd>
          {:else if r.note && !p}<dt></dt><dd class="note">{r.note}</dd>{/if}
          {#if p}<dt></dt><dd><details><summary>Details</summary><code class="raw">{p.detail}</code></details></dd>{/if}
        </dl>
        {#if pr && c.installing}
          <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax={pr.total} aria-valuenow={pr.got}><span style:--f={Math.min(1, pr.got / Math.max(1, pr.total)).toFixed(3)}></span></div>
          <span class="what">{pr.what || `${gb(pr.got)} of ${gb(pr.total)}`}</span>
        {:else if !c.installing && !r.built_in}
          <div class="acts">
            {#if r.action === "install" || r.action === "update"}
              <button class="btn small" type="button" data-act="install" onclick={() => c.install([r.id])}>{r.action === "update" ? "Update" : "Install"} ({gb(r.size)})</button>
            {:else if r.installed && r.latest && r.action === "ok"}
              <button class="btn small ghost" type="button" data-act="reinstall" title="Download it again (a damaged file)" onclick={() => c.install([r.id])}>Reinstall</button>
            {/if}
            {#if removable(r)}
              <button class="btn small ghost" type="button" data-act="remove" onclick={() => c.remove(r)}>Remove</button>
              {#if r.folder}<button class="btn small ghost" type="button" data-act="show" onclick={() => commands.reveal(r.folder!).catch((e) => say.fail("show the folder", e))}>{os.reveal}</button>{/if}
            {/if}
          </div>
        {/if}
      </section>
    {/each}
    {#if c.cancelled}<p class="ok" role="status">Cancelled. Nothing changed: what was installed still works.</p>{/if}
    {#if c.error && !c.problems.length}<p class="err" role="alert">{c.error}</p>{/if}
    {#if c.done && !c.restart && !c.cancelled && !todo.length}<p class="ok" role="status">Everything is installed and up to date.</p>{/if}
    {#if c.restart}<p class="ok" role="status">Installed. Restart Shotseer to switch to the new version.</p>{/if}
    {#if c.installing}<p class="hint">You can close this and keep working: the download carries on, shown at the foot of the sidebar.</p>{/if}
  </div>
  <footer>
    {#if c.installing}
      <button class="btn" type="button" id="components-cancel" onclick={() => c.cancel()}>Cancel download</button>
    {:else if failed.length || c.problems.length}
      <button class="btn" type="button" id="components-retry" onclick={() => c.check()} disabled={c.checking}>{c.checking ? "Checking…" : "Try again"}</button>
    {/if}
    <span class="spacer"></span>
    <button class="btn" type="button" id="components-close" onclick={close}>{todo.length && !c.done && !c.installing ? "Later" : "Close"}</button>
    {#if c.restart}
      <button class="btn primary" type="button" onclick={() => commands.restartApp().catch((e) => say.fail("restart Shotseer", e))}>Restart Shotseer</button>
    {:else if todo.length && !c.installing}
      <button class="btn primary" type="button" id="components-install" onclick={() => app.comp.install()} disabled={c.checking}>
        {`${todo.some((r) => r.action === "install") ? "Install all" : "Update all"} (${gb(bytes)})`}
      </button>
    {/if}
  </footer>
</dialog>

<style>
  .sheet { width: min(620px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; } /* stream F: one scroller, the body */
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  header p { margin: 0; color: var(--muted); max-width: 62ch; }
  .body { overflow: auto; padding: 10px 24px 14px; display: grid; gap: 14px; }
  .banner { padding: 10px 14px; border-radius: var(--r3); background: var(--raised); border: 1px solid var(--line); }
  .row { display: grid; gap: 4px; padding: 12px 14px; border: 1px solid var(--line); border-radius: var(--r3); background: var(--well); }
  .head { display: flex; align-items: baseline; gap: 10px; }
  h2 { margin: 0; font: 600 var(--step-0) var(--font-display); }
  .state { margin-left: auto; font-size: var(--step--1); color: var(--muted); }
  /* Quiet when nothing's to do ("Up to date", class ok); a row with something to do is told by weight, not violet. */
  .state.ok { color: var(--muted); }
  .state.install, .state.update { color: var(--fg); font-weight: 600; }
  .state.error { color: var(--danger); }
  .purpose, .without { margin: 0; color: var(--muted); }
  .without { font-size: var(--step--1); }
  dl { margin: 4px 0 0; display: grid; grid-template-columns: auto 1fr; gap: 2px 12px; font-size: var(--step--1); }
  dt { color: var(--faint); }
  dd { margin: 0; min-width: 0; overflow-wrap: anywhere; }
  .mono { font-family: var(--font-mono); }
  .note { color: var(--muted); }
  .problem { color: var(--fg); }
  .raw { display: block; white-space: pre-wrap; font-size: var(--step--1); color: var(--muted); user-select: text; }
  summary { cursor: default; color: var(--muted); }
  .bar { height: 6px; border-radius: 99px; background: var(--line); overflow: hidden; margin-top: 6px; }
  .bar span { display: block; height: 100%; background: var(--fg); transform: scaleX(var(--f, 0)); transform-origin: left; transition: transform var(--t-glide) linear; }
  .small { justify-self: start; margin-top: 6px; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; }
  .what { font-size: var(--step--1); color: var(--muted); font-variant-numeric: tabular-nums; }
  .err { color: var(--danger); margin: 0; white-space: pre-line; }
  p.ok { color: var(--ok); margin: 0; }
  .hint { color: var(--muted); margin: 0; font-size: var(--step--1); }
  .loading { display: flex; gap: 10px; align-items: center; color: var(--muted); }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
  .spacer { flex: 1; }
</style>
