<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  // Main library ⇄ travel machine. One computer holds the library; travel computers import while
  // away and hand everything over on the home network. Freeing the travel copies is the user's call.
  import { app } from "../lib/state.svelte";
  import { fmtN } from "../lib/format";
  import type { Keep, Role } from "../lib/types";

  const st = $derived(app.sync.status);
  const sy = $derived(app.sync);
  let name = $state("");
  let codes = $state<Record<string, string>>({});
  let manual = $state("");
  let keep = $state<Keep>("free");
  // The field follows the name this computer has (first load, or a change saved), never what's typed.
  let seeded: string | null = null;
  $effect(() => { const n = st?.name; if (n != null && n !== seeded) { seeded = n; name = n; } });
  const gb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.max(0, Math.round(b / 1e6))} MB`);
  const roles: { id: Role; title: string; text: string }[] = [
    { id: "standalone", title: "Just this computer", text: "No syncing." },
    { id: "main", title: "Main library", text: "Holds your library. Travel computers send their shots here on the home network." },
    { id: "travel", title: "Travel computer", text: "Imports while you're away, then hands everything to the main library when you're home." },
  ];
  // Arrow keys move between the three roles, like native radio buttons.
  function roleKey(e: KeyboardEvent, cur: Role) {
    const i = roles.findIndex((r) => r.id === cur);
    const d = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const next = roles[(i + d + roles.length) % roles.length];
    app.sync.setRole(next.id, name);
    queueMicrotask(() => (document.querySelector(`[data-role="${next.id}"]`) as HTMLElement | null)?.focus());
  }
  const pct = $derived(sy.progress && sy.progress.bytes_total ? (100 * sy.progress.bytes_done) / sy.progress.bytes_total : sy.progress && sy.progress.files_total ? (100 * sy.progress.files_done) / sy.progress.files_total : 0);
  $effect(() => perfMark("view:sync")); // perf trace (lib/perf.ts)
</script>

<div class="toolbar"><h1>Main library &amp; travel</h1>
  <span class="spacer"></span>
  <button class="btn" type="button" onclick={() => app.sync.refresh()} disabled={sy.loading}>{sy.loading ? "Looking…" : "Refresh"}</button>
</div>

<div class="page">
  {#if !st && sy.error && !sy.loading}
    <div class="empty" role="alert"><h2>Couldn't read the sync settings</h2><p>{sy.error}</p>
      <button class="btn" type="button" onclick={() => app.sync.refresh()}>Try again</button></div>
  {:else if !st}
    <div class="loading"><div class="spinner"></div>Looking around the network…</div>
  {:else}
    <section class="card">
      <h2>This computer</h2>
      <label class="name">Name on the network
        <input type="text" bind:value={name} maxlength="60" spellcheck="false" onchange={() => app.sync.setRole(st.role, name)} />
      </label>
      <div class="roles" role="radiogroup" aria-label="This computer's role" tabindex="-1" onkeydown={(e) => roleKey(e, st.role)}>
        {#each roles as r (r.id)}
          <button type="button" role="radio" class="role" aria-checked={st.role === r.id} tabindex={st.role === r.id ? 0 : -1}
            onclick={() => app.sync.setRole(r.id, name)} data-role={r.id}>
            <b>{r.title}</b><span>{r.text}</span>
          </button>
        {/each}
      </div>
    </section>

    {#if st.role === "main"}
      <section class="card">
        <h2>Travel computers</h2>
        {#if st.peers.length}
          <ul class="peers">{#each st.peers as [n] (n)}<li>{n}</li>{/each}</ul>
        {:else}
          <p class="muted">None paired yet.</p>
        {/if}
        {#if sy.code}
          <div class="code" aria-live="polite"><span class="mono">{sy.code.slice(0, 3)} {sy.code.slice(3)}</span>
            <p>On the travel computer, open Sync, choose <b>Travel computer</b>, and type this code. It works for 10 minutes.</p></div>
        {:else}
          <button class="btn primary" type="button" onclick={() => app.sync.showPairCode()}>Pair a travel computer</button>
        {/if}
        <p class="hint">Shots arrive into this computer's library folders, checked byte for byte. Siftshot needs to be running here (it waits in the {navigator.userAgent.includes("Mac") ? "menu bar" : "tray"}).</p>
      </section>
    {:else if st.role === "travel"}
      {#if !st.peers.length}
        <section class="card">
          <h2>Pair with your main library</h2>
          {#if st.found.length}
            {#each st.found as f (f.id)}
              <div class="found">
                <span><b>{f.name}</b> <span class="muted mono">{f.addr}</span></span>
                <input type="text" inputmode="numeric" placeholder="6-digit code" maxlength="7" bind:value={codes[f.id]} />
                <button class="btn primary" type="button" disabled={(codes[f.id] ?? "").replace(/\D/g, "").length !== 6}
                  onclick={() => app.sync.pairWith(f.addr, (codes[f.id] ?? "").replace(/\D/g, ""))}>Pair</button>
              </div>
            {/each}
            <p class="hint">On the main library, open Sync and choose <b>Pair a travel computer</b> to get the code.</p>
          {:else}
            <p class="muted">No main library found on this network. Make sure Siftshot is running on it and it's set as the main library, then Refresh.</p>
          {/if}
          <details><summary>Enter its address instead</summary>
            <div class="found"><input type="text" placeholder="192.168.1.20" bind:value={manual} />
              <input type="text" inputmode="numeric" placeholder="6-digit code" maxlength="7" bind:value={codes["manual"]} />
              <button class="btn" type="button" onclick={() => app.sync.pairWith(manual.includes(":") ? manual : `${manual}:47821`, (codes["manual"] ?? "").replace(/\D/g, ""))}>Pair</button></div>
          </details>
        </section>
      {:else}
        {@const main = st.peers[0][0]}
        <section class="card">
          <h2>Send to {main}</h2>
          <p class="muted">{st.found.some((f) => f.name === main) ? `${main} is on this network.` : `${main} isn't on this network right now. Siftshot will tell you when it is.`}</p>
          {#if sy.progress}
            <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(pct)}><i style:width={`${pct}%`}></i></div>
            <p class="what mono">{fmtN(sy.progress.files_done)} / {fmtN(sy.progress.files_total)} · {gb(sy.progress.bytes_done)} of {gb(sy.progress.bytes_total)} · {sy.progress.current}</p>
            <button class="btn" type="button" onclick={() => api_cancel()}>Stop</button>
          {:else}
            <button class="btn primary" type="button" id="sync-send" disabled={sy.pushing} onclick={() => app.sync.push()}>Send new shots</button>
          {/if}
          {#if sy.error}<p class="err" role="alert">{sy.error}</p>{/if}
          {#if sy.done && !sy.done.error}
            <div class="done" role="status">
              <p><b>{sy.done.main}</b> now has all {fmtN(sy.done.files)} of this computer's files{sy.done.sent ? `: ${fmtN(sy.done.sent)} sent (${gb(sy.done.bytes_sent)})` : ", nothing new to send"}. Every one is checked byte for byte.</p>
              {#if sy.done.failed.length}<p class="err">{sy.done.failed.length} failed and stay here: {sy.done.failed.slice(0, 3).map((f) => f[0]).join(", ")}{sy.done.failed.length > 3 ? "…" : ""}</p>{/if}
              {#if sy.freed}
                <p class="ok">Freed {gb(sy.freed[1])} ({fmtN(sy.freed[0])} files). They're safe in {sy.done.main}.</p>
              {:else if sy.keptAll}
                <p class="ok">Kept everything on this computer too.</p>
              {:else if sy.done.freeable}
                <fieldset>
                  <legend>The copies on this computer</legend>
                  <label><input type="radio" bind:group={keep} value="free" /> Free {gb(sy.done.freeable)} <span class="muted">(recommended: they're in {sy.done.main} now)</span></label>
                  <label><input type="radio" bind:group={keep} value="recent" /> Keep the last {st.keep_days} days, free the rest</label>
                  <label><input type="radio" bind:group={keep} value="all" /> Keep everything</label>
                </fieldset>
                {#if sy.confirmFree}
                  <div class="confirm" role="alertdialog" aria-label="Free space">
                    <p>Delete {keep === "free" ? "these" : "the older"} files from this computer? {sy.done.main} keeps its copies, and each file is checked there again right before it's deleted here.</p>
                    <span><button class="btn danger" type="button" id="sync-free-go" disabled={sy.freeing} onclick={() => app.sync.free(keep)}>{sy.freeing ? "Deleting…" : "Delete"} {keep === "free" ? fmtN(sy.done.files) : "older"} files</button>
                    <button class="btn" type="button" disabled={sy.freeing} onclick={() => (sy.confirmFree = false)}>Cancel</button></span>
                  </div>
                {:else}
                  <button class="btn primary" type="button" id="sync-free" disabled={sy.freeing} onclick={() => (keep === "all" ? app.sync.free(keep) : (sy.confirmFree = true))}>{keep === "all" ? "Done" : "Free space…"}</button>
                {/if}
              {/if}
            </div>
          {/if}
        </section>
      {/if}
    {/if}
  {/if}
</div>

<script lang="ts" module>
  import { commands } from "../lib/bindings";
  function api_cancel() { commands.syncCancel(); }
</script>

<style>
  .page { padding: 8px 24px 48px; display: grid; gap: 16px; max-width: 760px; }
  .card { display: grid; gap: 12px; padding: 16px 18px; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .name { display: grid; gap: 5px; color: var(--muted); font-size: var(--step--1); max-width: 22rem; }
  .name input, .found input { padding: 6px 9px; border-radius: 6px; border: 1px solid var(--line); background: var(--well); color: var(--fg); font-size: var(--step-0); }
  .roles { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; }
  .role { display: grid; gap: 4px; text-align: left; padding: 12px; border-radius: 10px; border: 1.5px solid var(--line); background: var(--well); color: var(--fg); cursor: default; }
  .role span { color: var(--muted); font-size: var(--step--1); }
  .role[aria-checked="true"] { border-color: var(--accent); background: var(--accent-soft); }
  .peers { margin: 0; padding-left: 18px; }
  .code { display: grid; gap: 6px; padding: 14px; border-radius: 10px; background: var(--well); }
  .code .mono { font: 600 2.2rem/1 var(--font-mono); letter-spacing: 0.08em; color: var(--accent); }
  .code p { margin: 0; color: var(--muted); }
  .found { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .found > span { flex: 1 1 14rem; min-width: 0; }
  .found input { width: 9rem; }
  .muted, .hint { color: var(--muted); margin: 0; }
  .hint { font-size: var(--step--1); }
  .mono { font-family: var(--font-mono); }
  .bar { height: 8px; border-radius: 99px; background: var(--well); overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--accent); transition: width 0.2s; }
  .what { margin: 0; color: var(--muted); font-size: var(--step--1); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .done { display: grid; gap: 10px; padding-top: 6px; border-top: 1px solid var(--line); }
  .done p { margin: 0; }
  fieldset { display: grid; gap: 6px; border: 0; padding: 0; margin: 0; }
  legend { font-weight: 600; margin-bottom: 4px; }
  .err { color: var(--danger, oklch(0.65 0.2 25)); margin: 0; }
  .ok { color: var(--accent); }
  details summary { color: var(--muted); cursor: default; }
  .btn { justify-self: start; }
  .btn.danger { background: var(--danger, oklch(0.6 0.2 25)); border-color: transparent; color: white; }
  .confirm { display: grid; gap: 8px; padding: 12px; border-radius: 10px; background: var(--well); }
  .confirm p { margin: 0; }
  .confirm span { display: flex; gap: 8px; }
  .empty { display: grid; gap: 8px; justify-items: start; }
  @media (max-width: 760px) { .roles { grid-template-columns: 1fr; } }
</style>
