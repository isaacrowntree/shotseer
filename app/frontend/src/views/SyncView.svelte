<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  // Main library ⇄ travel machine. One computer holds the library; travel computers import while
  // away and hand everything over on the home network. Freeing the travel copies is the user's call.
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { fmtN } from "../lib/format";
  import type { Keep, Role } from "../lib/types";

  const st = $derived(app.sync.status);
  const sy = $derived(app.sync);
  let name = $state("");
  let codes = $state<Record<string, string>>({});
  let manual = $state("");
  let keep = $state<Keep>("free");
  // The choice made last time (saved with each free) is where it starts.
  let keepSeeded = false;
  $effect(() => { const k = st?.keep; if (k && !keepSeeded) { keepSeeded = true; keep = k; } });
  const isMac = navigator.userAgent.includes("Mac");
  const mmss = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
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

    <!-- SAFE-DATA hunk: main library and travel computer cards (G owns the view's polish later). -->
    {#if st.role === "main"}
      <section class="card" id="sync-main">
        <h2>Travel computers</h2>
        <ul class="folders">
          {#each st.folders as f (f.stream)}
            <li class:missing={!f.present}><span class="cap">{f.stream === "photos" ? "Photos" : "Videos"}</span> <span class="mono">{f.path}</span>
              {f.present ? "" : ` · not plugged in: travel computers' ${f.stream} wait until it is`}</li>
          {/each}
        </ul>
        {#if sy.receiving}
          <p class="ok" role="status" id="sync-receiving">Receiving from {sy.receiving.from}… {fmtN(sy.receiving.files)} files so far. Keep this computer on and Shotseer open.</p>
        {/if}
        {#if st.peers.length}
          <ul class="peers">{#each st.peers as p (p.id)}<li><span>{p.name}</span>
            <button class="btn ghost small" type="button" onclick={() => app.sync.forget(p.id, p.name)}>Remove</button></li>{/each}</ul>
          <p class="hint">Removing a travel computer revokes its pairing: it can't send here again until it pairs anew.</p>
        {:else}
          <p class="muted">None paired yet.</p>
        {/if}
        {#if sy.code && sy.codeLeft > 0}
          <div class="code" aria-live="polite"><span class="mono">{sy.code.slice(0, 3)} {sy.code.slice(3)}</span>
            <p>On the travel computer, open Shotseer, choose <b>Main library &amp; travel</b> in the sidebar, then <b>Travel computer</b>, and type this code. It works for another <span class="mono" id="pair-left">{mmss(sy.codeLeft)}</span>.</p></div>
        {:else if sy.code}
          <div class="code"><p>Code expired (ten minutes, or five tries).</p>
            <button class="btn primary" type="button" onclick={() => app.sync.showPairCode()}>New code</button></div>
        {:else}
          <button class="btn primary" type="button" onclick={() => app.sync.showPairCode()}>Pair a travel computer</button>
        {/if}
        {#if st.addresses.length}<p class="hint">Reachable at <span class="mono">{st.addresses.join(", ")}</span> (type this on a travel computer if it can't find this one).</p>{/if}
        <p class="hint">Shots arrive into this computer's library folders, checked byte for byte, and are copied to its backup drive if one is set. Keep this computer on with Shotseer running (it waits in the {isMac ? "menu bar" : "tray"}); it stays awake while receiving.</p>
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
            <p class="hint">On the main library's computer, choose <b>Main library &amp; travel</b> in Shotseer's sidebar, then <b>Pair a travel computer</b>, to get the code.</p>
          {:else}
            {@render checklist("No main library found on this network.")}
          {/if}
          {@render manualAddress()}
        </section>
      {:else}
        {@const main = st.peers[0]}
        {@const here = st.found.some((f) => f.id === main.id)}
        <section class="card" id="sync-travel">
          <div class="row"><h2>Send to {main.name}</h2><span class="spacer"></span>
            <button class="btn ghost small" type="button" disabled={sy.pushing} onclick={() => app.sync.forget(main.id, main.name)}>Forget {main.name}</button></div>
          <p class="muted" id="sync-pending">{st.pending_files ? `${fmtN(st.pending_files)} files · ${gb(st.pending_bytes)} not yet on ${main.name}.` : `Everything here is on ${main.name}.`}</p>
          {#if !here && !sy.progress}{@render checklist(`${main.name} isn't showing on this network right now. Shotseer checks every few minutes and tells you when it is.`)}{/if}
          {#if sy.progress}
            <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(pct)}><i style:--f={(pct / 100).toFixed(3)}></i></div>
            <p class="what mono">{fmtN(sy.progress.files_done)} / {fmtN(sy.progress.files_total)} · {gb(sy.progress.bytes_done)} of {gb(sy.progress.bytes_total)}{sy.eta() ? ` · ${sy.eta()}` : ""} · {sy.progress.current}</p>
            <p class="hint">Keep this computer plugged in{isMac ? " with its lid open" : ""}; Shotseer keeps it awake while sending. A cable is faster than Wi-Fi.</p>
            <button class="btn" type="button" onclick={() => api_cancel()}>Stop</button>
          {:else}
            <button class="btn primary" type="button" id="sync-send" disabled={sy.pushing} onclick={() => app.sync.push()}>{sy.done && !sy.done.complete && !sy.done.error ? "Send the rest" : "Send new shots"}</button>
          {/if}
          {#if sy.error}<p class="err" role="alert">{sy.error}</p>{/if}
          {#if sy.done && !sy.done.error}
            {@const d = sy.done}
            <div class="done" role="status" id="sync-done">
              {#if d.complete}
                <p><b>{d.main}</b> now has all {fmtN(d.files)} of this computer's files{d.sent ? `: ${fmtN(d.sent)} sent (${gb(d.bytes_sent)})` : ", nothing new to send"}. Every one is checked byte for byte.</p>
              {:else if d.stopped}
                <p><b>Stopped: {fmtN(d.files)} of {fmtN(d.total)} are on {d.main}.</b> {fmtN(d.remaining + d.failed.length)} still to send. {d.stopped}</p>
              {:else}
                <p><b>{fmtN(d.files)} of {fmtN(d.total)} are on {d.main}</b>{d.sent ? ` (${fmtN(d.sent)} sent, ${gb(d.bytes_sent)})` : ""}. The rest stay here.</p>
              {/if}
              {#if d.failed.length}
                <!-- stream G (J8-16): the reason up front, then Try again and the full list to copy. -->
                <details class="err" id="sync-failed"><summary>{fmtN(d.failed.length)} didn't go and stay here{d.failed[0] ? ` (${d.failed[0][1]}${d.failed.length > 1 ? ", …" : ""})` : ""}</summary>
                  <ul class="mono">{#each d.failed.slice(0, 200) as [f, why] (f)}<li>{f}: {why}</li>{/each}</ul>
                  <div class="btns"><button class="btn" type="button" disabled={sy.pushing} onclick={() => app.sync.push()}>Try again</button>
                    <button class="btn ghost" type="button" onclick={() => navigator.clipboard.writeText(d.failed.map(([f, why]) => `${f}\t${why}`).join("\n")).then(() => say.note(`Copied the list of ${d.failed.length}`)).catch((e) => say.fail("copy the list", e))}>Copy list</button></div></details>
              {/if}
              {#if d.kept_main}<p class="muted">{fmtN(d.kept_main)} marks were changed more recently on {d.main}; kept {d.main}'s.</p>{/if}
              {#if sy.freed}
                <p class="ok">Freed {gb(sy.freed.bytes)} ({fmtN(sy.freed.files)} files). They're safe on {d.main}.</p>
                {#if sy.freed.changed_here}<p class="muted">{fmtN(sy.freed.changed_here)} kept here: changed since they were sent (flags, keywords, edits or the file). Send again, then free.</p>{/if}
                {#if sy.freed.not_on_main}<p class="muted">{fmtN(sy.freed.not_on_main)} kept here: {d.main} couldn't confirm it has them right now.</p>{/if}
              {:else if sy.keptAll}
                <p class="ok">Kept everything on this computer too.</p>
              {:else if d.freeable}
                <fieldset>
                  <legend>The copies on this computer {d.complete ? "" : `(only the ${fmtN(d.files)} already on ${d.main})`}</legend>
                  <label><input type="radio" bind:group={keep} value="free" /> Free {gb(d.freeable)} <span class="muted">(they're on {d.main} now)</span></label>
                  <label><input type="radio" bind:group={keep} value="recent" /> Keep the last
                    <input class="days" type="number" min="1" max="3650" value={st.keep_days} onchange={(e) => app.sync.setKeepDays(+(e.currentTarget as HTMLInputElement).value)} />
                    days, free {gb(d.freeable_recent)}</label>
                  <label><input type="radio" bind:group={keep} value="all" /> Keep everything</label>
                </fieldset>
                {#if sy.confirmFree}
                  <div class="confirm" role="alertdialog" aria-label="Free space">
                    <p>Delete {keep === "free" ? "these" : "the older"} files from this computer ({gb(keep === "free" ? d.freeable : d.freeable_recent)})? They're deleted for good, not moved to the {isMac ? "Trash" : "Recycle Bin"}. {d.main} keeps its copies: each file, and its flags, keywords and edits, is checked there again right before it's deleted here. Anything changed since it was sent stays.</p>
                    <span><button class="btn danger" type="button" id="sync-free-go" disabled={sy.freeing} onclick={() => app.sync.free(keep)}>{sy.freeing ? "Deleting…" : "Delete"} {keep === "free" ? fmtN(d.files) : "older"} files</button>
                    <button class="btn" type="button" disabled={sy.freeing} onclick={() => (sy.confirmFree = false)}>Cancel</button></span>
                  </div>
                {:else}
                  <button class="btn primary" type="button" id="sync-free" disabled={sy.freeing} onclick={() => (keep === "all" ? app.sync.free(keep) : (sy.confirmFree = true))}>{keep === "all" ? "Done" : "Free space…"}</button>
                {/if}
              {/if}
            </div>
          {/if}
          {@render manualAddress()}
        </section>
      {/if}
    {/if}
  {/if}
</div>

{#snippet checklist(lead: string)}
  <div class="checklist" id="sync-checklist">
    <p>{lead} Check:</p>
    <ul>
      <li>Both computers are on the same Wi-Fi or network (not a guest network, which keeps devices apart).</li>
      <li>The main library is awake, with Shotseer running and set as <b>Main library</b>.</li>
      <li>Windows: the network is set to <b>Private</b>, and Shotseer is allowed in Windows Security › Firewall.</li>
      <li>Mac: System Settings › Privacy &amp; Security › Local Network › Shotseer is on.</li>
    </ul>
  </div>
{/snippet}

{#snippet manualAddress()}
  <details><summary>Enter its address instead</summary>
    <div class="found"><input type="text" placeholder="192.168.1.20" bind:value={manual} />
      <input type="text" inputmode="numeric" placeholder="6-digit code" maxlength="7" bind:value={codes["manual"]} />
      <button class="btn" type="button" disabled={!manual.trim() || (codes["manual"] ?? "").replace(/\D/g, "").length !== 6}
        onclick={() => app.sync.pairWith(manual.includes(":") ? manual.trim() : `${manual.trim()}:47821`, (codes["manual"] ?? "").replace(/\D/g, ""))}>Pair</button></div>
    <p class="hint">Use this on your home network or a VPN you trust: photos aren't encrypted on the way.</p>
  </details>
{/snippet}

<script lang="ts" module>
  import { commands } from "../lib/bindings";
  function api_cancel() { commands.syncCancel(); }
</script>

<style>
  .page { padding: 8px 24px 48px; display: grid; gap: 16px; max-width: 760px; }
  .card { display: grid; gap: 12px; padding: 16px 18px; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .name { display: grid; gap: 5px; color: var(--muted); font-size: var(--step--1); max-width: 22rem; }
  .name input, .found input { padding: 6px 9px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font-size: var(--step-0); }
  .roles { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; }
  .role { display: grid; gap: 4px; text-align: left; padding: 12px; border-radius: var(--r3); border: 1.5px solid var(--line); background: var(--well); color: var(--fg); cursor: default; }
  .role span { color: var(--muted); font-size: var(--step--1); }
  .role[aria-checked="true"] { border-color: var(--fg); background: var(--raised); }
  .peers { margin: 0; padding: 0; list-style: none; display: grid; gap: 4px; }
  .peers li { display: flex; gap: 10px; align-items: center; }
  .folders { margin: 0; padding: 0; list-style: none; font-size: var(--step--1); color: var(--muted); }
  .folders .missing { color: var(--danger); }
  .cap { font-weight: 600; }
  .row { display: flex; align-items: center; gap: 10px; }
  .spacer { flex: 1; }
  .days { width: 4.5rem; padding: 2px 6px; }
  .checklist { padding: 10px 12px; border-radius: var(--r3); background: var(--well); }
  .checklist p { margin: 0 0 6px; }
  .checklist ul { margin: 0; padding-left: 18px; color: var(--muted); font-size: var(--step--1); display: grid; gap: 3px; }
  details.err ul { margin: 6px 0 0; padding-left: 18px; font-size: var(--step--1); max-height: 12rem; overflow: auto; }
  .code { display: grid; gap: 6px; padding: 14px; border-radius: var(--r3); background: var(--well); }
  .code .mono { font: 600 2.2rem/1 var(--font-mono); letter-spacing: 0.08em; color: var(--fg); }
  .code p { margin: 0; color: var(--muted); }
  .found { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .found > span { flex: 1 1 14rem; min-width: 0; }
  .found input { width: 9rem; }
  .muted, .hint { color: var(--muted); margin: 0; }
  .hint { font-size: var(--step--1); }
  .mono { font-family: var(--font-mono); }
  .bar { height: 8px; border-radius: 99px; background: var(--well); overflow: hidden; }
  /* Sending makes a second copy: --ok, the colour of safe. */
  .bar i { display: block; height: 100%; background: var(--ok); transform: scaleX(var(--f, 0)); transform-origin: left; transition: transform var(--t-glide) linear; }
  .what { margin: 0; color: var(--muted); font-size: var(--step--1); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .done { display: grid; gap: 10px; padding-top: 6px; border-top: 1px solid var(--line); }
  .done p { margin: 0; }
  fieldset { display: grid; gap: 6px; border: 0; padding: 0; margin: 0; }
  legend { font-weight: 600; margin-bottom: 4px; }
  .err { color: var(--danger); margin: 0; }
  .ok { color: var(--ok); }
  details summary { color: var(--muted); cursor: default; }
  .btn { justify-self: start; }
  .btn.danger { background: var(--danger); border-color: transparent; color: var(--bg); }
  .confirm { display: grid; gap: 8px; padding: 12px; border-radius: var(--r3); background: var(--well); }
  .confirm p { margin: 0; }
  .confirm span { display: flex; gap: 8px; }
  .empty { display: grid; gap: 8px; justify-items: start; }
  @media (max-width: 760px) { .roles { grid-template-columns: 1fr; } }
</style>
