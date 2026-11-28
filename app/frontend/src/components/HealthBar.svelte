<script lang="ts">
  // stream ONBOARD (J12-02, J1-04, J12-05): what needs attention, kept at the foot of the sidebar for
  // as long as it's true: a download running in the background (click to see it, Cancel), updates
  // waiting (not a toast that plays to a hidden window), and a crash from last time to report.
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  const c = $derived(app.comp);
  const o = $derived(c.overall);
</script>

{#if c.installing}
  <div class="health" id="health-download" role="status">
    <button class="what" type="button" onclick={() => c.show()} title="Show Updates & components">
      <span>Downloading {o.what || "components"} {o.pct}%</span>
      <span class="bar"><i style:width={`${o.pct}%`}></i></span>
    </button>
    <button class="x" type="button" aria-label="Cancel the download" title="Cancel" onclick={() => c.cancel()}>✕</button>
  </div>
{:else if c.waiting}
  <div class="health" id="health-updates" role="status">
    <button class="what" type="button" onclick={() => c.show()}>
      <span><i class="dot" aria-hidden="true"></i>{c.pending.app ? `Siftshot ${c.pending.app} is available` : `${c.pending.components.length === 1 ? "An update" : "Updates"} available`}</span>
      <span class="sub">Review in Updates & components</span>
    </button>
  </div>
{/if}
{#if app.info?.last_crash}
  <div class="health" id="health-crash" role="status">
    <button class="what" type="button" onclick={() => (app.reportOpen = true)}>
      <span>Siftshot ran into a problem last time</span><span class="sub">Report it so it can be fixed…</span>
    </button>
    <button class="x" type="button" aria-label="Dismiss" title="Dismiss" onclick={() => { commands.crashSeen().catch(() => {}); app.info!.last_crash = null; }}>✕</button>
  </div>
{/if}

<style>
  .health { display: flex; align-items: center; gap: 4px; margin: 2px 0; border-radius: var(--r2); background: var(--well); font-size: var(--step--1); }
  .what { flex: 1; display: grid; gap: 3px; padding: 6px 8px; border: 0; background: none; text-align: left; color: var(--fg); cursor: default; min-width: 0; }
  .what:hover { background: var(--raised); border-radius: var(--r2); }
  .sub { color: var(--muted); }
  .bar { display: block; height: 3px; border-radius: 99px; background: var(--line); overflow: hidden; }
  .bar i { display: block; height: 100%; background: var(--accent); transition: width 0.2s; }
  .dot { display: inline-block; width: 7px; height: 7px; border-radius: 50%; background: var(--accent); margin-right: 6px; vertical-align: 1px; }
  .x { border: 0; background: none; color: var(--muted); padding: 4px 8px; cursor: default; }
  .x:hover { color: var(--fg); }
</style>
