<script lang="ts">
  // One stream's preset (photos or videos): on/off, destination, companions, folders, backup, space.
  import { commands } from "../lib/bindings";
  import { LAYOUTS, fmtBytes, fmtN } from "../lib/format";
  import PathButton from "./PathButton.svelte";
  import type { Preset, StreamSum, Stream } from "../lib/types";

  let { stream, preset, sum = null, busy = false, changed, idPrefix = "imp" }: {
    stream: Stream; preset: Preset; sum?: StreamSum | null; busy?: boolean; changed: () => void; idPrefix?: string;
  } = $props();
  const isPhotos = $derived(stream === "photos");
  const layouts = $derived(LAYOUTS.some(([v]) => v === preset.layout) ? LAYOUTS : [...LAYOUTS, [preset.layout, preset.layout] as [string, string]]);

  async function chooseDest() {
    const picked = await commands.pickFolder(`Where should ${stream} go?`, preset.dest);
    if (picked) { preset.dest = picked; preset.enabled = true; changed(); }
    else if (!preset.dest) preset.enabled = false;
  }
  async function chooseBackup() {
    const picked = await commands.pickFolder(`Back up ${stream} to…`, preset.backup);
    if (picked) { preset.backup = picked; changed(); }
  }
  async function toggle(e: Event) {
    preset.enabled = (e.currentTarget as HTMLInputElement).checked;
    if (preset.enabled && !preset.dest) await chooseDest();
    changed();
  }
  const meterOf = (free: number | null, bytes: number) => ({ pct: free ? Math.min(100, (bytes / Math.max(free, 1)) * 100) : 0, fits: free == null || free > bytes });
</script>

<section class="group" class:off={!preset.enabled}>
  <div class="group-head">
    <h2>{isPhotos ? "Photos" : "Videos"} {#if sum}<span class="hint num">{fmtN(sum.found)} files on card</span>{/if}</h2>
    <label class="switch" title={`Import ${stream}`}><input type="checkbox" id={`${idPrefix}-${stream}-on`} checked={preset.enabled} disabled={busy} onchange={toggle} /></label>
  </div>
  <div class="row"><span class="lbl">Destination</span><PathButton path={preset.dest} disabled={busy} onpick={chooseDest} /></div>
  <div class="row">
    <span class="lbl">{isPhotos ? "Camera JPEGs" : "Sony XML sidecars"}</span>
    <div class="seg" role="group" aria-label="Companions">
      {#each (isPhotos ? [[true, "RAW + JPEG"], [false, "RAW only"]] : [[true, "Clips + XML"], [false, "Clips only"]]) as [v, t] (t)}
        <button type="button" aria-pressed={preset.keep_companions === v} onclick={() => { if (!busy) { preset.keep_companions = v as boolean; changed(); } }}>{t}</button>
      {/each}
    </div>
    <span class="hint">{isPhotos ? "JPEGs without a RAW are always kept." : "Metadata Catalyst, Resolve and Premiere can read."}</span>
  </div>
  <div class="row">
    <label for={`${idPrefix}-${stream}-layout`}>Folders</label>
    <select id={`${idPrefix}-${stream}-layout`} disabled={busy} value={preset.layout} onchange={(e) => { preset.layout = (e.currentTarget as HTMLSelectElement).value; changed(); }}>
      {#each layouts as [v, ex] (v)}<option value={v}>{ex}</option>{/each}
    </select>
  </div>
  <div class="row">
    <span class="lbl">{preset.backup ? "Backup copy (same day folders)" : "Backup copy"}</span>
    {#if preset.backup}
      <div class="pair">
        <PathButton path={preset.backup} disabled={busy} onpick={chooseBackup} />
        <button class="btn ghost icon" type="button" disabled={busy} title="Stop backing up" aria-label="Remove backup" onclick={() => { preset.backup = null; changed(); }}>×</button>
      </div>
    {:else}
      <PathButton path={null} disabled={busy} onpick={chooseBackup} placeholder="Add a backup drive…" action="Add" />
      <span class="hint" id={`${idPrefix}-${stream}-nobackup`}>Without a backup, formatting the card leaves one copy of {isPhotos ? "these photos" : "these clips"}. Each stream has its own backup.</span>
    {/if}
  </div>
  {#if sum && preset.enabled && preset.dest}
    {#each [[sum.free_bytes, ""], ...(preset.backup && sum.backup_free_bytes != null ? [[sum.backup_free_bytes, "Backup"]] : [])] as [free, label] (label)}
      {@const m = meterOf(free as number | null, sum.new_bytes)}
      {#if free == null}
        <div class="hint num">{fmtN(sum.new_files)} new files · {fmtBytes(sum.new_bytes)}</div>
      {:else}
        <div class="meter" class:over={!m.fits}>
          <div class="bar"><i style:width={`${m.pct}%`}></i></div>
          <div class="t"><span>{label ? `${label}: ${fmtBytes(sum.new_bytes)}` : `${fmtN(sum.new_files)} new · ${fmtBytes(sum.new_bytes)}`}</span><span>{m.fits ? `${fmtBytes(free as number)} free` : `Only ${fmtBytes(free as number)} free`}</span></div>
        </div>
      {/if}
    {/each}
  {/if}
</section>

<style>
  .group { display: grid; grid-template-columns: minmax(0, 1fr); min-width: 0; gap: 10px; padding-bottom: 18px; border-bottom: 1px solid var(--line); }
  .group.off > :not(.group-head) { opacity: 0.45; pointer-events: none; }
  .group-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); display: flex; align-items: center; gap: 8px; }
  .row { display: grid; grid-template-columns: minmax(0, 1fr); gap: 5px; min-width: 0; }
  .row > .seg { justify-self: start; }
  .row > label, .lbl { color: var(--muted); font-size: var(--step--1); }
  .pair { display: flex; gap: 4px; min-width: 0; }
  .pair :global(.path) { flex: 1; min-width: 0; }
  .meter { display: grid; gap: 4px; }
  .meter .bar { height: 6px; border-radius: 99px; background: var(--well); overflow: hidden; display: flex; }
  .meter .bar i { background: var(--accent); }
  .meter.over .bar i { background: var(--danger); }
  .meter .t { display: flex; justify-content: space-between; color: var(--muted); font-size: var(--step--1); font-variant-numeric: tabular-nums; }
  .meter.over .t { color: var(--danger); }
</style>
