<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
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
  /** What happens to the originals on other drives, in one sentence (plan card and confirm). */
  function crossLine(s: NonNullable<typeof m>): string {
    if (!s.cross_drive) return "";
    const from = s.cross_drive_from.join(", ");
    return s.originals_removed
      ? `${fmtN(s.cross_drive)} photos are copied from ${from}, checked, copied to the backup drive (${s.backup}) and checked, then removed from ${from}.`
      : `${fmtN(s.cross_drive)} photos are copied from ${from} and checked; the originals stay there${s.backup && !s.backup_present ? ` (the backup drive ${s.backup} isn't plugged in)` : " (no backup drive is set in Settings)"}.`;
  }
  function confirmMerge() {
    const s = m!;
    app.confirm = {
      title: `Move ${fmtN(s.originals + s.exports)} photos into your library?`,
      body: [
        s.moved_in_place ? `${fmtN(s.moved_in_place)} photos move within the same drive: renamed into their day folders, not copied or deleted.` : "",
        crossLine(s),
        s.exports ? `${fmtN(s.exports)} exports move beside the library.` : "",
        s.duplicates ? `${fmtN(s.duplicates)} exact duplicates stay where they are.` : "",
        "Every move is logged: Tidy up › Past tidy-ups has Undo, even after a restart.",
      ].filter(Boolean).join(" "),
      items: [
        { k: `${fmtN(s.originals)} photos · ${fmtBytes(s.original_bytes)}`, v: [s.library] },
        ...(s.backup && s.backup_present ? [{ k: "Backup copies", v: [s.backup] }] : []),
        { k: `${fmtN(s.exports)} exports`, v: [s.exports_root] },
        ...(s.lightroom ? [{ k: `Lightroom: ${fmtN(s.lightroom_tracked)} photos relinked`, v: [s.lightroom] }] : []),
      ],
      go: "Move photos",
      onGo: () => app.tidy.start(),
    };
  }
  $effect(() => perfMark("view:tidy")); // perf trace (lib/perf.ts)
</script>

<!-- SAFE-DATA hunk: plan wording, Add a folder, Stop, result, Past tidy-ups; stream G: the polish (J9-08, J9-10, J9-15). -->
<div class="toolbar"><h1>Tidy up</h1><span class="meta" id="tidy-meta">{t.done && !t.done.failed ? `Done: ${plural(t.done.moved, "file")} moved into ${plural(t.done.days.length, "day")}` : o.dumps.length ? `${plural(o.dumps.length, "camera folder")} found` : "No camera folders found"}</span><span class="spacer"></span>
  <button class="btn" type="button" id="tidy-add" disabled={busy} onclick={() => app.tidy.addFolder()}>Add a folder…</button></div>
<div class="tidy">
  {#if !t.done}
  <p class="lede">{o.dumps.length ? "These folders came straight off a camera card." : "Siftshot looked beside your library and in Pictures for folders straight off a camera card and found none. Add any messy folder: its photos go into your library by shot date, and its name becomes the day's name."} Exports go beside the library; exact duplicates stay where they are.{o.lightroom ? " Lightroom keeps finding every photo, with your edits." : ""}</p>
  {/if}
  <dl class="kv">
    <dt>Library</dt><dd class="mono">{o.library ?? "Set a photo folder in Settings"}</dd>
    <dt>Exports</dt><dd class="mono">{o.exports ?? ""}</dd>
    <dt>Lightroom</dt>
    <dd>{#if o.catalogs.length}
        <select id="lr-cat" disabled={busy} value={t.lightroom ?? ""} onchange={(e) => { t.lightroom = (e.currentTarget as HTMLSelectElement).value || null; t.summary = null; }}>
          <option value="">Don't update Lightroom</option>
          {#each o.catalogs as c (c)}<option value={c}>{c}</option>{/each}
        </select>
      {:else}<span class="hint">No Lightroom catalog found (choose one in Settings › Lightroom)</span>{/if}</dd>
  </dl>
  {#if o.dumps.length || o.export_folders.length || t.named.length}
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
    {#each t.named as d (d)}
      {@const s = m?.dumps.find((x) => x.path === d)}
      <div class="tidy-row"><button class="btn ghost small" type="button" disabled={busy} aria-label={`Remove ${d}`} onclick={() => app.tidy.removeFolder(d)}>×</button>
        <span class="mono p">{d}</span>
        <span class="num s">{s ? [`${fmtN(s.originals)} photos · ${fmtBytes(s.original_bytes)}`, s.duplicates ? `${fmtN(s.duplicates)} duplicates` : "", s.videos_left ? `${fmtN(s.videos_left)} clips stay` : ""].filter(Boolean).join(" · ") : "added: days take its name"}</span></div>
    {/each}
  </div>
  {/if}

  <div id="tidy-plan">
    {#if t.loading}
      <div class="wait"><div class="spinner"></div>Reading every file and checking for duplicates. On a big drive this takes a few minutes.</div>
    {:else if t.error}
      <p class="why">{t.error}</p>
    {:else if m}
      <ul class="plan-cards">
        <li><b class="num">{fmtN(m.originals)}</b><span>photos → {plural(m.days, "day folder")} in the library</span><small class="num">{fmtBytes(m.original_bytes)}{m.moved_in_place ? ` · ${fmtN(m.moved_in_place)} moved within the drive` : ""}</small></li>
        <li><b class="num">{fmtN(m.exports)}</b><span>exports → Exports</span><small class="num">{fmtBytes(m.export_bytes)}</small></li>
        <li><b class="num">{fmtN(m.duplicates)}</b><span>exact duplicates stay where they are</span><small class="num">{fmtBytes(m.duplicate_bytes)} · the same picture, byte for byte, kept elsewhere</small></li>
        {#if m.videos_left}<li><b class="num">{fmtN(m.videos_left)}</b><span>clips stay where they are</span><small>Tidy doesn't move clips yet: import them from the folder.</small></li>{/if}
        {#if m.lightroom}<li class:warn={m.lightroom_open}><b class="num">{fmtN(m.lightroom_tracked)}</b><span>Lightroom photos relinked</span><small>{m.lightroom_open ? "Lightroom is open. Quit it before moving files." : "Catalog is backed up first. Undo points Lightroom back without losing later work."}</small></li>{/if}
      </ul>
      {#if m.cross_drive}<p class={m.originals_removed ? "note" : "note keep"} id="tidy-cross">{crossLine(m)}</p>{/if}
      {#if !m.cross_drive && m.originals}<p class="note">Nothing is copied or deleted: every photo is renamed into its day folder on the same drive.</p>{/if}
      {#if m.library_free != null && m.cross_drive_bytes >= m.library_free}<p class="why">Not enough space: {fmtBytes(m.cross_drive_bytes)} to copy, {fmtBytes(m.library_free)} free.</p>{/if}
      <details class="sample"><summary>Examples of where files go</summary>
        <ul class="mono">{#each m.sample as [a, b] (a)}<li>{a}<br /><span class="to">→ {b}</span></li>{/each}</ul></details>
    {/if}
  </div>

  <div id="tidy-foot">
    {#if t.progress}
      {@const pr = t.progress}
      <div class="progress"><div class="t"><b>Moving</b><span>{fmtN(pr.files_done)} / {fmtN(pr.files_total)} photos</span></div>
        <div class="bar"><i style:width={`${(pr.files_total ? (pr.files_done / pr.files_total) * 100 : 0).toFixed(1)}%`}></i></div><div class="cur">{pr.current}</div>
        <button class="btn" type="button" id="tidy-stop" onclick={() => app.tidy.stop()}>Stop</button></div>
    {:else if t.done}
      {@const d = t.done}
      {#if d.failed}<p class="why">{d.failed}</p>
      {:else}
        <div class="summary" id="tidy-done"><div class="big num">{fmtN(d.moved)}<small> photos in {plural(d.days.length, "day")}{d.stopped ? " (stopped: Undo puts them back)" : ""}</small></div>
          <ul class="result">
            {#if d.days.length}<li>Now in {d.days.slice(0, 4).join(", ")}{d.days.length > 4 ? ` and ${fmtN(d.days.length - 4)} more` : ""}.</li>{/if}
            {#if d.kept}<li>{fmtN(d.kept)} originals were copied and stay where they were.</li>{/if}
            {#if d.photo_backup}<li>{fmtN(d.backed_up)} backed up to <span class="mono">{d.photo_backup}</span>.</li>{/if}
            {#if d.exports_moved}<li>{fmtN(d.exports_moved)} exports moved beside the library.</li>{/if}
            {#if d.relinked != null}<li>{fmtN(d.relinked)} Lightroom photos relinked.</li>{/if}
          </ul>
          {#if d.errors.length}
            <details class="why"><summary>{fmtN(d.errors.length)} left where they were{d.errors[0] ? ` (${d.errors[0][1]}${d.errors.length > 1 ? ", …" : ""})` : ""}</summary>
              <ul class="mono">{#each d.errors.slice(0, 200) as [f, why] (f)}<li>{f}: {why}</li>{/each}</ul>
              <button class="btn ghost small" type="button" onclick={() => navigator.clipboard.writeText(d.errors.map(([f, why]) => `${f}\t${why}`).join("\n")).then(() => say.note(`Copied the list of ${d.errors.length}`)).catch((e) => say.fail("copy the list", e))}>Copy list</button></details>
          {/if}</div>
      {/if}
      {#if d.log}<div class="btns">
        <!-- stream G (J9-10): see the photos where they are now, in Siftshot. -->
        {#if d.days.length}<button class="btn primary" type="button" id="tidy-show" onclick={async () => { await app.refreshLibraries(); const day = app.lib.photos.find((x) => x.rel === d.days[0]); if (day) app.showDay("photos", day); else app.showLibrary("photos"); }}>Show in library</button>{/if}
        <button class="btn" type="button" onclick={() => commands.openPath(o.library!)}>Open library folder</button><button class="btn ghost" type="button" onclick={() => app.tidy.confirmUndo({ log: d.log!, files: d.moved + d.exports_moved, when: "just now", catalog: t.lightroom })}>Undo tidy-up</button></div>{/if}
    {:else}
      <div class="btns">
        <button class={`btn${m && !t.loading ? "" : " primary"}`} type="button" disabled={t.loading || !(t.picked.size || t.named.length) || !o.library} onclick={() => app.tidy.plan()}>{m ? "Check again" : "Check what would move"}</button>
        {#if m && !t.loading}<button class="btn primary" type="button" id="merge-btn" disabled={m.lightroom_open || !(m.originals + m.exports)} onclick={confirmMerge}>Move {fmtN(m.originals + m.exports)} photos</button>{/if}
      </div>
    {/if}
  </div>

  {#if app.tidy.past.length}
    <section class="past" id="tidy-past"><h2>Past tidy-ups</h2>
      <ul>{#each app.tidy.past as p (p.log)}
        <li><span class="num">{p.when}</span><span>{fmtN(p.files)} files{p.kept ? ` · ${fmtN(p.kept)} originals kept` : ""}{p.errors ? ` · ${fmtN(p.errors)} left in place` : ""}</span>
          {#if p.undone}<span class="s">Undone {p.undone}</span>{:else}<button class="btn ghost small" type="button" disabled={busy} onclick={() => app.tidy.confirmUndo(p)}>Undo…</button>{/if}</li>
      {/each}</ul></section>
  {/if}
</div>

<style>
  .tidy { padding: 18px 24px 48px; display: grid; gap: 18px; max-width: 980px; }
  .lede { margin: 0; color: var(--muted); max-width: 70ch; font-size: var(--step-1); line-height: 1.5; }
  .kv { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 6px 16px; margin: 0; align-items: center; }
  dt { color: var(--muted); font-size: var(--step--1); }
  dd { margin: 0; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  dd select { max-width: 560px; }
  .list { display: grid; gap: 2px; border: 1px solid var(--line); border-radius: var(--r3); padding: 6px; background: var(--panel); }
  .tidy-row { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 12px; padding: 7px 10px; border-radius: var(--r2); }
  .tidy-row:hover { background: var(--raised); }
  .tidy-row input { accent-color: var(--accent); width: 15px; height: 15px; margin: 0; }
  .p { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .s { color: var(--muted); font-size: var(--step--1); white-space: nowrap; }
  .plan-cards { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 10px; }
  .plan-cards li { display: grid; gap: 2px; padding: 12px 14px; border-radius: var(--r3); background: var(--panel); border: 1px solid var(--line); }
  .plan-cards li.warn { border-color: var(--danger); }
  .plan-cards b { font: 600 var(--step-3)/1.1 var(--font-display); }
  .plan-cards small { color: var(--muted); }
  .plan-cards li.warn small { color: var(--danger); }
  .sample summary { color: var(--muted); cursor: default; }
  .sample ul { list-style: none; padding: 8px 0 0; margin: 0; display: grid; gap: 8px; font-size: var(--step--1); color: var(--muted); overflow-wrap: anywhere; }
  .to { color: var(--fg); }
  .btns { display: flex; gap: 10px; flex-wrap: wrap; }
  .wait { display: flex; gap: 12px; align-items: center; color: var(--muted); }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--r2); background: var(--panel); border: 1px solid var(--line); }
  .note.keep { border-color: var(--accent-text); }
  .result { margin: 6px 0 0; padding-left: 18px; color: var(--muted); }
  .why ul { font-size: var(--step--1); max-height: 12rem; overflow: auto; }
  .past h2 { margin: 0 0 8px; font: 600 var(--step-1) var(--font-display); }
  .past ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  .past li { display: grid; grid-template-columns: 11rem minmax(0, 1fr) auto; gap: 12px; align-items: center; padding: 6px 10px; border-radius: var(--r2); background: var(--panel); }
</style>
