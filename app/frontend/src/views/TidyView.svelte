<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { fmtBytes, fmtN, plural } from "../lib/format";
  const o = $derived(app.tidy.old!);
  const t = $derived(app.tidy.job!);
  const busy = $derived(!!t.progress);
  const m = $derived(t.summary);
  function flip(set: Set<string>, v: string, on: boolean) {
    const s = new Set(set);
    on ? s.add(v) : s.delete(v);
    t.summary = null;
    return s;
  }
  function confirmMerge() {
    const s = m!;
    app.confirm = {
      title: `Merge ${fmtN(s.originals + s.exports)} files?`,
      body: "Originals move into the library by shot date and exports move beside it. Duplicates stay where they are. Every move is logged so you can undo it.",
      items: [
        { k: `${fmtN(s.originals)} originals · ${fmtBytes(s.original_bytes)}`, v: [s.library] },
        { k: `${fmtN(s.exports)} exports`, v: [s.exports_root] },
        ...(s.lightroom ? [{ k: `Lightroom: ${fmtN(s.lightroom_tracked)} photos relinked`, v: [s.lightroom] }] : []),
      ],
      go: "Merge",
      onGo: () => app.tidy.start(),
    };
  }
  $effect(() => perfMark("view:tidy")); // perf trace (lib/perf.ts)
</script>

<div class="toolbar"><h1>Old imports</h1><span class="meta">{plural(o.dumps.length, "camera folder")} found</span><span class="spacer"></span></div>
<div class="tidy">
  <p class="lede">These folders came straight off a camera card. Siftshot can merge them into your library by shot date, put exports beside it, and leave exact duplicates where they are.{o.lightroom ? " Lightroom keeps finding every photo, with your edits." : ""}</p>
  <dl class="kv">
    <dt>Library</dt><dd class="mono">{o.library ?? "Set a photo folder in Settings"}</dd>
    <dt>Exports</dt><dd class="mono">{o.exports ?? ""}</dd>
    <dt>Lightroom</dt>
    <dd>{#if o.catalogs.length}
        <select id="lr-cat" disabled={busy} value={t.lightroom ?? ""} onchange={(e) => { t.lightroom = (e.currentTarget as HTMLSelectElement).value || null; t.summary = null; }}>
          <option value="">Don't update Lightroom</option>
          {#each o.catalogs as c (c)}<option value={c}>{c}</option>{/each}
        </select>
      {:else}<span class="hint">No Lightroom catalog found</span>{/if}</dd>
  </dl>
  <div class="list">
    {#each o.dumps as d (d)}
      {@const s = m?.dumps.find((x) => x.path === d)}
      <label class="tidy-row"><input type="checkbox" checked={t.picked.has(d)} disabled={busy} onchange={(e) => (t.picked = flip(t.picked, d, (e.currentTarget as HTMLInputElement).checked))} />
        <span class="mono p">{d}</span>
        {#if s}<span class="num s">{[`${fmtN(s.originals)} originals · ${fmtBytes(s.original_bytes)}`, s.exports ? `${fmtN(s.exports)} exports` : "", s.duplicates ? `${fmtN(s.duplicates)} duplicates` : "", s.videos_left ? `${fmtN(s.videos_left)} videos stay` : ""].filter(Boolean).join(" · ")}</span>{/if}
      </label>
    {/each}
    {#each o.export_folders as d (d)}
      <label class="tidy-row"><input type="checkbox" checked={t.exportsPicked.has(d)} disabled={busy} onchange={(e) => (t.exportsPicked = flip(t.exportsPicked, d, (e.currentTarget as HTMLInputElement).checked))} />
        <span class="mono p">{d}</span><span class="s">export folders, moved as they are</span></label>
    {/each}
  </div>

  <div id="tidy-plan">
    {#if t.loading}
      <div class="wait"><div class="spinner"></div>Reading every file and checking for duplicates. On a big drive this takes a few minutes.</div>
    {:else if t.error}
      <p class="why">{t.error}</p>
    {:else if m}
      <ul class="plan-cards">
        <li><b class="num">{fmtN(m.originals)}</b><span>originals → {plural(m.days, "day folder")} in the library</span><small class="num">{fmtBytes(m.original_bytes)}{m.cross_drive_bytes ? ` · ${fmtBytes(m.cross_drive_bytes)} copied from other drives` : " · moved in place"}</small></li>
        <li><b class="num">{fmtN(m.exports)}</b><span>exports → Exports</span><small class="num">{fmtBytes(m.export_bytes)}</small></li>
        <li><b class="num">{fmtN(m.duplicates)}</b><span>exact duplicates stay where they are</span><small class="num">{fmtBytes(m.duplicate_bytes)} you can delete later</small></li>
        {#if m.lightroom}<li class:warn={m.lightroom_open}><b class="num">{fmtN(m.lightroom_tracked)}</b><span>Lightroom photos relinked</span><small>{m.lightroom_open ? "Lightroom is open. Quit it before merging." : "Catalog is backed up first. Undo restores it."}</small></li>{/if}
      </ul>
      {#if m.library_free != null && m.cross_drive_bytes >= m.library_free}<p class="why">Not enough space: {fmtBytes(m.cross_drive_bytes)} to copy, {fmtBytes(m.library_free)} free.</p>{/if}
      <details class="sample"><summary>Examples of where files go</summary>
        <ul class="mono">{#each m.sample as [a, b] (a)}<li>{a}<br /><span class="to">→ {b}</span></li>{/each}</ul></details>
    {/if}
  </div>

  <div id="tidy-foot">
    {#if t.progress}
      {@const pr = t.progress}
      <div class="progress"><div class="t"><b>Merging</b><span>{fmtN(pr.files_done)} / {fmtN(pr.files_total)} originals</span></div>
        <div class="bar"><i style:width={`${(pr.files_total ? (pr.files_done / pr.files_total) * 100 : 0).toFixed(1)}%`}></i></div><div class="cur">{pr.current}</div></div>
    {:else if t.done}
      {@const d = t.done}
      {#if d.failed}<p class="why">{d.failed}</p>
      {:else}
        <div class="summary"><div class="big num">{fmtN(d.moved + d.exports_moved)}<small> files merged</small></div>
          <div class="hint">{[d.relinked != null ? `${fmtN(d.relinked)} Lightroom photos relinked` : "", d.errors.length ? `${d.errors.length} left in place (see log)` : ""].filter(Boolean).join(" · ")}</div></div>
      {/if}
      {#if d.log}<div class="btns"><button class="btn" type="button" onclick={() => commands.openPath(o.library!)}>Open library</button><button class="btn ghost" type="button" onclick={() => app.tidy.undo()}>Undo merge</button></div>{/if}
    {:else}
      <div class="btns">
        <button class={`btn${m && !t.loading ? "" : " primary"}`} type="button" disabled={t.loading || !t.picked.size || !o.library} onclick={() => app.tidy.plan()}>{m ? "Check again" : "Check what would move"}</button>
        {#if m && !t.loading}<button class="btn primary" type="button" id="merge-btn" disabled={m.lightroom_open} onclick={confirmMerge}>Merge {fmtN(m.originals + m.exports)} files</button>{/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .tidy { padding: 18px 24px 48px; display: grid; gap: 18px; max-width: 980px; }
  .lede { margin: 0; color: var(--muted); max-width: 70ch; font-size: var(--step-1); line-height: 1.5; }
  .kv { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 6px 16px; margin: 0; align-items: center; }
  dt { color: var(--muted); font-size: var(--step--1); }
  dd { margin: 0; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  dd select { max-width: 560px; }
  .list { display: grid; gap: 2px; border: 1px solid var(--line); border-radius: 10px; padding: 6px; background: var(--panel); }
  .tidy-row { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 12px; padding: 7px 10px; border-radius: 6px; }
  .tidy-row:hover { background: var(--raised); }
  .tidy-row input { accent-color: var(--accent); width: 15px; height: 15px; margin: 0; }
  .p { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .s { color: var(--muted); font-size: var(--step--1); white-space: nowrap; }
  .plan-cards { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 10px; }
  .plan-cards li { display: grid; gap: 2px; padding: 12px 14px; border-radius: 10px; background: var(--panel); border: 1px solid var(--line); }
  .plan-cards li.warn { border-color: var(--danger); }
  .plan-cards b { font: 600 var(--step-3)/1.1 var(--font-display); }
  .plan-cards small { color: var(--muted); }
  .plan-cards li.warn small { color: var(--danger); }
  .sample summary { color: var(--muted); cursor: default; }
  .sample ul { list-style: none; padding: 8px 0 0; margin: 0; display: grid; gap: 8px; font-size: var(--step--1); color: var(--muted); overflow-wrap: anywhere; }
  .to { color: var(--fg); }
  .btns { display: flex; gap: 10px; flex-wrap: wrap; }
  .wait { display: flex; gap: 12px; align-items: center; color: var(--muted); }
</style>
