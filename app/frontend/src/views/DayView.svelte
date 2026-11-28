<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { onMount, tick, untrack } from "svelte";
  import { app } from "../lib/state.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys, targetIn } from "../lib/marks.svelte";
  import { useSelection } from "../lib/selection.svelte"; // stream A2 (named hunk): selection, D1
  import KeyHints from "../components/KeyHints.svelte";
  import { commands, events } from "../lib/bindings";
  import { dayName, fmtBytes, fmtN, kbd, platform, plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import Icon from "../components/Icon.svelte";
  import SegmentName from "../components/SegmentName.svelte";
  import PersonChip from "../components/PersonChip.svelte"; // stream PEOPLE
  import { people } from "../lib/people.svelte";
  import { shotMenu } from "../lib/menu.svelte"; // stream G (named hunk): the photo menu
  import type { Cull, LibDay, Segment, Shot, Stream } from "../lib/types";
  // App mounts one DayView per day ({#key} on the path): a new day starts with its filter, bursts and
  // selection reset (R15); a tethered batch into this day reloads it in place (R7).
  let { stream, day }: { stream: Stream; day: LibDay } = $props();
  const path = untrack(() => day.path);

  let shots = $state<Shot[] | null>(app.dayCache.get(path) ?? null);
  let loadError = $state<string | null>(null);
  /** Automatic verdicts by shot id: replaced as a whole by each analysis reply, never touched by marks. */
  let cull = $state<Record<string, Cull>>({});
  let analysing = $state(false);
  let expanded = $state<Set<number>>(new Set());
  let allOpen = $state(false);
  type Filter = "all" | "picks" | "rejects" | "unflagged" | "rated" | "edited" | "suggested";
  let filter = $state<Filter>("all");
  const FILTERS: [Filter, string][] = [["all", "All"], ["picks", "Picks"], ["rejects", "Rejects"], ["unflagged", "Unflagged"], ["rated", "Rated"], ["edited", "Edited"], ["suggested", "Suggested rejects"]];
  // ---- Dust filter (stream DUST, named hunk): photos showing sensor dust; found on demand (the
  // day's analysis is cached after the first time).
  let dustOnly = $state(false), dustBusy = $state(false);
  let dust = $state<{ path: string; photos: Map<string, number> } | null>(null);
  async function toggleDust() {
    dustOnly = !dustOnly;
    const path = day.path;
    if (!dustOnly || dust?.path === path) return;
    dustBusy = true;
    try {
      const d = await commands.dustDay(path);
      if (day.path === path) dust = { path, photos: new Map(d.photos) };
    } catch (e) { app.showToast(`Couldn't find dust: ${e}`, true); dustOnly = false; } finally { dustBusy = false; }
  }
  async function removeDustDay() {
    dustBusy = true;
    try {
      const r = await commands.removeDustDay(day.path);
      app.showToast(`Removed dust from ${plural(r.filter((x) => x.spots).length, "photo")}`);
    } catch (e) { app.showToast(`Couldn't remove dust: ${e}`, true); } finally { dustBusy = false; }
  }
  const dustHere = (s: Shot) => !!dust && dust.path === day.path && s.files.some((f) => dust!.photos.has(f.name));
  // ---- end Dust

  let gone = false, loadSeq = 0, cullSeq = 0;
  /** Same shot, same content: keep the object (its tile doesn't redraw). */
  function merge(old: Shot[] | null, fresh: Shot[]) {
    if (!old) return fresh;
    const by = new Map(old.map((s) => [s.id, s]));
    return fresh.map((f) => { const o = by.get(f.id); return o && JSON.stringify($state.snapshot(o)) === JSON.stringify(f) ? o : f; });
  }
  async function load() {
    const seq = ++loadSeq;
    try {
      const fresh = await app.loadDay(path);
      if (gone || seq !== loadSeq) return;
      shots = merge(shots, fresh);
      loadError = null;
    } catch (e) {
      if (gone || seq !== loadSeq) return;
      loadError = String(e);
    }
  }
  /** Analyse the day (cheap on cached measurements); only the newest reply counts. */
  function analyse() {
    if (stream !== "photos" || day.outside) return;
    const seq = ++cullSeq;
    analysing = true;
    commands.cullDay(path)
      .then((c) => { if (!gone && seq === cullSeq) cull = Object.fromEntries(c.map((x) => [x.id, x])); })
      .catch(() => {}) // cancelled (a newer pass took over) or unreadable: the grid works without verdicts
      .finally(() => { if (!gone && seq === cullSeq) analysing = false; });
  }
  onMount(() => {
    load();
    analyse();
    // Faces are measured after the first pass: analyse again once they're in for this day.
    const off = events.cullFaces.listen(({ payload: p }) => { if (p === path) analyse(); });
    return () => { gone = true; off.then((f) => f()); commands.cullCancel(path).catch(() => {}); };
  });
  // A tethered batch landed in this day: new shots join, verdicts follow, the scroll position stays
  // (at the bottom, the view follows the new shots).
  const seenChange = untrack(() => app.dayChanged?.n);
  $effect(() => {
    const c = app.dayChanged;
    if (!c || c.path !== path || c.n === seenChange) return;
    untrack(async () => {
      const main = document.querySelector("#main") as HTMLElement | null;
      const atBottom = !!main && main.scrollHeight > main.clientHeight && main.scrollTop + main.clientHeight >= main.scrollHeight - 4;
      await load();
      analyse();
      if (atBottom && main) { await tick(); main.scrollTo({ top: main.scrollHeight }); }
    });
  });

  // Automatic verdicts are suggestions: never a reject, never a pick (D3).
  const suggestedReject = (c?: Cull) => !!c && (c.blurry || c.misfire || c.eyes_closed || c.soft_face);
  // Bursts collapse to their best frame unless expanded; filters apply on top.
  const unfiltered = $derived.by(() => {
    if (!shots) return [];
    if (filter === "all") {
      return shots.filter((s) => {
        const c = cull[s.id];
        return !(c && c.stack != null && c.stack_size > 1 && !c.best && !allOpen && !expanded.has(c.stack));
      });
    }
    return shots.filter((s) => {
      const m = marks.of(s);
      if (filter === "picks") return m.flag === "pick";
      if (filter === "rejects") return m.flag === "reject";
      if (filter === "unflagged") return !m.flag;
      if (filter === "rated") return m.rating > 0;
      if (filter === "edited") return s.edited; // stream D (J5-09)
      return !m.flag && suggestedReject(cull[s.id]);
    });
  });
  // Dust chip (stream DUST) narrows whatever filter is on to the photos showing dust.
  // The person filter (stream PEOPLE) narrows it too: "Picks with Maria".
  const visible = $derived((dustOnly ? unfiltered.filter(dustHere) : unfiltered).filter((s) => people.matches(s)));
  // Segments (numbered sub-folders of the day): one section each, the day folder's own shots first.
  const sections = $derived.by(() => {
    const by = new Map<number, { seg: Segment | null; shots: Shot[] }>();
    for (const s of visible) {
      const n = s.segment?.number ?? 0;
      if (!by.has(n)) by.set(n, { seg: s.segment ?? null, shots: [] });
      by.get(n)!.shots.push(s);
    }
    return [...by.entries()].sort((a, b) => a[0] - b[0]).map(([, v]) => v);
  });
  const ordered = $derived(sections.flatMap((x) => x.shots));
  const sel = useSelection(() => ordered);
  async function renameSegment(seg: Segment, name: string | null, place: string | null) {
    try {
      await commands.segmentRename(path, seg.number, name, place);
      await load();
      analyse();
      app.refreshTether();
    } catch (e) { app.showToast(String(e), true); }
  }
  const counts = $derived.by(() => {
    const all = shots ?? [];
    const cs = Object.values(cull);
    let picks = 0, rejects = 0, suggested = 0;
    for (const s of all) {
      const m = marks.of(s);
      if (m.flag === "pick") picks++;
      else if (m.flag === "reject") rejects++;
      else if (suggestedReject(cull[s.id])) suggested++;
    }
    return { stacks: new Set(cs.filter((c) => c.stack != null && c.stack_size > 1).map((c) => c.stack)).size, picks, rejects, suggested };
  });
  function toggleStack(k: number | null) {
    if (k == null) return;
    const s = new Set(expanded); s.has(k) ? s.delete(k) : s.add(k); expanded = s;
  }
  // ---- your flags, stars and colour labels: lib/marks.svelte.ts (they need no analysis, R9) ----
  const inGrid = targetIn(() => ordered);
  /** A folder outside the library has nowhere to keep marks. */
  const target = () => day.outside ? [] : inGrid();
  onMount(() => bind({
    ...markKeys(target),
    bursts: () => { allOpen = !allOpen; expanded = new Set(); },
    export: () => {
      if (app.viewer) return false;
      openExport();
    },
  }));
  const dn = $derived(dayName(day.name));
  // ---- Rename the day (stream SAFE-DATA, named hunk, J10-01): the folder becomes "<date> <name>";
  // marks, keywords, captions, edits, the AI index and Lightroom follow (rename_folder).
  let renaming = $state(false), newName = $state(""), alsoClips = $state(true), renameBusy = $state(false);
  function startRename() { newName = dn.event; renaming = true; tick().then(() => (document.getElementById("day-rename-input") as HTMLInputElement | null)?.select()); }
  async function saveRename() {
    if (renameBusy) return;
    const name = newName.trim() || null;
    if ((name ?? "") === dn.event) { renaming = false; return; }
    renameBusy = true;
    try {
      const [to] = await commands.dayRename(path, name, stream === "photos" && alsoClips);
      renaming = false;
      await app.refreshLibraries();
      const d = app.lib[stream].find((x) => x.path === to) ?? { ...day, path: to, name: to.split(/[\\/]/).pop() ?? to };
      app.showToast(`Renamed to ${d.name}. Flags, keywords, edits${app.settings?.lightroom_none ? "" : " and Lightroom"} follow.`);
      app.showDay(stream, d);
    } catch (e) { app.showToast(String(e), true); } finally { renameBusy = false; }
  }
  // ---- Move rejects to the Trash (stream SAFE-DATA, named hunk, J9-05): a button and a confirm,
  // never a key (D4); the OS Trash / Recycle Bin, with Put back.
  async function trashRejects() {
    try {
      const [n, files, bytes] = await commands.rejectsToTrashPreview(path);
      if (!n) return;
      app.confirm = {
        title: `Move ${plural(n, "reject")} to the ${platform === "mac" ? "Trash" : "Recycle Bin"}?`,
        body: `${fmtN(files)} files (${fmtBytes(bytes)}): each shot's RAW, JPEG and sidecar. Nothing is deleted for good: Put back (here, or in the ${platform === "mac" ? "Trash" : "Recycle Bin"}) brings them back with their flags and edits. If Lightroom has them, it will show them as missing.`,
        items: [{ k: "From", v: [path] }],
        go: `Move to ${platform === "mac" ? "Trash" : "Recycle Bin"}`,
        onGo: async () => {
          try {
            const r = await commands.rejectsToTrash(path);
            await load();
            const log = r.log;
            app.showToast(r.errors.length ? `Moved ${fmtN(r.files)} files; ${r.errors.length} stayed: ${r.errors[0][1]}` : `Moved ${plural(r.shots, "reject")} (${fmtBytes(r.bytes)}) to the ${platform === "mac" ? "Trash" : "Recycle Bin"}.`, !!r.errors.length,
              log ? ["Put back", async () => {
                try {
                  const [back, errs] = await commands.putBack(log);
                  await load();
                  app.showToast(errs.length ? `Put back ${fmtN(back)} files; ${errs.length} couldn't be: ${errs[0][1]}` : `Put back ${fmtN(back)} files.`, !!errs.length);
                } catch (e) { app.showToast(String(e), true); }
              }] : undefined);
          } catch (e) { app.showToast(String(e), true); }
        },
      };
    } catch (e) { app.showToast(String(e), true); }
  }
  // ---- Write this day's Lightroom sidecars (stream SAFE-DATA, named hunk, J6-04): preview first.
  // stream PUBLISH: the day's picks and the selection (each shot's main file: the RAW of a RAW+JPEG).
  function openPublish() {
    const photo = (s: Shot) => s.kind !== "video";
    app.publishOpen = {
      title: dn.event || dn.date,
      picks: (shots ?? []).filter((s) => photo(s) && s.flag === "pick").map((s) => s.thumb),
      selected: sel.targets().filter(photo).map((s) => s.thumb),
    };
  }
  // stream D (named hunk): the Export sheet for the day's picks or the selection (J5-03).
  function openExport() {
    const photo = (s: Shot) => s.kind !== "video";
    const selected = sel.targets().filter(photo).map((s) => s.view);
    const picks = (shots ?? []).filter((s) => photo(s) && marks.of(s).flag === "pick").map((s) => s.view);
    if (!selected.length && !picks.length) { app.showToast("Select photos or pick some to export (clips can't be exported here)."); return; }
    app.exportOpen = { title: dn.event || dn.date, current: [], picks, selected, event: dn.event };
  }
  async function writeSidecars() {
    try {
      const p = await commands.sidecarsPreview(path);
      const lines = [
        p.from_lightroom ? `${fmtN(p.from_lightroom)} photos get the pick, stars or label Lightroom gave them (Siftshot had none)` : "",
        p.create ? `${fmtN(p.create)} new sidecars` : "", p.update ? `${fmtN(p.update)} updated` : "",
        p.kept_lightroom ? `${fmtN(p.kept_lightroom)} values Lightroom set are kept as Lightroom's` : "",
        p.skipped ? `${fmtN(p.skipped)} JPEG/HEIC photos can't have one (their marks stay in Siftshot)` : "",
        p.errors.length ? `${fmtN(p.errors.length)} can't be read: ${p.errors[0][1]}` : "",
      ].filter(Boolean);
      if (!p.create && !p.update && !p.from_lightroom) { app.showToast(`Lightroom's sidecars for this day are up to date.${lines.length ? " " + lines.join("; ") + "." : ""}`); return; }
      app.confirm = {
        title: "Keep this day in step with Lightroom?",
        body: `${lines.join("; ")}.${p.create_in_catalog ? ` Lightroom's catalog already has ${fmtN(p.create_in_catalog)} of these photos: in Lightroom, use Metadata › Save Metadata to Files on them first, then Read Metadata from Files after this.` : " In Lightroom, use Metadata › Read Metadata from Files to see them."}`,
        items: [{ k: "Folder", v: [path] }],
        go: p.create + p.update ? `Write ${fmtN(p.create + p.update)} sidecars` : "Bring in Lightroom's marks",
        onGo: async () => {
          try {
            const [n, brought, errs] = await commands.sidecarsWrite(path);
            if (brought) await load();
            const done = [n ? `Wrote ${fmtN(n)} Lightroom sidecars` : "", brought ? `${fmtN(brought)} photos have Lightroom's marks now` : ""].filter(Boolean).join("; ") || "Nothing to do";
            app.showToast(errs.length ? `${done}; ${errs.length} failed: ${errs[0][0].split(/[\\/]/).pop()}: ${errs[0][1]}` : `${done}.`, !!errs.length);
          } catch (e) { app.showToast(String(e), true); }
        },
      };
    } catch (e) { app.showToast(String(e), true); }
  }
  function renameKey(e: KeyboardEvent) {
    if (e.key === "Enter") { e.preventDefault(); saveRename(); }
    else if (e.key === "Escape") { e.preventDefault(); renaming = false; }
  }
  $effect(() => { if (shots) perfMark("view:day", { shots: shots.length }); }); // perf trace (lib/perf.ts)
</script>

<div class="toolbar">
  <button class="btn ghost" type="button" onclick={() => app.showLibrary(stream)}><Icon name="back" /> All days</button>
  {#if renaming}
    <span class="day-rename" id="day-rename"><input id="day-rename-input" type="text" placeholder="Name of the day" bind:value={newName} onkeydown={renameKey} disabled={renameBusy} aria-label="Name of the day" />
      {#if stream === "photos"}<label class="hint"><input type="checkbox" bind:checked={alsoClips} /> Clips' day too</label>{/if}
      <button class="btn primary" type="button" id="day-rename-save" disabled={renameBusy} onclick={saveRename}>Rename</button>
      <button class="btn ghost" type="button" disabled={renameBusy} onclick={() => (renaming = false)}>Cancel</button></span>
  {:else}
  <h1>{dn.event || dn.date}{#if dn.event}<span class="sub">{" · "}{dn.date}</span>{/if}</h1>
  {#if !day.outside && dn.iso}<button class="btn ghost small" type="button" id="day-rename-btn" onclick={startRename} title="Rename this day: everything you did to its photos follows">Rename…</button>{/if}
  {/if}
  <span class="meta num">{day.outside ? `${plural(shots?.length ?? 0, stream === "videos" ? "clip" : "photo")} · not in your library` : plural(day.shots, stream === "videos" ? "clip" : "photo")}</span>
  {#if shots?.length}<span class="meta num" id="day-counts">{counts.stacks ? `${plural(counts.stacks, "burst")} · ` : ""}{plural(counts.picks, "pick")} · {plural(counts.rejects, "reject")}</span>{/if}
  {#if analysing}<span class="meta">Analysing…</span>{/if}
  <span class="spacer"></span>
  {#if shots?.length}
    <div class="seg" role="group" aria-label="Show">
      {#each FILTERS.filter(([v]) => v !== "suggested" || counts.suggested || filter === v) as [v, t] (v)}<button type="button" data-filter={v} aria-pressed={filter === v} onclick={() => (filter = v)}>{t}{#if v === "suggested"}{" "}<span class="num">{fmtN(counts.suggested)}</span>{/if}</button>{/each}
    </div>
    {#if filter === "rejects" && counts.rejects && !day.outside}<button class="btn ghost" id="trash-rejects" type="button" onclick={trashRejects}>Move {plural(counts.rejects, "reject")} to {platform === "mac" ? "Trash" : "Recycle Bin"}…</button>{/if}
    <button class="btn ghost" id="dust-filter" type="button" aria-pressed={dustOnly} disabled={dustBusy} onclick={toggleDust}>{dustBusy ? "Finding dust…" : dust && dustOnly ? `Dust · ${dust.photos.size}` : "Dust"}</button>
    {#if dustOnly && dust?.photos.size}<button class="btn ghost" id="dust-remove-day" type="button" disabled={dustBusy} onclick={removeDustDay}>Remove dust</button>{/if}
    {#if counts.stacks}<button class="btn ghost" type="button" aria-pressed={allOpen} onclick={() => { allOpen = !allOpen; expanded = new Set(); }} title={`Show every frame of every burst (${kbd("bursts")})`}>{allOpen ? "Collapse bursts" : "Show all frames"} <kbd>{kbd("bursts")}</kbd></button>{/if}
  {/if}
  {#if stream === "photos"}<PersonChip />{/if}
  <Zoom />
  {#if !day.outside && stream === "photos"}<button class="btn ghost" type="button" id="write-sidecars" onclick={writeSidecars} title="Save picks, stars, labels, keywords and edits beside each RAW for Lightroom">Lightroom sidecars…</button>{/if}
  {#if stream === "photos" && shots?.length}<button class="btn ghost" type="button" id="export-btn" onclick={openExport} title={`Export picks or the selection as JPEGs (${kbd("export")})`}>Export…</button>{/if}
  {#if !day.outside && stream === "photos" && shots?.length}<button class="btn ghost" type="button" id="publish-btn" onclick={openPublish} title="Send picks or the selection to a Nexxara gallery">Publish…</button>{/if}
  <button class="btn ghost" type="button" onclick={() => commands.openPath(path)}>Open folder</button>
</div>

{#if !shots && loadError}
  <div class="empty" id="day-error"><h2>This day can't be read</h2><p>{loadError}</p><button class="btn" type="button" onclick={load}>Try again</button></div>
{:else if !shots}
  <div class="loading"><div class="spinner"></div>Reading folder…</div>
{:else}
  {#if loadError}<p class="stale" id="day-error">Showing this day as it was last read. {loadError} <button class="btn" type="button" onclick={load}>Try again</button></p>{/if}
  <div class="days" class:tethered={app.tether?.running}>
    {#if !visible.length && filter !== "all"}<p class="none">No {FILTERS.find(([v]) => v === filter)?.[1].toLowerCase()} in this day. <button class="link" type="button" onclick={() => (filter = "all")}>Show all</button></p>{/if}
    {#each sections as sec (sec.seg?.number ?? 0)}
      {#if sec.seg}
        <div class="segment-head">
          <span class="num">{String(sec.seg.number).padStart(2, "0")}</span>
          <SegmentName segment={sec.seg} onsave={(n, p) => renameSegment(sec.seg!, n, p)} compact />
          <span class="meta num">{plural(sec.shots.length, stream === "videos" ? "clip" : "photo")}</span>
        </div>
      {:else if sections.length > 1}
        <div class="segment-head"><span class="meta">In the day folder</span></div>
      {/if}
      <Grid select label={sec.seg ? `Segment ${sec.seg.number}` : dn.event || dn.date}>
        {#each sec.shots as s (s.id)}
          {@const c = cull[s.id]}
          <Tile shot={s} {sel} marks={day.outside ? null : marks.of(s)}
            verdict={c ?? null} collapsed={!allOpen && !expanded.has(c?.stack ?? -1)} onexpand={() => toggleStack(c?.stack ?? null)}
            oncontextmenu={(e) => shotMenu(e, s, shots ?? [], { inDay: true })} />
        {/each}
      </Grid>
    {/each}
    <KeyHints class="day-keys" items={["move", ...(app.tether?.running ? ["new-segment", ["open", 1]] : [["open", 0]]) as (string | [string, number])[], "pick", "reject", "unflag", "rate", "label", "bursts", "undo", "help"]} />
  </div>
{/if}

<style>
  .days { padding: 14px 24px 24px; }
  .days.tethered { padding-bottom: 90px; } /* room for the tether bar */
  .segment-head { display: flex; align-items: center; gap: 10px; margin: 22px 0 10px; }
  .segment-head:first-child { margin-top: 4px; }
  .segment-head .num { font: 600 var(--step-1) var(--font-display); color: var(--accent); min-width: 2ch; }
  .sub { color: var(--muted); font-weight: 400; }
  .days :global(.day-keys) { padding-top: 24px; }
  .btn[aria-pressed="true"] { color: var(--fg); background: var(--raised); }
  .stale, .none { margin: 12px 24px 0; color: var(--muted); }
  .link { border: 0; background: none; padding: 0; font: inherit; color: var(--fg); text-decoration: underline; cursor: default; }
  .day-rename { display: inline-flex; gap: 8px; align-items: center; }
  .day-rename input[type=text] { width: 24ch; padding: 4px 8px; border-radius: 6px; border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
</style>
