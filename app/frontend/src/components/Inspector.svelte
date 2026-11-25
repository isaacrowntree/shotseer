<script lang="ts">
  // The live preset for this import, and the import button / progress / result.
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { fmtBytes, fmtN, plural } from "../lib/format";
  import StreamPreset from "./StreamPreset.svelte";

  const imp = $derived(app.imp!);
  const p = $derived(imp.preview);
  const busy = $derived(!!imp.progress);
  const reload = () => app.loadPreview(false);
  const totals = $derived(app.selectedTotals());
  const n = $derived(totals.photos.files + totals.videos.files);
  const bytes = $derived(totals.photos.bytes + totals.videos.bytes);
  const short = $derived((["photos", "videos"] as const).filter((s) => p && imp.work[s].enabled && !p[s].fits));
  const label = $derived(imp.loading ? "Checking what's new…" : !n ? (p && p.new_shots ? "No shots ticked" : "Nothing new to import")
    : short.length ? `Not enough space for ${short.join(" and ")}` : `Import ${fmtN(n)} files · ${fmtBytes(bytes)}`);

  function confirmImport() {
    if (!app.settings!.confirm) return app.runImport();
    const items = (["photos", "videos"] as const).filter((st) => imp.work[st].enabled && totals[st].files).map((st) => ({
      k: `${st === "photos" ? "Photos" : "Videos"}: ${plural(totals[st].shots, st === "photos" ? "shot" : "clip")} · ${plural(totals[st].files, "file")} · ${fmtBytes(totals[st].bytes)}`,
      v: [p![st].dest!, ...(imp.work[st].backup ? [`Backup: ${imp.work[st].backup}`] : [])],
    }));
    const after = [imp.work.verify ? "Every copy is re-read and checksum-verified." : "Copies are size-checked (verification is off).",
      imp.work.eject ? "The card is ejected when everything has copied cleanly." : ""].filter(Boolean).join(" ");
    app.confirm = { title: `Import from ${imp.card.label}?`, body: `Files are copied. The card isn't changed. ${after}`, items, go: "Import", onGo: () => app.runImport() };
  }
</script>

<aside id="inspector" class="inspector chrome" aria-label="Import settings">
  <div class="scroll">
    <StreamPreset stream="photos" preset={imp.work.photos} sum={p?.photos ?? null} {busy} changed={reload} />
    <StreamPreset stream="videos" preset={imp.work.videos} sum={p?.videos ?? null} {busy} changed={reload} />
    <section class="group">
      <h2>After copying</h2>
      <div class="switch-row"><label for="imp-verify"><span>Verify every copy</span><span class="hint">Re-reads each file and compares checksums with the card.</span></label>
        <span class="switch"><input id="imp-verify" type="checkbox" bind:checked={imp.work.verify} disabled={busy} /></span></div>
      <div class="switch-row"><label for="imp-eject"><span>Eject the card</span><span class="hint">Only after everything copied and verified cleanly.</span></label>
        <span class="switch"><input id="imp-eject" type="checkbox" bind:checked={imp.work.eject} disabled={busy} /></span></div>
    </section>
  </div>
  <div class="foot" id="ins-foot">
    {#if imp.progress}
      {@const pr = imp.progress}
      {@const pct = pr.bytes_total ? (pr.bytes_done / pr.bytes_total) * 100 : 0}
      <div class="progress">
        <div class="t"><b>Importing</b><span>{fmtN(pr.files_done)} / {fmtN(pr.files_total)} files</span></div>
        <div class="bar"><i style:width={`${pct.toFixed(1)}%`}></i></div>
        <div class="t"><span>{fmtBytes(pr.bytes_done)} of {fmtBytes(pr.bytes_total)}</span><span>{Math.floor(pct)}%</span></div>
        <div class="cur">{pr.current}</div>
      </div>
      <button class="btn" type="button" onclick={() => commands.cancelImport()}>Cancel import</button>
    {:else if imp.done}
      {@const d = imp.done}
      <div class="summary">
        <div class="big num">{fmtN(d.copied)}<small>{d.copied === 1 ? " file imported" : " files imported"}</small></div>
        <div class="hint num">{[fmtBytes(d.bytes), d.verified ? `${fmtN(d.verified)} checksums verified` : "", d.backed_up ? `${fmtN(d.backed_up)} backed up` : "",
          d.ejected ? "card ejected, safe to remove" : d.eject_note ?? "", d.errors.length ? `${d.errors.length} failed (insert again to retry)` : "", d.cancelled ? "cancelled" : ""].filter(Boolean).join(" · ")}</div>
      </div>
      {#if d.folders.length}<button class="btn" type="button" onclick={() => commands.openPath(d.folders[0])}>Open folder</button>{/if}
    {:else}
      {#if short.length && !imp.loading}<span class="why">Choose a destination with more room, or switch {short.join(" and ")} off for this import.</span>{/if}
      <label class="check"><input type="checkbox" id="remember" bind:checked={imp.remember} />Save these choices as my preset</label>
      <button class="btn primary big" type="button" id="import-btn" disabled={imp.loading || !n || short.length > 0} onclick={confirmImport}>{label}</button>
    {/if}
  </div>
</aside>

<style>
  .inspector { width: 340px; background: var(--panel); border-left: 1px solid var(--line); display: flex; flex-direction: column; min-height: 0; }
  .scroll { flex: 1; overflow: hidden auto; padding: 16px 18px; display: grid; grid-template-columns: minmax(0, 1fr); gap: 18px; align-content: start; }
  .group { display: grid; gap: 10px; }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .switch-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .switch-row label { display: grid; gap: 1px; }
  .foot { border-top: 1px solid var(--line); padding: 14px 18px 16px; display: grid; gap: 10px; background: var(--panel); }
</style>
