<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { onMount, setContext, tick, untrack } from "svelte";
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
  import { Representatives, compareSet, membersOf, openCompare, stackId, summary } from "../lib/stacks"; // stream E
  import { undo } from "../lib/undo";
  import { announce, usualKind } from "../lib/announce"; // stream F
  import Coverage from "../components/Coverage.svelte"; // stream E: E-A2
  import CullToggles from "../components/CullToggles.svelte"; // stream E2: Auto-advance (J3-10)
  import PickedClips from "../components/PickedClips.svelte"; // stream E2: J11-02
  import { cull as cullPrefs } from "../lib/cull.svelte"; // stream E2: Show latest
  // App mounts one DayView per day ({#key} on the path): a new day starts with its filter, bursts and
  // selection reset (R15); a tethered batch into this day reloads it in place (R7).
  let { stream, day }: { stream: Stream; day: LibDay } = $props();
  const path = untrack(() => day.path);

  let shots = $state<Shot[] | null>(app.dayCache.get(path) ?? null);
  const usual = $derived(usualKind(shots ?? []));
  setContext("usual-kind", () => usual); // stream F: tiles badge only the unusual format
  let loadError = $state<string | null>(null);
  /** Automatic verdicts by shot id: replaced as a whole by each analysis reply, never touched by marks. */
  let cull = $state<Record<string, Cull>>(app.cullCache.get(path) ?? {});
  let analysing = $state(false);
  /** stream E2 (J3-12): how far the analysis is, by stage ("focus", then "faces" in the background). */
  let progress = $state<{ focus: [number, number] | null; faces: [number, number] | null; ready: boolean }>({ focus: null, faces: null, ready: false });
  const facesPending = $derived(!!progress.faces && progress.faces[0] < progress.faces[1]);
  let readyTimer: ReturnType<typeof setTimeout> | undefined;
  function onProgress(stage: string, done: number, of: number) {
    const was = progress[stage === "faces" ? "faces" : "focus"];
    // Threads report out of order: an unfinished stage only moves forward (a finished one starts again).
    const next: [number, number] = was && was[1] === of && was[0] < of && was[0] > done ? was : [done, of];
    if (stage === "faces") progress.faces = next; else progress.focus = next;
    if (stage === "faces" && next[0] >= next[1]) {
      progress.ready = true;
      clearTimeout(readyTimer);
      readyTimer = setTimeout(() => (progress.ready = false), 4000);
    }
  }
  /** stream E: stacks you opened (by id), or all of them (Shift+S). */
  let expanded = $state<Set<string>>(new Set());
  let allOpen = $state(false);
  const reps = new Representatives();
  /** stream E: coverage list (E-A2) is re-checked after each analysis. */
  let coverageTick = $state(0);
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
    progress.focus = null;
    commands.cullDay(path)
      .then((c) => {
        if (gone || seq !== cullSeq) return;
        cull = Object.fromEntries(c.map((x) => [x.id, x]));
        app.cullCache.set(path, cull);
        // Stream F: the analysis's result is said once it's in (a screen reader can't see "Analysing…" go).
        const soft = c.filter((x) => x.blurry || x.misfire || x.eyes_closed || x.soft_face).length;
        announce(`Analysis done${soft ? `: ${soft} suggested reject${soft === 1 ? "" : "s"}` : ""}`);
        coverageTick++;
      })
      .catch(() => {}) // cancelled (a newer pass took over) or unreadable: the grid works without verdicts
      .finally(() => { if (!gone && seq === cullSeq) analysing = false; });
  }
  onMount(() => {
    load();
    analyse();
    // Faces are measured after the first pass: analyse again once they're in for this day.
    const off = events.cullFaces.listen(({ payload: p }) => { if (p === path) analyse(); });
    const offProgress = events.cullProgress.listen(({ payload: [d, stage, done, of] }) => { if (d === path && !gone) onProgress(stage, done, of); });
    return () => { gone = true; off.then((f) => f()); offProgress.then((f) => f()); clearTimeout(readyTimer); commands.cullCancel(path).catch(() => {}); app.dayCull = {}; };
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
      // stream E2: the loupe's list takes the new frames; with Show latest it moves to the newest.
      await tick();
      const vw = app.viewer;
      if (vw && frames.length && vw.list.some((x) => frames.some((f) => f.thumb === x.thumb))) {
        const cur = vw.list[vw.index];
        const at = cullPrefs.showLatest && app.tether?.running ? frames.length - 1 : Math.max(0, frames.findIndex((f) => f.thumb === cur?.thumb));
        app.viewer = { list: frames, index: at };
      }
      if (atBottom && main) { await tick(); main.scrollTo({ top: main.scrollHeight }); }
    });
  });

  // Automatic verdicts are suggestions: never a reject, never a pick (D3).
  const suggestedReject = (c?: Cull) => !!c && (c.blurry || c.misfire || c.eyes_closed || c.soft_face);
  // Filters on every frame; then (stream E) each stack shows one frame unless opened, in every filter
  // (J3-03: the same grouping rule everywhere). Stacks come with the shots (Rust groups them from shot
  // times): an analysis replying never regroups the grid (J3-01).
  const unfiltered = $derived.by(() => {
    if (!shots) return [];
    if (filter === "all") return shots;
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
  $effect(() => { app.dayCull = cull; });
  // Dust chip (stream DUST) narrows whatever filter is on to the photos showing dust.
  // The person filter (stream PEOPLE) narrows it too: "Picks with Maria".
  /** Every frame the filters let through: what the loupe steps through (J3-03). */
  const frames = $derived((dustOnly ? unfiltered.filter(dustHere) : unfiltered).filter((s) => people.matches(s)));
  /** stream E: the frames of each stack (whole day, any filter). */
  const stacks = $derived(membersOf(shots ?? []));
  const isOpen = (id: string) => allOpen || expanded.has(id);
  /** The shot shown for a closed stack: its representative if the filter lets it through, else its first frame that does. */
  const visible = $derived.by(() => {
    const shownFor = new Map<string, string>();
    for (const [id, m] of stacks) {
      if (isOpen(id)) continue;
      const r = reps.of(id, m, cull);
      const inFilter = frames.filter((s) => stackId(s) === id);
      const pick = inFilter.find((s) => s.thumb === r.thumb) ?? inFilter[0];
      if (pick) shownFor.set(id, pick.thumb);
    }
    return frames.filter((s) => { const id = stackId(s); return !id || isOpen(id) || shownFor.get(id) === s.thumb; });
  });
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
  const sel = useSelection(() => ordered, () => frames);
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
    void cs;
    const photos = all.filter((s) => s.kind !== "video").length;
    return { stacks: stacks.size, picks, rejects, suggested, left: all.length - picks - rejects, photos };
  });
  /** S: open or close the focused shot's stack; closing puts the selection on the frame that stands for it (J3-01). */
  function toggleStack(id: string | null) {
    if (!id) return false;
    const s = new Set(expanded);
    if (allOpen) { allOpen = false; for (const k of stacks.keys()) if (k !== id) s.delete(k); s.delete(id); }
    else if (s.has(id)) s.delete(id); else s.add(id);
    expanded = s;
    if (!isOpen(id)) {
      const m = stacks.get(id);
      const f = sel.focusShot();
      if (m && f && stackId(f) === id) { const r = reps.of(id, m, cull); tick().then(() => { if (ordered.some((x) => x.thumb === r.thumb)) { sel.only(r); sel.syncDom(true); } }); }
    }
  }
  /** stream E: a closed bracket's tile marks all its frames (J3-04); other stacks mark the frame shown. */
  function withBrackets(list: Shot[]): Shot[] {
    const out: Shot[] = [];
    for (const s of list) {
      const id = stackId(s);
      if (id && s.stack?.kind === "bracket" && !isOpen(id)) out.push(...(stacks.get(id) ?? [s]));
      else out.push(s);
    }
    return [...new Map(out.map((x) => [x.thumb, x])).values()];
  }
  /** The shots a stack command acts on: the selection, a closed stack's tile standing for all its frames. */
  function stackTargets(): Shot[] {
    const out: Shot[] = [];
    for (const s of sel.targets()) {
      const id = stackId(s);
      out.push(...(id && !isOpen(id) ? stacks.get(id) ?? [s] : [s]));
    }
    return [...new Map(out.map((x) => [x.thumb, x])).values()];
  }
  async function stackSelected() {
    const t = stackTargets().filter((s) => s.kind !== "video");
    if (t.length < 2) { app.showToast("Select two photos or more to stack them."); return; }
    const top = sel.focusShot() ?? t[0];
    try {
      const id = await commands.stackPhotos(t.map((s) => s.thumb), top.thumb);
      await load();
      analyse();
      app.showToast(`Stacked ${plural(t.length, "photo")}.`, false, ["Undo", () => { unstackShots(t, false); }]);
      void id;
    } catch (e) { app.showToast(String(e), true); }
  }
  async function unstackShots(t: Shot[], say = true) {
    if (!t.length) return;
    try {
      await commands.unstackPhotos(t.map((s) => s.thumb));
      await load();
      analyse();
      if (say) app.showToast(`${plural(t.length, "photo")} on ${t.length === 1 ? "its" : "their"} own now.`);
    } catch (e) { app.showToast(String(e), true); }
  }
  /** E-A6: the selection's exposure and white balance matched to the focused photo (style stays). */
  async function matchLook() {
    const t = stackTargets().filter((s) => s.kind !== "video");
    const ref = sel.focusShot();
    if (!ref || t.length < 2) { app.showToast("Select the photos to match, with the one to match them to focused."); return; }
    try {
      const m = await commands.matchSet(ref.thumb, t.filter((s) => s.thumb !== ref.thumb).map((s) => s.thumb));
      undo.push(`matched ${plural(m.length, "photo")} to ${ref.name}`, async () => { for (const x of m) await commands.saveEdit(x.path, x.before); }, async () => { for (const x of m) await commands.saveEdit(x.path, x.after); });
      app.showToast(`Matched exposure and white balance of ${plural(m.length, "photo")} to ${ref.name}.`, false, ["Undo", () => { undo.pop().catch(() => {}); }, "undo"]);
    } catch (e) { app.showToast(String(e), true); }
  }
  /** Stream AIEDIT: suggested edits waiting in this day (stale ones can't be applied: the crop changed). */
  const readySuggestions = $derived((shots ?? []).filter((s) => s.suggestion === "ready").length);
  /** "Apply all suggestions": each ready one merged into its photo's edit (crops kept), one undo step. */
  async function applyAllSuggestions() {
    try {
      const [done, stale] = await commands.applySuggestionsDay(path);
      const byPath = new Map((shots ?? []).map((s) => [s.thumb, s]));
      const mark = (ready: boolean) => { for (const a of done) { const s = byPath.get(a.file); if (s) { s.suggestion = ready ? "ready" : null; s.edited = true; } } };
      mark(false);
      const what = `${plural(done.length, "suggested edit")} applied`;
      undo.push(what, async () => {
        await commands.saveEdits(done.map((a) => [a.file, a.before]));
        for (const a of done) await commands.restoreSuggestion(a.file, a.suggestion);
        mark(true);
      }, async () => { await commands.applySuggestionsDay(path); mark(false); });
      app.showToast(`${what}${stale ? `; ${plural(stale, "stale one")} left (the crop changed since)` : ""}.`, false, ["Undo", () => { undo.pop().catch(() => {}); }, "undo"]);
      announce(what);
    } catch (e) { app.showToast(`Couldn't apply the suggestions: ${e}`, true); }
  }
  /** J3-05: every suggested reject in this filter, rejected as one undo step. */
  function rejectSuggested() {
    const list = frames.filter((s) => !marks.of(s).flag && suggestedReject(cull[s.id]));
    if (!list.length) return;
    app.confirm = {
      title: `Reject ${plural(list.length, "suggested reject")}?`,
      body: "Each has a reason on it (soft, a misfire, eyes closed, focus missed the face). They're flagged as rejects, nothing is deleted, and Undo takes them all back in one step.",
      items: [], go: `Reject ${plural(list.length, "photo")}`,
      onGo: () => {
        undo.group((n) => `Rejected ${plural(n, "photo")}`, () => { for (const s of list) marks.set(s, { flag: "reject" }).catch((e) => app.showToast(String(e), true)); });
        app.showToast(`Rejected ${plural(list.length, "photo")}`, false, ["Undo", () => { undo.pop().catch(() => {}); }, "undo"]);
      },
    };
  }
  // ---- your flags, stars and colour labels: lib/marks.svelte.ts (they need no analysis, R9) ----
  const inGrid = targetIn(() => ordered);
  /** A folder outside the library has nowhere to keep marks. */
  const target = () => day.outside ? [] : app.viewer || app.compare ? inGrid() : withBrackets(inGrid());
  onMount(() => bind({
    ...markKeys(target),
    bursts: () => { const f = sel.focusShot(); return toggleStack(f ? stackId(f) : null); },
    "bursts-all": () => { allOpen = !allOpen; expanded = new Set(); },
    stack: () => { if (day.outside || app.viewer) return false; stackSelected(); },
    unstack: () => { if (day.outside || app.viewer) return false; unstackShots(stackTargets().filter((s) => stackId(s))); },
    compare: () => { if (app.viewer || app.compare) return false; const f = sel.focusShot(); return openCompare(compareSet(f, stackTargets(), shots ?? []), f); },
    survey: () => { if (app.viewer || app.compare) return false; const f = sel.focusShot(); return openCompare(compareSet(f, stackTargets(), shots ?? []), f, true); },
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
  {#if shots?.length}<span class="meta num progress" id="day-counts">{#if counts.stacks}{plural(counts.stacks, "stack")} · {/if}<button type="button" class="link" id="count-left" onclick={() => (filter = "unflagged")} title="Photos without a flag yet (every frame of every stack)">{fmtN(counts.left)} left</button> · <button type="button" class="link" onclick={() => (filter = "picks")}>{plural(counts.picks, "pick")}</button> · <button type="button" class="link" onclick={() => (filter = "rejects")}>{plural(counts.rejects, "reject")}</button></span>{/if}
  {#if analysing}<span class="meta num" id="cull-progress">{progress.focus && progress.focus[1] ? `Analysing: checking focus ${fmtN(progress.focus[0])} of ${fmtN(progress.focus[1])}` : "Analysing…"}</span>
  {:else if facesPending && progress.faces}<span class="meta num" id="cull-progress" data-stage="faces">Checking faces {fmtN(progress.faces[0])} of {fmtN(progress.faces[1])}</span>
  {:else if progress.ready}<span class="meta" id="cull-progress" data-stage="ready">Hints ready</span>{/if}
  <span class="spacer"></span>
  {#if shots?.length}
    <div class="seg" role="group" aria-label="Show">
      {#each FILTERS.filter(([v]) => v !== "suggested" || counts.suggested || filter === v) as [v, t] (v)}<button type="button" data-filter={v} aria-pressed={filter === v} onclick={() => (filter = v)}>{t}{#if v === "suggested"}{" "}<span class="num">{fmtN(counts.suggested)}</span>{#if facesPending}<span class="pending" title="Closed eyes and missed focus on faces are still being checked: this list may grow"> (faces still being checked)</span>{/if}{/if}</button>{/each}
    </div>
    {#if filter === "rejects" && counts.rejects && !day.outside}<button class="btn ghost" id="trash-rejects" type="button" onclick={trashRejects}>Move {plural(counts.rejects, "reject")} to {platform === "mac" ? "Trash" : "Recycle Bin"}…</button>{/if}
    <button class="btn ghost" id="dust-filter" type="button" aria-pressed={dustOnly} disabled={dustBusy} onclick={toggleDust}>{dustBusy ? "Finding dust…" : dust && dustOnly ? `Dust · ${dust.photos.size}` : "Dust"}</button>
    {#if dustOnly && dust?.photos.size}<button class="btn ghost" id="dust-remove-day" type="button" disabled={dustBusy} onclick={removeDustDay}>Remove dust</button>{/if}
    {#if counts.stacks}<button class="btn ghost" type="button" id="stacks-all" aria-pressed={allOpen} onclick={() => { allOpen = !allOpen; expanded = new Set(); }} title={`Open every stack (${kbd("bursts-all")}); ${kbd("bursts")} opens the selected one`}>{allOpen ? "Close stacks" : "Open stacks"} <kbd>{kbd("bursts-all")}</kbd></button>{/if}
    {#if readySuggestions && !day.outside}<button class="btn ghost" id="apply-suggestions" type="button" onclick={applyAllSuggestions} title="Apply every suggested edit of this day (your crops stay; one Undo takes them all back)">Apply all suggestions · {fmtN(readySuggestions)}</button>{/if}<!-- stream AIEDIT -->
    {#if filter === "suggested" && counts.suggested && !day.outside}<button class="btn ghost" id="reject-suggested" type="button" onclick={rejectSuggested}>Reject these {fmtN(counts.suggested)}…</button>{/if}
    {#if !day.outside && stream === "photos"}<button class="btn ghost" id="compare-btn" type="button" onclick={() => { const f = sel.focusShot(); openCompare(compareSet(f, stackTargets(), shots ?? []), f); }} title="Compare the selected stack or photos side by side">Compare <kbd>{kbd("compare")}</kbd></button>
      <Coverage day={day.path} tick={coverageTick} />
      <CullToggles />
      {#if sel.targets().length > 1}<button class="btn ghost" id="match-look" type="button" onclick={matchLook} title="Give the selected photos the exposure and white balance of the focused one (their contrast, colour and crop stay)">Match exposure & WB</button>{/if}{/if}
  {/if}
  {#if stream === "videos" && !day.outside && shots?.length}<PickedClips picks={(shots ?? []).filter((s) => s.kind === "video" && marks.of(s).flag === "pick")} />{/if}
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
    {#if shots.length && counts.photos && !counts.left && filter === "all"}
      <p class="done" id="day-done" role="status"><b>Day done.</b> All {plural(shots.length, stream === "videos" ? "clip" : "photo")} reviewed · {plural(counts.picks, "pick")} · {plural(counts.rejects, "reject")}. {#if !day.outside && stream === "photos"}Picks go into the Lightroom sidecars beside each RAW (JPEG-only photos keep theirs in Siftshot). Already in Lightroom? Select them there and choose Metadata › Read Metadata from Files.{/if}
        <button class="link" type="button" onclick={() => (filter = "picks")}>Show picks</button></p>
    {/if}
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
          {@const id = stackId(s)}
          {@const m = id ? stacks.get(id) ?? [] : []}
          <Tile shot={s} {sel} marks={day.outside ? null : marks.of(s)}
            verdict={c ?? null} stack={id && (!isOpen(id) || m[0]?.thumb === s.thumb) ? { open: isOpen(id), text: summary(m), size: m.length, hidden: !isOpen(id) && m.some((x) => x.thumb !== s.thumb && cull[x.id]?.best && cull[x.id]?.suggested) } : null}
            instack={!!id && isOpen(id)} onexpand={() => toggleStack(id)}
            oncontextmenu={(e) => shotMenu(e, s, shots ?? [], { inDay: true })} />
        {/each}
      </Grid>
    {/each}
    <KeyHints class="day-keys" items={["move", ...(app.tether?.running ? ["new-segment", ["open", 1]] : [["open", 0]]) as (string | [string, number])[], "pick", "reject", "unflag", "rate", "label", "bursts", "compare", "undo", "help"]} />
  </div>
{/if}

<style>
  .days { padding: 14px 24px 24px; }
  .days.tethered { padding-bottom: 90px; } /* room for the tether bar */
  .segment-head { display: flex; align-items: center; gap: 10px; margin: 22px 0 10px; }
  .segment-head:first-child { margin-top: 4px; }
  .segment-head .num { font: 600 var(--step-1) var(--font-display); color: var(--accent-text); min-width: 2ch; }
  .sub { color: var(--muted); font-weight: 400; }
  /* Stream F (J13-09, J3-10): the hint bar stays on screen at the bottom of the pane, not after the last tile. */
  .days :global(.day-keys) { position: sticky; bottom: 0; z-index: 3; margin: 24px -24px -24px; padding: 8px 24px; background: var(--bg); border-top: 1px solid var(--line); }
  .days.tethered :global(.day-keys) { position: static; } /* the tether bar floats there */
  .btn[aria-pressed="true"] { color: var(--fg); background: var(--raised); }
  .stale, .none { margin: 12px 24px 0; color: var(--muted); }
  .done { margin: 4px 0 14px; padding: 10px 14px; border-radius: var(--r2); background: var(--raised); }
  .progress .link { color: inherit; text-decoration: none; }
  .progress .link:hover { text-decoration: underline; }
  .link { border: 0; background: none; padding: 0; font: inherit; color: var(--fg); text-decoration: underline; cursor: default; }
  .day-rename { display: inline-flex; gap: 8px; align-items: center; }
  .day-rename input[type=text] { width: 24ch; padding: 4px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
</style>
