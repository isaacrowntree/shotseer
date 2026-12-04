<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { onResize } from "../lib/observe";
  import { onMount, setContext, tick, untrack } from "svelte";
  import { app } from "../lib/state.svelte";
  import { say, problemText } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys, targetIn } from "../lib/marks.svelte";
  import { useSelection } from "../lib/selection.svelte"; // stream A2 (named hunk): selection, D1
  import KeyHints from "../components/KeyHints.svelte";
  import { commands, events } from "../lib/bindings";
  import { dayName, fmtBytes, fmtN, kbd, os, plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import Icon from "../components/Icon.svelte";
  import SegmentName from "../components/SegmentName.svelte";
  import PersonChip from "../components/PersonChip.svelte"; // stream PEOPLE
  import { people } from "../lib/people.svelte";
  import { shotMenu, openMenu, menu, type MenuItem } from "../lib/menu.svelte"; // stream G (named hunk): the photo menu; Safelight: the Deliver menu
  import { looks } from "../lib/looks.svelte"; // stream UICLUB
  import { stampOf } from "../lib/editstamps.svelte";
  import type { Cull, LibDay, Segment, Shot, Stream } from "../lib/types";
  import { Representatives, compareSet, membersOf, openCompare, stackId, summary } from "../lib/stacks"; // stream E
  import { undo } from "../lib/undo";
  import { announce, usualKind } from "../lib/announce"; // stream F
  import Coverage from "../components/Coverage.svelte"; // stream E: E-A2
  import CullToggles from "../components/CullToggles.svelte"; // stream E2: Auto-advance (J3-10)
  import PickedClips from "../components/PickedClips.svelte"; // stream E2: J11-02
  import { cull as cullPrefs } from "../lib/cull.svelte"; // stream E2: Show latest
  import Moment, { type MomentStat } from "../components/Moment.svelte"; // Safelight: the day done is a moment
  import { thumbUrl } from "../lib/api";
  import FlagFilter from "../components/FlagFilter.svelte"; // the Show toolbar, shared with the month view
  import { FILTERS, passes, type Filter } from "../lib/flagfilter";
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
  let filter = $state<Filter>("all");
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
    } catch (e) { say.fail("find dust", e); dustOnly = false; } finally { dustBusy = false; }
  }
  async function removeDustDay() {
    dustBusy = true;
    try {
      const r = await commands.removeDustDay(day.path);
      say.note(`Removed dust from ${plural(r.filter((x) => x.spots).length, "photo")}`);
    } catch (e) { say.fail("remove dust", e); } finally { dustBusy = false; }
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
  // A link to this day while it's on screen: read the folder again.
  let reloads = untrack(() => app.dayReload);
  $effect(() => { const r = app.dayReload; if (r !== reloads) { reloads = r; untrack(() => load()); } });
  async function load() {
    const seq = ++loadSeq;
    try {
      const fresh = await app.loadDay(path);
      if (gone || seq !== loadSeq) return;
      shots = merge(shots, fresh);
      loadError = null;
    } catch (e) {
      if (gone || seq !== loadSeq) return;
      loadError = problemText(e); // Rust names the folder and what to do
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
    // Faces are measured after the first pass: analyse again once they're in for this day.
    const off = events.cullFaces.listen(({ payload: p }) => { if (p === path) analyse(); });
    const offProgress = events.cullProgress.listen(({ payload: [d, stage, done, of] }) => { if (d === path && !gone) onProgress(stage, done, of); });
    // The analysis starts once both are listening: registering is asynchronous, and the first "0 of 9" (or
    // a whole fast pass, measured in parallel) would otherwise go by unheard.
    Promise.all([off, offProgress]).then(() => { if (!gone) analyse(); }, () => { if (!gone) analyse(); });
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

  // The photos stay still when the day bar above them changes height (a progress line, a rename field):
  // WebKit has no scroll anchoring, so the scroll moves by the same amount, unless you're at the top.
  let dayBar = $state<HTMLElement>();
  $effect(() => {
    const bar = dayBar;
    const main = bar?.closest("#main") as HTMLElement | null;
    if (!bar || !main) return;
    let h = bar.offsetHeight;
    // Measured on the next frame, before it's painted (lib/observe), so the photos never visibly jump.
    return onResize([bar], () => {
      const now = bar.offsetHeight;
      const d = now - h;
      h = now;
      if (d && main.scrollTop > 0) main.scrollTop += d;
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
    return shots.filter((s) => passes(filter, s, marks.of(s), suggestedReject(cull[s.id])));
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
    } catch (e) { say.fail("rename the segment", e); }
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
    if (t.length < 2) { say.note("Select two photos or more to stack them."); return; }
    const top = sel.focusShot() ?? t[0];
    try {
      const id = await commands.stackPhotos(t.map((s) => s.thumb), top.thumb);
      await load();
      analyse();
      say.note(`Stacked ${plural(t.length, "photo")}.`, { label: "Undo", run: () => unstackShots(t, false) }); // not on the undo stack: no key
      void id;
    } catch (e) { say.fail("stack the photos", e); }
  }
  async function unstackShots(t: Shot[], tell = true) {
    if (!t.length) return;
    try {
      await commands.unstackPhotos(t.map((s) => s.thumb));
      await load();
      analyse();
      if (tell) say.note(`${plural(t.length, "photo")} on ${t.length === 1 ? "its" : "their"} own now.`);
    } catch (e) { say.fail("unstack the photos", e); }
  }
  /** E-A6: the selection's exposure and white balance matched to the focused photo (style stays). */
  async function matchLook() {
    const t = stackTargets().filter((s) => s.kind !== "video");
    const ref = sel.focusShot();
    if (!ref || t.length < 2) { say.note("Select the photos to match, with the one to match them to focused."); return; }
    try {
      const m = await commands.matchSet(ref.thumb, t.filter((s) => s.thumb !== ref.thumb).map((s) => s.thumb));
      undo.push(`matched ${plural(m.length, "photo")} to ${ref.name}`, async () => { for (const x of m) await commands.saveEdit(x.path, x.before); }, async () => { for (const x of m) await commands.saveEdit(x.path, x.after); });
      say.done(`Matched exposure and white balance of ${plural(m.length, "photo")} to ${ref.name}.`, () => { undo.pop().catch(() => {}); });
    } catch (e) { say.fail("match the photos", e); }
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
      say.done(`${what}${stale ? `; ${plural(stale, "stale one")} left (the crop changed since)` : ""}.`, () => { undo.pop().catch(() => {}); });
      announce(what);
    } catch (e) { say.fail("apply the suggestions", e); }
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
        undo.group((n) => `Rejected ${plural(n, "photo")}`, () => { for (const s of list) marks.set(s, { flag: "reject" }).catch(() => {}); /* set says its own failure */ });
        say.done(`Rejected ${plural(list.length, "photo")}`, () => { undo.pop().catch(() => {}); });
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
      say.note(`Renamed to ${d.name}. Flags, keywords, edits${app.settings?.lightroom_none ? "" : " and Lightroom"} follow.`);
      app.showDay(stream, d);
    } catch (e) { say.fail("rename the day", e); } finally { renameBusy = false; }
  }
  // ---- Move rejects to the Trash (stream SAFE-DATA, named hunk, J9-05): a button and a confirm,
  // never a key (D4); the OS Trash / Recycle Bin, with Put back.
  async function trashRejects() {
    try {
      const [n, files, bytes] = await commands.rejectsToTrashPreview(path);
      if (!n) return;
      app.confirm = {
        title: `Move ${plural(n, "reject")} to the ${os.trash}?`,
        body: `${fmtN(files)} files (${fmtBytes(bytes)}): each shot's RAW, JPEG and sidecar. Nothing is deleted for good: Put back (here, or in the ${os.trash}) brings them back with their flags and edits. If Lightroom has them, it will show them as missing.`,
        items: [{ k: "From", v: [path] }],
        go: `Move to ${os.trash}`,
        onGo: async () => {
          try {
            const r = await commands.rejectsToTrash(path);
            await load();
            const log = r.log;
            const putBack = async () => {
              try {
                const [back, errs] = await commands.putBack(log!);
                await load();
                if (errs.length) say.problem(`Put back ${fmtN(back)} files; ${errs.length} couldn't be: ${errs[0][1]}`);
                else say.note(`Put back ${fmtN(back)} files.`);
              } catch (e) { say.fail("put the files back", e); }
            };
            const action = log ? { label: "Put back", run: putBack } : undefined;
            if (r.errors.length) say.problem(`Moved ${fmtN(r.files)} files; ${r.errors.length} stayed: ${r.errors[0][1]}`, action);
            else if (action) say.offer(`Moved ${plural(r.shots, "reject")} (${fmtBytes(r.bytes)}) to the ${os.trash}.`, action.label, action.run);
            else say.note(`Moved ${plural(r.shots, "reject")} (${fmtBytes(r.bytes)}) to the ${os.trash}.`);
          } catch (e) { say.fail(`move the rejects to the ${os.trash}`, e); }
        },
      };
    } catch (e) { say.fail(`move the rejects to the ${os.trash}`, e); }
  }
  // ---- Write this day's Lightroom sidecars (stream SAFE-DATA, named hunk, J6-04): preview first.
  // stream PUBLISH: the day's picks and the selection (each shot's main file: the RAW of a RAW+JPEG).
  function openPublish() {
    const photo = (s: Shot) => s.kind !== "video";
    app.publishOpen = {
      title: dn.event || dn.date,
      picks: (shots ?? []).filter((s) => photo(s) && s.flag === "pick").map((s) => s.thumb),
      selected: sel.targets().filter(photo).map((s) => s.thumb),
      // stream UICLUB: "What to send" defaults to the JPEG with your edits when any chosen photo has one.
      edited: (shots ?? []).filter((s) => photo(s) && (s.edited || !!stampOf(s))).map((s) => s.thumb),
    };
  }
  // stream D (named hunk): the Export sheet for the day's picks or the selection (J5-03).
  function openExport() {
    const photo = (s: Shot) => s.kind !== "video";
    const selected = sel.targets().filter(photo).map((s) => s.view);
    const picks = (shots ?? []).filter((s) => photo(s) && marks.of(s).flag === "pick").map((s) => s.view);
    if (!selected.length && !picks.length) { say.note("Select photos or pick some to export (clips can't be exported here)."); return; }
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
      if (!p.create && !p.update && !p.from_lightroom) { say.note(`Lightroom's sidecars for this day are up to date.${lines.length ? " " + lines.join("; ") + "." : ""}`); return; }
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
            if (errs.length) say.problem(`${done}; ${errs.length} failed: ${errs[0][0].split(/[\\/]/).pop()}: ${errs[0][1]}`);
            else say.note(`${done}.`);
          } catch (e) { say.fail("write the Lightroom sidecars", e); }
        },
      };
    } catch (e) { say.fail("read this day's Lightroom sidecars", e); }
  }
  function renameKey(e: KeyboardEvent) {
    if (e.key === "Enter") { e.preventDefault(); saveRename(); }
    else if (e.key === "Escape") { e.preventDefault(); renaming = false; }
  }
  $effect(() => { if (shots) perfMark("view:day", { shots: shots.length }); }); // perf trace (lib/perf.ts)

  // ---- Safelight: the day's header as numerals ("8" big, "Saturday / November 2026" beside it) and the
  // day done as a moment: what you kept, and the next step.
  const date = $derived(dn.iso ? new Date(dn.iso + "T00:00:00") : null);
  const dayNum = $derived(date ? date.getDate() : null);
  const weekday = $derived(date ? date.toLocaleDateString(undefined, { weekday: "long" }) : "");
  const monthYear = $derived(date ? date.toLocaleDateString(undefined, { month: "long", year: "numeric" }) : "");
  /** Counts keep their width as they change (tabular figures, as wide as the day's total): no reflow. */
  const digits = $derived(`${Math.max(1, fmtN(shots?.length ?? 0).length)}ch`);
  let doneHidden = $state(false);
  /** The day is done: every photo flagged, the whole day in view, nothing over it (loupe, Compare). */
  const dayDoneNow = $derived(!!shots?.length && counts.photos > 0 && !counts.left && filter === "all" && !doneHidden && !app.viewer && !app.compare);
  $effect(() => { if (counts.left) doneHidden = false; }); // shown again the next time the day is done
  // A bulk flag's Undo toast comes first: the Moment waits until it's gone (it would hide the way back).
  // Any message still waiting on you (Undo, Put back) holds the card back until it goes.
  const undoShowing = $derived(!!say.current?.action && (say.current.tone === "done" || say.current.tone === "offer"));
  let dayDone = $state(false);
  $effect(() => { if (!dayDoneNow) dayDone = false; else if (!undoShowing) dayDone = true; });
  const picked = $derived((shots ?? []).filter((s) => marks.of(s).flag === "pick"));
  const pickedPhotos = $derived(picked.filter((s) => s.kind !== "video"));
  /** The pick shown on the card: your highest rated, then the one the analysis suggested, then the first. */
  const cover = $derived([...picked].sort((a, b) => (marks.of(b).rating - marks.of(a).rating) || (+!!cull[b.id]?.suggested - +!!cull[a.id]?.suggested))[0] ?? null);
  /** Close calls (E-A4) you let go: good frames the keep-about-N cut dropped by a little. */
  const closeList = $derived((shots ?? []).filter((s) => cull[s.id]?.close_call && marks.of(s).flag !== "pick"));
  const closeCalls = $derived(closeList.length);
  const doneStats = $derived.by((): MomentStat[] => {
    const n = shots?.length ?? 0;
    // Nothing kept: no keep rate to show off, only what was looked at.
    if (!counts.picks) return [{ value: fmtN(counts.rejects), label: "rejected", tone: "muted" }];
    const out: MomentStat[] = [
      { value: fmtN(counts.picks), label: "kept", tone: "accent" },
      { value: n ? String(Math.round((counts.picks / n) * 100)) : "0", unit: "%", label: "keep rate" },
      { value: fmtN(counts.rejects), label: "rejected", tone: "muted" },
    ];
    const edited = picked.filter((s) => s.edited || !!stampOf(s)).length;
    if (edited) out.push({ value: fmtN(edited), label: edited === 1 ? "pick edited" : "picks edited" });
    return out;
  });
  /** The sentence says what the numbers can't (never the counts again). */
  const doneBody = $derived(!counts.picks ? "Nothing kept from this day."
    : closeCalls ? `${closeCalls === 1 ? "One close call" : "A few close calls"} went the other way: worth a second look before you deliver.`
    : "Every frame has your call on it.");
  const doneHeadline = $derived(!counts.picks ? `All ${fmtN(shots?.length ?? 0)} looked at.` : weekday ? `${weekday} is done.` : "This day is done.");
  /** The close calls you let go, side by side (Survey), or the one in the loupe. */
  function reviewCloseCalls() {
    const list = closeList;
    if (!list.length) return;
    doneHidden = true;
    if (list.length === 1) { app.viewer = { list, index: 0 }; return; }
    openCompare(list, null, true);
  }
  /** The next day in the library (by date), if there is one. */
  const nextDay = $derived.by(() => {
    if (day.outside) return null;
    const list = [...app.lib[stream]].sort((a, b) => a.name.localeCompare(b.name));
    const i = list.findIndex((x) => x.path === day.path);
    return i >= 0 ? list[i + 1] ?? null : null;
  });
  /** Edit on the picks: the loupe opens on the first in Edit, stepping through the picks only. */
  function editPicks() {
    const list = pickedPhotos;
    if (!list.length) return;
    app.openView = "edit";
    app.viewer = { list, index: 0 };
  }
  // ---- Deliver (Safelight): Export, Publish, Look, Lightroom sidecars and the folder, one menu (the
  // right-click menu's component: arrows, Enter, Esc), so the toolbar keeps to the day's own work.
  let deliverBtn = $state<HTMLButtonElement>();
  let deliverOpen = $state(false);
  const deliverItems = $derived.by((): MenuItem[] => {
    const photos = stream === "photos";
    const items: MenuItem[] = [];
    if (photos && shots?.length) items.push({ id: "export", label: "Export…", keys: kbd("export"), run: openExport });
    if (photos && !day.outside && shots?.length) items.push({ id: "publish", label: "Publish…", run: openPublish });
    if (photos && !day.outside) {
      const t = sel.targets().filter((s) => s.kind !== "video");
      items.push({ id: "look", label: t.length ? `Look… (${plural(t.length, "photo")})` : "Look… (select photos first)", keys: kbd("apply-look"), disabled: !t.length, run: () => looks.show(sel.targets()) });
      items.push({ id: "sidecars", label: "Lightroom sidecars…", run: writeSidecars });
    }
    if (items.length) items.push("sep");
    items.push({ id: "open-folder", label: "Open folder", run: () => commands.openPath(path) });
    return items;
  });
  function openDeliver() {
    if (!deliverBtn) return;
    const r = deliverBtn.getBoundingClientRect();
    openMenu({ preventDefault() {}, stopPropagation() {}, clientX: r.left, clientY: r.bottom + 4 } as unknown as MouseEvent, deliverItems);
    deliverOpen = true;
  }
  // Closed with Esc (or a click elsewhere): the focus comes back to the button, not to nowhere.
  $effect(() => {
    if (!deliverOpen || menu.items.length) return;
    deliverOpen = false;
    const a = document.activeElement;
    if (!a || a === document.body) deliverBtn?.focus();
  });
  /** The day's one amber control: the next step, once there is one (every photo flagged, picks to edit). */
  const nextStep = $derived(!day.outside && stream === "photos" && !!shots?.length && !counts.left && pickedPhotos.length > 0);
</script>

<div class="toolbar day-bar" bind:this={dayBar}>
  <div class="row head">
  <button class="btn ghost" type="button" onclick={() => app.showLibrary(stream)}><Icon name="back" /> All days</button>
  {#if renaming}
    <span class="day-rename" id="day-rename"><input id="day-rename-input" type="text" placeholder="Name of the day" bind:value={newName} onkeydown={renameKey} disabled={renameBusy} aria-label="Name of the day" />
      {#if stream === "photos"}<label class="hint"><input type="checkbox" bind:checked={alsoClips} /> Clips' day too</label>{/if}
      <button class="btn primary" type="button" id="day-rename-save" disabled={renameBusy} onclick={saveRename}>Rename</button>
      <button class="btn ghost" type="button" disabled={renameBusy} onclick={() => (renaming = false)}>Cancel</button></span>
  {:else}
  {#if date}
    <h1 class="dated" aria-label={dn.event ? `${dn.event}, ${dn.date}` : dn.date}><span class="dnum num">{dayNum}</span><span class="dwm"><span>{weekday}</span><span>{monthYear}</span></span>{#if dn.event}<span class="ev">{dn.event}</span>{/if}</h1>
  {:else}
    <h1>{dn.event || dn.date}</h1>
  {/if}
  {#if !day.outside && dn.iso}<button class="btn ghost small" type="button" id="day-rename-btn" onclick={startRename} title="Rename this day: everything you did to its photos follows">Rename…</button>{/if}
  {/if}
  {#if day.outside || !shots?.length}<span class="meta num">{day.outside ? `${plural(shots?.length ?? 0, stream === "videos" ? "clip" : "photo")} · not in your library` : plural(day.shots, stream === "videos" ? "clip" : "photo")}</span>{/if}
  {#if shots?.length}
    <!-- Safelight: left, picks and rejects as big tabular numerals with small labels; the dots sit between them, never after the last. -->
    <span class="num counts" id="day-counts" style:--digits={digits} title={plural(shots.length, stream === "videos" ? "clip" : "photo")}>
      {#if counts.stacks}<span class="cl">{plural(counts.stacks, "stack")}</span><span class="sep" aria-hidden="true">·</span>{/if}
      <button type="button" class="count" id="count-left" onclick={() => (filter = "unflagged")} title="Photos without a flag yet (every frame of every stack)"><b class="cn">{fmtN(counts.left)}</b> left</button>
      <span class="sep" aria-hidden="true">·</span>
      <button type="button" class="count" id="count-picks" onclick={() => (filter = "picks")}><b class="cn" class:kept={counts.picks > 0}>{fmtN(counts.picks)}</b> {counts.picks === 1 ? "pick" : "picks"}</button>
      <span class="sep" aria-hidden="true">·</span>
      <button type="button" class="count" id="count-rejects" onclick={() => (filter = "rejects")}><b class="cn">{fmtN(counts.rejects)}</b> {counts.rejects === 1 ? "reject" : "rejects"}</button>
    </span>
  {/if}
  {#if analysing}<span class="meta num" id="cull-progress">{progress.focus && progress.focus[1] ? `Analysing: checking focus ${fmtN(progress.focus[0])} of ${fmtN(progress.focus[1])}` : "Analysing…"}</span>
  {:else if facesPending && progress.faces}<span class="meta num" id="cull-progress" data-stage="faces">Checking faces {fmtN(progress.faces[0])} of {fmtN(progress.faces[1])}</span>
  {:else if progress.ready}<span class="meta" id="cull-progress" data-stage="ready">Hints ready</span>{/if}
  <span class="spacer"></span>
  {#if nextStep}<button class="btn primary" type="button" id="day-edit-picks" onclick={editPicks} title="Every photo has a flag: edit the picks (the loupe steps through them only)">Edit the {fmtN(pickedPhotos.length)}</button>{/if}
  <Zoom /><!-- Safelight: the tile size sits with the day, so the view row below never wraps to a third -->
  {#if deliverItems.length > 1}
    <button class="btn ghost" type="button" id="deliver-btn" bind:this={deliverBtn} aria-haspopup="menu" aria-expanded={deliverOpen} onclick={openDeliver}
      title="Export, publish, apply a look, Lightroom sidecars, the day's folder">Deliver <span class="caret" aria-hidden="true">▾</span></button>
  {:else}
    <button class="btn ghost" type="button" onclick={() => commands.openPath(path)}>Open folder</button>
  {/if}
  </div>
  {#if shots?.length || stream === "photos"}
  <div class="row tools">
  {#if shots?.length}
    <FlagFilter bind:value={filter} suggested={{ count: counts.suggested, pending: facesPending }} />
    {#if filter === "rejects" && counts.rejects && !day.outside}<button class="btn ghost" id="trash-rejects" type="button" onclick={trashRejects}>Move {plural(counts.rejects, "reject")} to {os.trash}…</button>{/if}
    <button class="btn ghost" id="dust-filter" type="button" aria-pressed={dustOnly} disabled={dustBusy} onclick={toggleDust}><span class="num">{dustBusy ? "Finding dust…" : dust && dustOnly ? `Dust · ${dust.photos.size}` : "Dust"}</span></button>
    {#if dustOnly && dust?.photos.size}<button class="btn ghost" id="dust-remove-day" type="button" disabled={dustBusy} onclick={removeDustDay}>Remove dust</button>{/if}
    {#if counts.stacks}<button class="btn ghost" type="button" id="stacks-all" aria-pressed={allOpen} onclick={() => { allOpen = !allOpen; expanded = new Set(); }} title={`Open every stack (${kbd("bursts-all")}); ${kbd("bursts")} opens the selected one`}>{allOpen ? "Close stacks" : "Open stacks"} <kbd>{kbd("bursts-all")}</kbd></button>{/if}
    {#if readySuggestions && !day.outside}<button class="btn ghost" id="apply-suggestions" type="button" onclick={applyAllSuggestions} title="Apply every suggested edit of this day (your crops stay; one Undo takes them all back)">Apply all suggestions · <span class="num">{fmtN(readySuggestions)}</span></button>{/if}<!-- stream AIEDIT -->
    {#if filter === "suggested" && counts.suggested && !day.outside}<button class="btn ghost" id="reject-suggested" type="button" onclick={rejectSuggested}>Reject these <span class="num">{fmtN(counts.suggested)}</span>…</button>{/if}
    {#if !day.outside && stream === "photos"}<button class="btn ghost" id="compare-btn" type="button" onclick={() => { const f = sel.focusShot(); openCompare(compareSet(f, stackTargets(), shots ?? []), f); }} title="Compare the selected stack or photos side by side">Compare <kbd>{kbd("compare")}</kbd></button>
      <Coverage day={day.path} tick={coverageTick} />
      <CullToggles />
      {#if sel.targets().length > 1}<button class="btn ghost" id="match-look" type="button" onclick={matchLook} title="Give the selected photos the exposure and white balance of the focused one (their contrast, colour and crop stay)">Match exposure & WB</button>{/if}{/if}
  {/if}
  {#if stream === "videos" && !day.outside && shots?.length}<PickedClips picks={(shots ?? []).filter((s) => s.kind === "video" && marks.of(s).flag === "pick")} />{/if}
  {#if stream === "photos"}<PersonChip />{/if}
  </div>
  {/if}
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

{#if dayDone && shots}
  <!-- Safelight: the day done is a Moment pinned over the day (held while a bulk flag's Undo toast is up). -->
  {#snippet coverPick()}
    {#if cover}<img src={thumbUrl(cover.thumb, 480)} alt={`${cover.name}, one of your picks`} decoding="async" draggable="false" />{/if}
  {/snippet}
  <Moment id="day-done" pinned onclose={() => (doneHidden = true)} icon={counts.picks ? "done" : "none"} headline={doneHeadline} body={doneBody} stats={doneStats}
    media={cover ? coverPick : undefined}>
    {#snippet note()}
      {#if !day.outside && stream === "photos" && counts.picks}<p>Your picks reach Lightroom through the sidecars beside each RAW (Deliver › Lightroom sidecars…).</p>{/if}
    {/snippet}
    {#if !day.outside && stream === "photos" && pickedPhotos.length}<button class="btn primary big" type="button" id="day-done-edit" onclick={editPicks}>Edit the {fmtN(pickedPhotos.length)}</button>
    {:else if counts.picks}<button class="btn primary big" type="button" onclick={() => { doneHidden = true; filter = "picks"; }}>Show picks</button>{/if}
    {#if closeCalls}<button class={counts.picks ? "btn big" : "btn primary big"} type="button" id="day-done-close-calls" onclick={reviewCloseCalls}
      title={closeCalls > 1 ? "Side by side (Survey): good frames the keep-about-N cut dropped by a little" : "A good frame the keep-about-N cut dropped by a little"}>Review {plural(closeCalls, "close call")}</button>{/if}
    {#if !day.outside && stream === "photos" && counts.picks}<button class="btn big" type="button" id="day-done-publish" onclick={() => { doneHidden = true; openPublish(); }}>Publish…</button>{/if}
    {#if nextDay}<button class={counts.picks || closeCalls ? "btn big" : "btn primary big"} type="button" id="day-done-next" title={dayName(nextDay.name).date} onclick={() => app.showDay(stream, nextDay!)}>Next day <span aria-hidden="true">→</span></button>{/if}
    <button class="btn ghost big" type="button" id="day-done-close" onclick={() => (doneHidden = true)}>Close</button>
  </Moment>
{/if}

<style>
  .days { padding: 14px 24px 24px; }
  .days.tethered { padding-bottom: 90px; } /* room for the tether bar */
  .segment-head { display: flex; align-items: center; gap: 10px; margin: 22px 0 10px; }
  .segment-head:first-child { margin-top: 4px; }
  .segment-head .num { font: 600 var(--step-1) var(--font-display); color: var(--accent-text); min-width: 2ch; }
  /* Safelight: the date as a numeral, the weekday and month beside it, then the day's name. */
  .dated { display: inline-flex; align-items: center; gap: 10px; }
  .dnum { font: 700 var(--step-3)/1 var(--font-display); letter-spacing: -0.03em; font-variant-numeric: tabular-nums; min-width: 2ch; text-align: right; }
  .dwm { display: grid; font: 500 var(--step--1)/1.2 var(--font-ui); color: var(--muted); }
  .dwm span:first-child { color: var(--fg); font-weight: 600; }
  .ev { margin-left: 4px; }
  /* Two rows by purpose: the day (who, how far, the next step, Deliver), then how you look at it. */
  .day-bar { flex-direction: column; align-items: stretch; gap: 10px; }
  .day-bar .row { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; min-width: 0; }
  /* The day's own row never wraps: a progress line appearing mid-cull must not push the photos down. */
  .day-bar .row.head { flex-wrap: nowrap; }
  .day-bar .row.head > :is(h1, #cull-progress) { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .day-bar .row.head > #cull-progress { flex: 0 1 auto; }
  .day-bar .tools { gap: 4px 6px; }
  .day-bar .tools > .btn.ghost, .day-bar .tools :global(.btn.ghost) { padding-inline: 10px; }
  .counts { display: inline-flex; align-items: baseline; gap: 10px; color: var(--muted); }
  .counts .count, .counts .cl { font-size: var(--step--1); }
  .counts .sep { color: var(--faint); }
  .counts .count { border: 0; background: none; padding: 2px 4px; margin: 0 -4px; border-radius: var(--r1); font-family: inherit; color: inherit; cursor: default; display: inline-flex; align-items: baseline; gap: 4px; }
  .counts .count:hover { color: var(--fg); background: var(--raised); }
  .counts .count:focus-visible { outline: 2px solid var(--accent-text); outline-offset: 1px; }
  .counts .cn { display: inline-block; min-width: var(--digits, 2ch); text-align: right; font: 700 var(--step-2)/1 var(--font-display); letter-spacing: -0.02em; font-variant-numeric: tabular-nums; color: var(--fg); }
  .counts .cn.kept { color: var(--accent-text); }
  .caret { font-size: var(--step--1); }
  /* Stream F (J13-09, J3-10): the hint bar stays on screen at the bottom of the pane, not after the last tile. */
  .days :global(.day-keys) { position: sticky; bottom: 0; z-index: 3; margin: 24px -24px -24px; padding: 8px 24px; background: var(--bg); border-top: 1px solid var(--line); }
  .days.tethered :global(.day-keys) { position: static; } /* the tether bar floats there */
  .btn[aria-pressed="true"] { color: var(--fg); background: var(--raised); }
  .stale, .none { margin: 12px 24px 0; color: var(--muted); }
  .link { border: 0; background: none; padding: 0; font: inherit; color: var(--fg); text-decoration: underline; cursor: default; }
  .day-rename { display: inline-flex; gap: 8px; align-items: center; }
  .day-rename input[type=text] { width: 24ch; padding: 4px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
</style>
