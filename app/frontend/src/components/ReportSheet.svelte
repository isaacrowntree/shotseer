<script lang="ts">
  // stream ONBOARD (J12-04): Help › Report a Problem…. Everything the report would carry is shown and
  // editable here first; "Open the report" opens the prefilled GitHub issue in the browser, where the
  // user submits it (or doesn't). Shotseer itself sends nothing.
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { say } from "../lib/messages.svelte";
  let dlg: HTMLDialogElement;
  let what = $state("");
  let logs = $state("");
  let meta = $state<{ version: string; os: string; components: string; log_path: string | null } | null>(null);
  onMount(async () => {
    dlg.showModal();
    const r = await commands.problemReport();
    meta = r;
    logs = `Components:\n${r.components}\n\nLog (last lines):\n${r.logs}${recentProblems()}`;
    if (app.bootError) what = `Shotseer couldn't start: ${app.bootError}`;
  });
  /** Your home folder as ~, like the log tail (Rust redacts that one): macOS, Linux and Windows homes. */
  const redact = (t: string) => t.replace(/[A-Za-z]:[\\/]Users[\\/][^\\/:"'\n]+/g, "~").replace(/\/(Users|home)\/[^/\s:"']+/g, "~");
  /** The last few problems Shotseer showed this run (ADR 0030), newest last: what each said and its detail. */
  function recentProblems() {
    const last = say.history.slice(-5);
    if (!last.length) return "";
    const lines = last.map((m) => [m.text, m.todo, m.detail && m.detail !== m.text ? `(${m.detail})` : ""].filter(Boolean).join(" "));
    return `\n\nWhat Shotseer said lately:\n${redact(lines.join("\n"))}`;
  }
  function close() { dlg.close(); app.reportOpen = false; }
  async function send() {
    try { await commands.openProblemReport(what.trim() || "(not described)", logs); } catch (e) { say.fail("open the report", e); return; }
    if (app.info) app.info.last_crash = null;
    close();
    say.note("The report opened in your browser: check it there, then submit it.");
  }
</script>

<dialog id="report" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); close(); }}>
  <header>
    <h1>Report a problem</h1>
    <p>This opens a new issue on Shotseer's GitHub page in your browser, filled in with what's below. Read it and take out anything you'd rather not share: nothing is sent until you submit it there.</p>
  </header>
  <div class="body">
    <label for="report-what">What happened?</label>
    <textarea id="report-what" rows="3" bind:value={what} placeholder="What you did, and what Shotseer did instead"></textarea>
    {#if meta}<p class="meta">Shotseer {meta.version} · {meta.os}</p>{/if}
    <label for="report-logs">Included with it (your home folder is shown as ~)</label>
    <textarea id="report-logs" class="mono" rows="10" bind:value={logs}></textarea>
    {#if meta?.log_path}<button class="link" type="button" onclick={() => commands.showLogs().catch(() => {})}>Show the full log</button>{/if}
  </div>
  <footer>
    <button class="btn" type="button" onclick={close}>Cancel</button>
    <button class="btn primary" type="button" id="report-open" onclick={send}>Open the report in my browser</button>
  </footer>
</dialog>

<style>
  .sheet { width: min(620px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; } /* stream F: one scroller, the body */
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  header p { margin: 0; color: var(--muted); max-width: 62ch; }
  .body { overflow: auto; padding: 10px 24px 14px; display: grid; gap: 6px; }
  label { color: var(--muted); font-size: var(--step--1); margin-top: 6px; }
  textarea { width: 100%; resize: vertical; padding: 8px 10px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
  .mono { font-family: var(--font-mono); font-size: var(--step--1); }
  .meta { margin: 0; color: var(--muted); font-size: var(--step--1); }
  .link { justify-self: start; border: 0; background: none; padding: 0; color: var(--accent-text); text-decoration: underline; font: inherit; cursor: default; }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
</style>
