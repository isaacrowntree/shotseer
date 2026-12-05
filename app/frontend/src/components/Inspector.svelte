<script lang="ts">
  // The live preset for this import, and the import button / progress / result / format verdict.
  import { app, shotsWords } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { say } from "../lib/messages.svelte";
  import { chipPath, dayName, fmtBytes, fmtN, os, plural } from "../lib/format";
  import type { FailedFile, ImportDone } from "../lib/types";
  import StreamPreset from "./StreamPreset.svelte";

  const imp = $derived(app.imp!);
  const p = $derived(imp.preview);
  const busy = $derived(!!imp.progress);
  const reload = () => app.loadPreview(false);
  const totals = $derived(app.selectedTotals());
  const n = $derived(totals.photos.shots + totals.videos.shots);
  const bytes = $derived(totals.photos.bytes + totals.videos.bytes);
  const blocked = $derived(app.importBlocked());
  // Counts in photos and clips (D10); after an import, what's left.
  const what = $derived(shotsWords(totals.photos.shots, totals.videos.shots));
  const label = $derived(imp.loading ? "Checking what's new…" : !n ? (p && p.new_shots ? "No shots ticked" : "Nothing new to import")
    : `${imp.done ? (imp.done.failures.length ? "Retry: import " : "Import the other ") : "Import "}${what} · ${fmtBytes(bytes)}`);
  // The verdict: the import's own right after it (it knows what was verified), else the card's now.
  const verdict = $derived(imp.done?.verdict ?? p?.verdict ?? null);
  // The preset is changed only when asked (J2-16): the box shows when this import's choices differ.
  const differs = $derived(!!app.settings && JSON.stringify($state.snapshot(imp.work)) !== JSON.stringify($state.snapshot(app.settings)));
  const fmtLeft = (s: number) => (s < 60 ? "under a minute left" : s < 3600 ? `${Math.round(s / 60)} min left` : `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min left`);
  const finder = os.fileManager;
  // Safelight: while the import's Moment is up, this footer keeps only what to act on (each day, the
  // failures, the folder, the checks); the next step is the Moment's. Import stays only when there's
  // something ticked to import (a cancelled import's rest), never as a disabled violet button.
  const moment = $derived(!!app.importMoment());

  function confirmImport() {
    if (!app.settings!.confirm) return app.runImport();
    const ticked = (st: "photos" | "videos") => p!.days.flatMap((d) => d.shots.filter((x) => x.stream === st && imp.sel?.has(x.id) && (x.status === "new" || x.status === "gone")).map(() => d));
    const items = (["photos", "videos"] as const).filter((st) => imp.work[st].enabled && totals[st].shots).map((st) => {
      // The day folders these shots land in (with the names typed), so a wrong folder shows before copying.
      const days = [...new Set(ticked(st))];
      const folders = days.map((d) => st === "photos" ? (d.folder_exists ? d.folder : chipPath(d.folder ?? "", imp.names[d.day])) : (d.video_folder_exists ? d.video_folder : chipPath(d.video_folder ?? "", imp.videoNames[d.day]))).filter(Boolean) as string[];
      return {
        k: `${st === "photos" ? "Photos" : "Videos"}: ${shotsWords(st === "photos" ? totals[st].shots : 0, st === "videos" ? totals[st].shots : 0)} · ${fmtBytes(totals[st].bytes)}`,
        v: [...folders.map((f) => `${p![st].dest}/${f}`), ...(imp.work[st].backup ? [`Backup: ${imp.work[st].backup}`] : [])],
      };
    });
    const blank = p!.days.filter((d) => d.video_folder && !d.video_folder_exists && !(imp.videoNames[d.day] ?? "").trim() && d.shots.some((x) => x.stream === "videos" && imp.sel?.has(x.id)));
    if (blank.length) items.push({ k: "Clips without an event name (dated folder only)", v: blank.map((d) => dayName(d.day).date) });
    const after = [imp.work.verify ? "Every copy is re-read and checksum-verified." : "Copies are size-checked (verification is off).",
      imp.work.eject ? "The card is ejected when everything has copied cleanly." : ""].filter(Boolean).join(" ");
    // What stays behind (J2-19).
    const all = p!.days.flatMap((d) => d.shots).filter((x) => x.status === "new" && imp.work[x.stream].enabled);
    const left = all.filter((x) => !imp.sel?.has(x.id));
    const lp = left.filter((x) => x.stream === "photos").length, lc = left.length - lp;
    const others = p!.leftovers.filter((g) => !g.accepted).reduce((a, g) => a + g.files, 0);
    const stays = [left.length ? `${shotsWords(lp, lc)} not ticked` : "", others ? plural(others, "other file") : ""].filter(Boolean);
    app.confirm = {
      title: `Import from ${imp.card.label}?`, body: `Files are copied. The card isn't changed. ${after}`, items, go: "Import", focusGo: true,
      note: stays.length ? `Stays only on the card: ${stays.join(", ")}.` : "Everything new on the card is copied.",
      onGo: () => app.runImport(),
    };
  }

  // Failed files, grouped: not copied (only on the card) / copied, backup failed; within each, by reason.
  const groups = (d: ImportDone) => ([["NotCopied", "Not copied"], ["BackupFailed", "Copied, backup failed"]] as const)
    .map(([stage, title]) => {
      const files = d.failures.filter((f) => f.stage === stage);
      const reasons = new Map<string, FailedFile[]>();
      for (const f of files) reasons.set(f.reason, [...(reasons.get(f.reason) ?? []), f]);
      return { stage, title, count: files.length, reasons: [...reasons] };
    })
    .filter((g) => g.count);
  /** The failures as plain text: for the clipboard and the saved log. */
  function logText(d: ImportDone) {
    const lines = [`Shotseer import from ${imp.card.label}, ${new Date().toLocaleString()}`, d.verdict.text];
    if (d.stopped) lines.push(d.stopped);
    for (const g of groups(d)) {
      lines.push("", `${g.title} (${fmtN(g.count)}):`);
      for (const [reason, files] of g.reasons) {
        lines.push(`  ${reason}`);
        for (const f of files) lines.push(`    ${f.path}  (${f.detail})`);
      }
    }
    return lines.join("\n") + "\n";
  }
  async function copyList(d: ImportDone) {
    try { await navigator.clipboard.writeText(logText(d)); say.note("List copied."); }
    catch (e) { say.fail("copy the list", e); }
  }
  async function saveLog(d: ImportDone) {
    try {
      const saved = await commands.saveImportLog(logText(d));
      if (saved) say.note("Log saved.", { label: "Show", run: () => commands.reveal(saved) });
    } catch (e) { say.fail("save the log", e); }
  }
</script>

<aside id="inspector" class="inspector chrome" aria-label="Import settings">
  <div class="scroll">
    <!-- Verify and Eject first: they decide how safe the card is afterwards (J2-15). -->
    <section class="group">
      <h2>After copying</h2>
      <div class="switch-row"><label for="imp-verify"><span>Verify every copy</span><span class="hint">Re-reads each file and compares checksums with the card.</span></label>
        <span class="switch"><input id="imp-verify" type="checkbox" bind:checked={imp.work.verify} disabled={busy} /></span></div>
      <div class="switch-row"><label for="imp-eject"><span>Eject the card</span><span class="hint">Only after everything copied and verified cleanly.</span></label>
        <span class="switch"><input id="imp-eject" type="checkbox" bind:checked={imp.work.eject} disabled={busy} /></span></div>
    </section>
    <StreamPreset stream="photos" preset={imp.work.photos} sum={p?.photos ?? null} {busy} changed={reload} />
    <StreamPreset stream="videos" preset={imp.work.videos} sum={p?.videos ?? null} {busy} changed={reload} />
  </div>
  <div class="foot" id="ins-foot">
    {#if imp.progress}
      {@const pr = imp.progress}
      {@const pct = pr.bytes_total ? (pr.bytes_done / pr.bytes_total) * 100 : 0}
      <div class="progress">
        <div class="t"><b>Importing</b><span>{fmtN(pr.files_done)} / {fmtN(pr.files_total)} files</span></div>
        <div class="bar" role="progressbar" aria-label="Import" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.floor(pct)}><i style:width={`${pct.toFixed(1)}%`}></i></div>
        <div class="t"><span>{fmtBytes(pr.bytes_done)} of {fmtBytes(pr.bytes_total)}</span><span>{Math.floor(pct)}%</span></div>
        {#if imp.speed}
          <div class="t num" id="import-speed"><span>{imp.speed.rate ? `${(imp.speed.rate / 1e6).toFixed(0)} MB/s` : ""}</span><span>{imp.speed.left != null ? fmtLeft(imp.speed.left) : ""}</span></div>
          {#if imp.speed.stalled}<p class="stopped" role="alert" id="import-stalled">Nothing has copied for a while. The card reader or a drive may be stuck: check the cable, or cancel and import again.</p>{/if}
        {/if}
        <div class="cur">{pr.current}</div>
      </div>
      <button class="btn" type="button" id="cancel-import" disabled={imp.stopping} onclick={() => app.cancelImport()}>{imp.stopping ? "Stopping after this file…" : "Cancel import"}</button>
    {:else}
      {#if imp.removed}
        <p class="removed" role="status" id="card-removed">{imp.ejected ?? "The card was taken out. Insert it again to continue."}</p>
      {/if}
      {#if imp.done}
        {@const d = imp.done}
        <!-- The counts and the headline are the import view's Moment card (Safelight); here only what to act on. -->
        {#if d.verified || d.backed_up}<p class="note num" id="import-checks">{[d.verified ? `${fmtN(d.verified)} ${d.verified === 1 ? "checksum" : "checksums"} verified` : "", d.backed_up ? `${fmtN(d.backed_up)} backed up` : ""].filter(Boolean).join(" · ")}</p>{/if}
        {#if d.eject_note}<p class="note" id="eject-note">{d.eject_note}</p>{/if}
        {#if d.failures.length}
          <details class="failures" id="import-failures">
            <summary>{plural(d.failures.length, "file")} didn't make it</summary>
            {#each groups(d) as g (g.stage)}
              <h3>{g.title} <span class="num">({fmtN(g.count)})</span></h3>
              {#each g.reasons as [reason, files] (reason)}
                <p class="reason">{reason}</p>
                <ul>{#each files as f (f.path)}<li>{f.name} <span class="detail">{f.detail}</span>
                  {#if g.stage === "NotCopied"}
                    {#if imp.accepted.includes(`file:${f.path}`)}<span class="hint">Left on the card</span>
                    {:else}<button class="link leave" type="button" title="Leave this file on the card: it stops holding the card back from 'safe to format'" onclick={() => app.leaveOut(f.path)}>Leave it out</button>{/if}
                  {/if}</li>{/each}</ul>
              {/each}
            {/each}
            <div class="row">
              <button class="btn" type="button" onclick={() => copyList(d)}>Copy list</button>
              <button class="btn" type="button" onclick={() => saveLog(d)}>Save log…</button>
            </div>
          </details>
        {/if}
        {#if d.days.length}
          <button class="btn" type="button" id="show-imported" onclick={() => app.showImported(d)}>Show in library</button>
          <!-- Every day this import filled, each opening in the library (J2-11). -->
          <ul class="days-done" id="imported-days" aria-label="Imported days">
            {#each d.days as day, i (day.path)}
              <li><button class="link" type="button" onclick={() => app.showImported(d, i)}>{day.stream === "photos" ? "Photos" : "Videos"} · {day.name}</button><span class="hint num">{plural(day.shots, day.stream === "photos" ? "photo" : "clip")}</span></li>
            {/each}
          </ul>
          <button class="btn ghost" type="button" onclick={() => { for (const day of d.days) commands.openPath(day.path); }}>Show in {finder}</button>
        {/if}
      {/if}
      {#if verdict && !imp.removed}
        <!-- While the Moment is up it says the verdict: here it's the quiet record. -->
        <p class="verdict {verdict.level}" class:quiet={moment} id="import-verdict">{verdict.text}</p>
      {/if}
      {#if !imp.removed && !moment}
        {#if blocked && !imp.loading}<span class="why" id="import-blocked">{blocked}</span>{/if}
        {#if differs}<label class="check"><input type="checkbox" id="remember" bind:checked={imp.remember} />Save these choices as my preset</label>{/if}
        <button class="btn primary big" type="button" id="import-btn" disabled={imp.loading || !n || !!blocked} onclick={confirmImport}>{label}</button>
        <button class="btn" type="button" id="eject-btn" onclick={() => app.ejectCard(imp.card)}>Eject {imp.card.label}</button>
      {:else if !imp.removed && n && !blocked && !imp.loading}
        <button class="btn" type="button" id="import-btn" onclick={confirmImport}>{label}</button>
      {/if}
    {/if}
  </div>
</aside>

<style>
  /* Stream F (J13-04): grows with the text size, never past 40% of the window; its buttons wrap. */
  .scroll :global(.btn), .foot :global(.btn) { white-space: normal; max-width: 100%; overflow-wrap: anywhere; }
  .inspector { width: min(21.25rem, 40vw); min-width: 0; background: var(--panel); border-left: 1px solid var(--line); display: flex; flex-direction: column; min-height: 0; }
  .scroll { flex: 1; overflow: hidden auto; padding: 16px 18px; display: grid; grid-template-columns: minmax(0, 1fr); gap: 18px; align-content: start; }
  .group { display: grid; gap: 10px; }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .switch-row { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .switch-row label { display: grid; gap: 1px; }
  .foot { border-top: 1px solid var(--line); padding: 14px 18px 16px; display: grid; grid-template-columns: minmax(0, 1fr); gap: 10px; min-width: 0; background: var(--panel); }
  .foot > * { min-width: 0; }
  .verdict { margin: 0; font-weight: 600; color: var(--danger, oklch(0.65 0.2 25)); }
  .verdict.Safe { color: var(--ok); }
  .verdict.OneCopy { color: var(--warn); }
  .verdict.Empty { color: var(--muted); }
  .verdict.quiet { font-weight: 400; font-size: var(--step--1); color: var(--muted); }
  /* A primary that can't act reads as neutral, never as washed-out violet. */
  .foot .btn.primary:disabled { background: var(--well); color: var(--muted); border-color: var(--control-border); opacity: 1; }
  .removed { margin: 0; font-weight: 600; }
  .why { color: var(--danger, oklch(0.65 0.2 25)); font-size: var(--step--1); }
  .days-done { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; max-height: 20vh; overflow: auto; }
  .days-done li { display: flex; justify-content: space-between; gap: 8px; min-width: 0; }
  .leave { margin-left: 6px; font: inherit; font-family: var(--font-ui); }
  .failures .detail { color: var(--muted); font-family: var(--font-ui); }
  .stopped { color: var(--danger, oklch(0.65 0.2 25)); }
  .note { color: var(--muted); font-size: var(--step--1); }
  .failures { max-height: 40vh; overflow: auto; display: grid; gap: 6px; }
  .failures summary { cursor: default; font-weight: 600; }
  .failures h3 { margin: 8px 0 2px; font: 600 var(--step-0) var(--font-ui); }
  .failures .reason { margin: 2px 0; color: var(--muted); font-size: var(--step--1); }
  .failures ul { margin: 0; padding-left: 18px; font: 400 var(--step--1) var(--font-mono); }
  .failures .row { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px; }
  .days-done .link { min-height: var(--target); } /* stream F: 24px targets */
</style>
