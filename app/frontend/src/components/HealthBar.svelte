<script lang="ts">
  // stream ONBOARD (J12-02, J1-04, J12-05): what needs attention, kept at the foot of the sidebar for
  // as long as it's true: a download running in the background (click to see it, Cancel), updates
  // waiting (not a toast that plays to a hidden window), and a crash from last time to report.
  import { untrack } from "svelte";
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { announce } from "../lib/announce";
  const c = $derived(app.comp);
  const o = $derived(c.overall);
  // A download is only stopped after asking: a stray click on ✕ would throw away a long download.
  function askCancel() {
    const what = o.what || "components";
    app.confirm = {
      title: "Stop the download?",
      body: `${what} is ${o.pct}% downloaded. Stopping now leaves what was installed before as it is; you can start the download again from Updates & components.`,
      items: [], go: "Stop download", cancel: "Keep downloading",
      onGo: () => c.cancel(),
    };
  }
  // Said once as each row appears (the rows themselves aren't live regions: lib/announce.ts).
  const downloading = $derived(c.installing);
  const waiting = $derived(!c.installing && !!c.waiting);
  $effect(() => { if (downloading) untrack(() => announce(`Downloading ${o.what || "components"} in the background`)); });
  $effect(() => { if (waiting) untrack(() => announce(c.pending.app ? `Shotseer ${c.pending.app} is available` : "Updates available")); });
</script>

{#if c.installing}
  <div class="health" id="health-download">
    <button class="what" type="button" onclick={() => c.show()} title="Show Updates & components">
      <span>Downloading {o.what || "components"} {o.pct}%</span>
      <span class="bar"><i style:--f={(o.pct / 100).toFixed(3)}></i></span>
    </button>
    <button class="x" type="button" aria-label="Stop the download…" title="Stop the download…" onclick={askCancel}>✕</button>
  </div>
{:else if c.waiting}
  <div class="health" id="health-updates">
    <button class="what" type="button" onclick={() => c.show()}>
      <span><i class="dot" aria-hidden="true"></i>{c.pending.app ? `Shotseer ${c.pending.app} is available` : `${c.pending.components.length === 1 ? "An update" : "Updates"} available`}</span>
      <span class="sub">Review in Updates & components</span>
    </button>
  </div>
{/if}
{#if app.info?.last_crash}
  <div class="health" id="health-crash">
    <button class="what" type="button" onclick={() => (app.reportOpen = true)}>
      <span>Shotseer ran into a problem last time</span><span class="sub">Report it so it can be fixed…</span>
    </button>
    <button class="x" type="button" aria-label="Dismiss" title="Dismiss" onclick={() => { commands.crashSeen().catch(() => {}); app.info!.last_crash = null; }}>✕</button>
  </div>
{/if}

<style>
  .health { display: flex; align-items: center; gap: 4px; margin: 2px 0; border-radius: var(--r2); background: var(--well); font-size: var(--step--1); }
  .what { flex: 1; display: grid; gap: 3px; padding: 6px 8px; border: 0; background: none; text-align: left; color: var(--fg); cursor: default; min-width: 0; }
  .what:hover { background: var(--raised); border-radius: var(--r2); }
  .sub { color: var(--muted); }
  .bar { display: block; height: 3px; border-radius: var(--r1); background: var(--line); overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--fg); transform: scaleX(var(--f, 0)); transform-origin: left; transition: transform var(--t-glide) linear; }
  .dot { display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: var(--fg); margin-right: 6px; vertical-align: 1px; }
  .x { border: 0; background: none; color: var(--muted); padding: 4px 8px; cursor: default; }
  .x:hover { color: var(--fg); }
</style>
