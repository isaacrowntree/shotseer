<script module lang="ts">
  import type { Edit as EditT } from "../lib/types";
  import type { EditOrigin, Tool } from "../lib/bindings";
  /** Copy settings (Ctrl/⌘+Shift+C): the edit and the tools to paste from it (stream D, J5-10). */
  let copied: { edit: EditT; tools: Tool[]; from: string } | null = $state(null);
  /** Stream DESKUI: how much larger the last full-size picture was than its 2560 px render (the zoom's
   *  estimate of the next one's size until it loads; one camera's photos keep it). */
  let fullRatio = 1.2;
</script>

<script lang="ts">
  import VideoPlayer from "./VideoPlayer.svelte";
  import { Lights } from "../lib/lights.svelte";
  import { onResize } from "../lib/observe";
  import { dragOut } from "../lib/dragout"; // stream G2: the filmstrip and the picture drag out
  import { moments } from "../lib/moments.svelte"; // stream G2 (G-X5): a clip found by what's in it opens there
  // One photo large inside the centre pane, filmstrip below (Lightroom-style). Click to zoom 100%.
  import { app } from "../lib/state.svelte";
  import { marks as markStore } from "../lib/marks.svelte";
  import { commands, events, COPY_TOOLS, SLIDERS, type LensReport, type Step_Serialize, type Tool as CopyTool, type ToolMade } from "../lib/bindings";
  import { developedUrl, gainUrl, thumbUrl } from "../lib/api";
  import { tileRung as gridRung } from "../lib/thumbsrc";
  import { preload, stampOf } from "../lib/editstamps.svelte"; // stream D2: previews show the edit
  import { FLAG_WORDS, LABEL_COLORS, fmtBytes, fmtN, kbd, plural, stars, store } from "../lib/format";
  import { flushSync, onMount, tick, untrack } from "svelte";
  import { bind } from "../lib/keys";
  import { undo } from "../lib/undo";
  import KeyHints from "./KeyHints.svelte";
  import { NO_EDIT, type Edit, type Meta, type Shot, type TagScore } from "../lib/types";
  import Icon from "./Icon.svelte";
  import DevelopPanel from "./DevelopPanel.svelte";
  import ToolsPanel from "./ToolsPanel.svelte";
  import { grid } from "../lib/selection.svelte";
  import CropOverlay from "./CropOverlay.svelte";
  import SpotOverlay from "./SpotOverlay.svelte"; // stream DUST2: the Spot tool (J5-11)
  import SubjectOverlay from "./SubjectOverlay.svelte"; // stream AIEDIT: subjects marked by hand
  import type { Profile, Subject, SuggestionView_Serialize as SuggestionView } from "../lib/bindings";
  import type { SpotView } from "../lib/gpu/spots";
  import type { LensCorrection, Spot_Serialize as SpotT } from "../lib/bindings";
  import { loupeMenu, revealLabel } from "../lib/menu.svelte"; // stream G; Safelight: the photo's menu
  import { announce, shotWords } from "../lib/announce"; // stream F
  import { say } from "../lib/messages.svelte"; // ADR 0030
  // stream G (G-X6): the aesthetic hint for the photo shown.
  let aesthetic = $state<import("../lib/bindings").AestheticHint | null>(null);
  let aestheticFor = $state("");
  $effect(() => {
    const s = app.viewer?.list[app.viewer.index];
    if (!s || s.kind === "video") { aesthetic = null; return; }
    const k = s.thumb;
    commands.aestheticHint(k).then((h) => { aesthetic = h; aestheticFor = k; }).catch(() => (aesthetic = null));
  });
  import { clampCrop, turn } from "../lib/gpu/geometry";
  import { createDevelop, type Develop } from "../lib/gpu/develop";
  import { compareSet, isMerged, kindName, openCompare, stackId, verdictChips } from "../lib/stacks"; // stream E
  import { editZoomable, filmWindow, pannable } from "../lib/cull.svelte"; // stream E2: J3-13, filmstrip window
  import { LEVELS, MAX_K, contained, estimateFull, fillK, fitK, fractionAt, kOf, levelAt, levelLabel, percent, scrollFor, stepLevel, type Level, type Size } from "../lib/zoom"; // stream DESKUI
  import CullToggles from "./CullToggles.svelte"; // stream E2: Auto-advance, Show latest
  import LoupeReadings from "./LoupeReadings.svelte"; // Safelight: the verdicts as readings
  import Histogram from "./Histogram.svelte";
  import { clipMask, count, type Hist } from "../lib/histogram";

  const v = $derived(app.viewer!);
  const shot = $derived(v.list[v.index]);
  let film = $state(store.get("filmstrip", true));
  let zoomed = $state(false), loadingFull = $state(false);
  let src = $state("");
  let meta = $state<Meta | null>(null);
  let lensRep = $state<LensReport | null>(null);
  let tags = $state<TagScore[]>([]);
  let stage: HTMLDivElement, strip: HTMLDivElement | undefined = $state();
  let img = $state<HTMLImageElement>() as HTMLImageElement; // absent while a video is shown

  // ---- Tools (ADR 0021): a tool's panel instead of Develop's, its preview over the photo ----
  let toolsOpen = $state(store.get("toolsOpen", false));
  let toolSrc = $state<string | null>(null);
  let toolBefore = $state(false);
  function toggleTools() {
    if (!toolsOpen && developing && editable) toggleDevelop();
    toolsOpen = !toolsOpen; store.set("toolsOpen", toolsOpen);
    if (!toolsOpen) { toolSrc = null; toolBefore = false; }
  }
  /** What a run covers: the selection when this photo is in it, else this photo. */
  const toolTargets = $derived.by(() => {
    const t = grid.sel?.targets() ?? [];
    return t.length > 1 && t.some((s) => s.thumb === shot.thumb) ? t : [shot];
  });
  /** The day's picks, for a tool run over picks (a timeline of picked clips). */
  const toolPicks = $derived(v.list.filter((s) => !s.status && markStore.of(s).flag === "pick"));
  /** A run made something: the day reloads with each new photo or clip in its original's stack. */
  async function toolDone(made: ToolMade[]) {
    const view = app.view;
    const day = view.kind === "library" && view.day ? view.day.path : null;
    if (day) {
      try {
        const fresh = await app.loadDay(day);
        const i = fresh.findIndex((s) => s.thumb === shot.thumb);
        if (app.viewer && i >= 0) app.viewer = { list: fresh, index: i };
        app.dayChanged = { path: day, n: (app.dayChanged?.n ?? 0) + 1 };
      } catch { /* the day view says why */ }
    }
    const inLibrary = made.flatMap((m) => m.outputs).filter((o) => app.viewer?.list.some((s) => s.files.some((f) => f.path === o)));
    if (!inLibrary.length) return; // a timeline or a .cube: the panel lists it with Show in folder
    const first = inLibrary[0];
    const clips = app.viewer?.list.find((s) => s.files.some((f) => f.path === first))?.kind === "video";
    say.note(`${plural(inLibrary.length, clips ? "new clip" : "new photo")}, each with its original.`,
      app.viewer ? { label: "Show", run: () => { const j = app.viewer!.list.findIndex((s) => s.files.some((f) => f.path === first)); if (j >= 0) go(j); } } : undefined);
  }

  // ---- Develop ----
  let developing = $state(store.get("developing", false));
  let edit = $state<Edit>({ ...NO_EDIT });
  // Whose settings `edit` holds: until this shot's getEdit returns, the panel is off and changes are
  // ignored, so the previous photo's settings can never be saved onto this one.
  let editFor = $state<Shot | null>(null);
  const editLoaded = $derived(editFor === shot);
  let cropping = $state(false);
  let cropShot: Shot | null = null; // the photo the crop being drawn belongs to
  let cropStart: Edit | null = null; // the edit when crop mode began: Esc goes back to it (J5-12)
  let ruler = $state(false);
  let aspect = $state("free");
  let portrait = $state(false);
  let custom = $state<[number, number]>([3, 2]);
  let exporting = $state(false);
  let autoBusy = $state(false);
  let history = $state<Step_Serialize[]>([]);
  let sizeNote = $state<string | null>(null);
  let devSrc = $state<string | null>(null);
  type Box = { left: number; top: number; width: number; height: number };
  /** Where the picture is drawn to fit the stage (measured). */
  let fit = $state<Box | null>(null);
  /** Pinch zoom in Edit (cropping, spots): screen = o + k · fitted point. k = 1 is the whole photo. */
  let ez = $state({ k: 1, ox: 0, oy: 0 });
  /** Where the picture is on screen now, for the crop and spot overlays (their pointer maths use it). */
  const box = $derived<Box | null>(fit && ez.k > 1 ? { left: ez.ox + ez.k * fit.left, top: ez.oy + ez.k * fit.top, width: ez.k * fit.width, height: ez.k * fit.height } : fit);
  let crop = $state<[number, number, number, number]>([0, 0, 1, 1]);
  let renderTimer: ReturnType<typeof setTimeout> | undefined, saveTimer: ReturnType<typeof setTimeout> | undefined, renderSeq = 0;
  const editable = $derived(shot.kind !== "video");
  // GPU rendering (lib/gpu: WebGPU, else WebGL2, the shaders generated from src/develop/gpu); without
  // either, Rust renders each change.
  let canvas = $state<HTMLCanvasElement>();
  let gl: Develop | null = null, frame = 0;
  let glFailed = $state(false);
  let glShot = $state<unknown>(null);
  /** \ : the photo as it was before its edit. */
  let before = $state(false);
  // The person matte a mask that follows the people uses (develop::matte), over the people it lifts
  // (`mask.people`: subjects and partners, not the crowd; develop::people); fetched again when they
  // change, none until it arrives. Those of what's drawn: a suggestion shown, else the edit.
  // A person cut-out made in the background (ADR 0033) changes the photo's matte: fetched again
  // when it lands for the photo on screen (`matte-ready` names the shot's key file: same folder and
  // name, maybe another extension).
  let matteKey = "", matteLanded = $state(0);
  const stemOf = (p: string) => p.replace(/\.[^./\\]+$/, "");
  $effect(() => {
    const off = events.matteReady.listen(({ payload: p }) => {
      const s = glShot as Shot | null;
      if (s && stemOf(p) === stemOf(s.view)) matteLanded++;
    });
    return () => { off.then((f) => f()); };
  });
  $effect(() => {
    const s = glShot as Shot | null;
    const drawn = (showSuggestion && suggestion ? suggestion.edit : null) ?? edit;
    const people = drawn.mask?.people ?? [];
    const k = s ? s.view + JSON.stringify(people) + "#" + matteLanded : "";
    if (!s || !gl || k === matteKey) return;
    matteKey = k;
    commands.personMatte(s.view, people).then((m) => { if (glShot === s && gl) { gl.setMatte(m); queueRender(); } }).catch(() => {});
  });
  // The facial-skin map the Face retouch works through (develop::skin, ADR 0032): fetched once per photo,
  // the first time what's drawn uses the retouch (finding the faces takes a moment); none until it arrives.
  let skinFor: unknown = null;
  $effect(() => {
    const s = glShot as Shot | null;
    const drawn = (showSuggestion && suggestion ? suggestion.edit : null) ?? edit;
    if (!s || !gl || skinFor === s || !(drawn.retouch || drawn.retouch_eyes)) return;
    skinFor = s;
    commands.skinMask(s.view).then((m) => { if (glShot === s && gl) { gl.setSkin(m); queueRender(); } }).catch(() => {});
  });
  /** The GPU has drawn this photo (until then the edited picture stays up: no frame of another photo,
   *  nor of this one unedited, stream DESKUI). */
  let glDrawn = $state<unknown>(null);
  const gpu = $derived(developing && editable && !glFailed && glShot === shot && glDrawn === shot && !before);
  /** Library shots carry your marks (a card's shots in the import view don't). */
  const markable = $derived(!shot.status);
  const marks = $derived(markable ? markStore.of(shot) : null);
  $effect(() => {
    const cv = canvas;
    if (!cv) { gl?.dispose(); gl = null; return; }
    let gone = false;
    createDevelop(cv).then((d) => {
      if (gone) { d?.dispose(); return; }
      if (!d) { glFailed = true; queueRender(); return; }
      gl = d;
      gpuKind = d.backend;
      d.headroom = headroom;
      d.hdrOn = hdrOn;
      // The photo's source was asked for before the GPU was ready: again, now it is.
      if (developing && editable) loadGlSource(untrack(() => shot), glProfile);
    });
    // Give the GPU context back when the canvas goes (WebView2 allows only a few at once).
    return () => { gone = true; gl?.dispose(); gl = null; gpuKind = null; hdrReady = false; };
  });
  // The pending save carries its own path and edit, taken when the change was made: stepping to the
  // next photo flushes it, so an edit can never land on the wrong photo or be lost.
  let pendingSave: { path: string; edit: Edit } | null = null;
  /** Each photo's settings as last saved, so a save can be undone (Ctrl/⌘+Z). */
  const saved = new Map<string, Edit>();
  /** A change in progress (a slider being dragged): saved as it goes, but one undo step from where it
   *  began, pushed when it ends (stream D: one drag = one undo step). */
  let gesture: { path: string; name: string; from: Edit } | null = null;
  /** Save the pending edit now; resolves once it is stored (or failed: the toast says so). With
   *  `end` (the default) the change in progress ends and becomes one undo step. */
  let lastSave: Promise<void> = Promise.resolve();
  function flushSave(end = true): Promise<void> {
    clearTimeout(saveTimer);
    const p = pendingSave;
    pendingSave = null;
    let words: Promise<string> | null = null;
    if (p) {
      saved.set(p.path, p.edit);
      const sh = v.list.find((x) => x.view === p.path);
      if (sh) sh.edited = !noEdit(p.edit); // the grid's Edited badge and filter (J5-09)
      words = commands.saveEdit(p.path, p.edit);
      lastSave = words.then(() => { if (editFor?.view === p.path) refreshAfterSave(p.path); }, (e) => { say.fail("save the edit", e); });
    }
    const g = gesture;
    if (end && g) {
      gesture = null;
      const to = saved.get(g.path) ?? { ...NO_EDIT };
      if (JSON.stringify(to) !== JSON.stringify(g.from)) {
        const put = (e: Edit) => async () => {
          // Shown before it's saved: a change made the moment the save lands (a key right after
          // undo/redo) builds on this edit and isn't overwritten by it afterwards.
          saved.set(g.path, e);
          // The grid's Edited badge (and the menu's Reset edit) follow an undo or redo too.
          const sh = v.list.find((x) => x.view === g.path);
          if (sh) sh.edited = !noEdit(e);
          const here = () => app.viewer && editFor && editFor.view === g.path && shot === editFor;
          if (here()) { edit = { ...e }; crop = e.crop ?? [0, 0, 1, 1]; queueRender(); }
          await commands.saveEdit(g.path, e);
          if (here()) refreshAfterSave(g.path);
        };
        const step = undo.push(`edit (${g.name})`, put(g.from), put(to));
        words?.then((w) => { step.what = `${w} (${g.name})`; }, () => {});
      }
    }
    return lastSave;
  }
  const noEdit = (e: Edit) => SLIDERS.every((x) => !e[x.id]) && !e.crop && (e.lens ?? "auto") === "auto" && !e.spots?.length;
  /** The history list and the export size follow each save. */
  /** Stream D2: where the panel's settings come from (Shotseer's edit, or Lightroom's read back: the badge). */
  let origin = $state<EditOrigin | null>(null);
  function refreshOrigin(path: string) {
    commands.editOrigin(path).then((o) => { if (editFor?.view === path) origin = o; }).catch(() => {});
  }
  function refreshAfterSave(path: string) {
    refreshOrigin(path);
    commands.editHistory(path).then((h) => { if (editFor?.view === path) history = h; }).catch(() => {});
    commands.exportPlan(path, { kind: "full" }, null).then((pl) => {
      if (editFor?.view !== path) return;
      sizeNote = pl.width && pl.height ? `Exports at ${pl.width} × ${pl.height} px${pl.raw_preview ? " (the camera's preview inside the RAW)" : ""}${pl.small ? ": small for print" : ""}` : null;
    }).catch(() => {});
  }
  /** A crop being drawn is kept (like Lightroom) when you step, close or leave Develop. */
  function commitCrop() {
    if (!cropping) return;
    cropping = false; ruler = false;
    const s = cropShot;
    cropShot = null;
    if (!s || editFor !== s) return; // its settings never loaded: nothing safe to save
    const c = crop;
    const e = { ...($state.snapshot(edit) as Edit), crop: c[2] > 0.999 && c[3] > 0.999 ? null : ([...c] as [number, number, number, number]) };
    if (s === shot) edit = e;
    clearTimeout(saveTimer);
    if (!gesture) gesture = { path: s.view, name: s.name, from: saved.get(s.view) ?? { ...NO_EDIT } };
    pendingSave = { path: s.view, edit: e };
    saveTimer = setTimeout(flushSave, 400);
  }
  /** Esc while cropping: the crop and angle as they were when crop mode began (J5-12). */
  function cancelCrop() {
    if (!cropping) return;
    const s = cropShot, start = cropStart;
    cropping = false; ruler = false; cropShot = null; cropStart = null;
    if (!s || editFor !== s || s !== shot || !start) { queueRender(); return; }
    crop = start.crop ?? [0, 0, 1, 1];
    if (start.angle !== edit.angle || JSON.stringify(start.crop) !== JSON.stringify(edit.crop)) changed({ ...edit, angle: start.angle, crop: start.crop }, true);
    else queueRender();
  }
  $effect(() => () => { commitCrop(); flushSave(); }); // leaving the viewer
  let lastShot: Shot | null = null;
  // ---- Profiles (stream UICLUB, ADR 0028): the GPU source is the picture the edit's profile starts
  // from: the raw developed and matched to the camera (`&d=1`, ADR 0023), or the camera's JPEG.
  let glProfile: Profile = "matched";
  // A merged set (HDR, NR): the source is the merge with the edit's Merge sliders (`&mg=`), loaded again
  // when they settle.
  let glMerge = "0,0,0,0";
  const mergeOf = (e: Edit) => [e.merge_ghost, e.merge_smooth, e.merge_highlights, e.merge_shadows].map((v) => Math.round(v ?? 0)).join(",");
  const sourceUrl = (s: Shot, w: number, p: Profile) => (p === "camera_jpeg" ? thumbUrl(s.view, w) : developedUrl(s.view, w, isMerged(s) ? glMerge : undefined));
  function loadGlSource(s: Shot, p: Profile) {
    const im = new Image();
    im.crossOrigin = "anonymous";
    glMerge = untrack(() => (editFor === s ? mergeOf(edit) : "0,0,0,0"));
    im.src = sourceUrl(s, 2560, p); // as exports start (ADR 0023)
    glProfile = p;
    glFullFor = null; glFullAsked = null;
    im.onload = () => {
      if (shot !== s || !gl || glProfile !== p) return;
      try { gl.setImage(im); gl.setLens(null); gl.setMatte(null); gl.setSkin(null); skinFor = null; gl.setGain(null); hdrReady = false; lensCorr = null; glShot = s; queueRender(); } catch { glFailed = true; queueRender(); }
      loadGain(s, p);
      matteKey = ""; // the person matte follows (the effect below)
      // Lens correction table for this photo (lib/glens.ts); none until it arrives.
      commands.lensCorrection(s.view, im.naturalWidth, im.naturalHeight, p).then((c) => { if (shot === s && gl && glProfile === p) { gl.setLens(c); lensCorr = c; queueRender(); } }).catch(() => {});
      dustShow(s);
    };
  }
  // ---- HDR (ADR 0029): the raw develop's gain plane (`&d=1&g=1`) shown above SDR white on a screen
  // with headroom, through WebGPU's extended-range canvas. Only the matched profile has a plane.
  let gpuKind = $state<"webgpu" | "webgl" | null>(null);
  let headroom = 1;
  let hdrReady = $state(false);
  let hdrOn = $state(true);
  function loadGain(s: Shot, p: Profile) {
    if (p !== "matched" || gpuKind !== "webgpu") return;
    const g = new Image();
    g.crossOrigin = "anonymous";
    g.src = gainUrl(s.view, 2560, isMerged(s) ? glMerge : undefined);
    g.onload = () => {
      if (shot !== s || !gl || glProfile !== p || glFullFor === s) return;
      gl.setGain(g);
      hdrReady = gl.hdrAvailable;
      queueRender();
    };
  }
  async function readHeadroom() {
    const h = await commands.displayHeadroom().catch(() => null);
    headroom = h ?? 1;
    if (gl) { gl.headroom = headroom; hdrReady = gl.hdrAvailable; queueRender(); }
  }
  $effect(() => {
    readHeadroom();
    // The window moved to another screen or came back: its headroom may have changed.
    const again = () => { readHeadroom(); };
    window.addEventListener("focus", again);
    window.addEventListener("resize", again);
    return () => { window.removeEventListener("focus", again); window.removeEventListener("resize", again); };
  });
  export function toggleHdr() {
    if (!hdrReady) return;
    hdrOn = !hdrOn;
    if (gl) gl.hdrOn = hdrOn;
    announce(hdrOn ? "HDR on" : "HDR off");
    queueRender();
  }
  $effect(() => {
    const p = edit.profile ?? "matched";
    untrack(() => { if (gl && !glFailed && developing && editable && editFor === shot && p !== glProfile) loadGlSource(shot, p); });
  });
  // A merged set's Merge sliders: the source merged again once they've rested a moment.
  let mergeTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const mg = mergeOf(edit);
    clearTimeout(mergeTimer);
    mergeTimer = setTimeout(() => untrack(() => {
      if (gl && !glFailed && developing && editable && editFor === shot && isMerged(shot) && mg !== glMerge) loadGlSource(shot, glProfile);
    }), 300);
  });
  $effect(() => {
    const s = shot;
    untrack(() => {
      commitCrop();
      flushSave();
      if (s !== lastShot) { lastShot = s; origin = null; edit = { ...NO_EDIT }; editFor = null; crop = [0, 0, 1, 1]; devSrc = null; before = false; history = []; sizeNote = null; spotSel = -1; orient = 1; lensCorr = null; suggestion = null; showSuggestion = false; subjects = []; subjectsFor = null; subjSel = -1; lookApplied = null; }
    });
    if (!developing || !editable) { devSrc = null; return; }
    glShot = null;
    if (!glFailed) loadGlSource(s, untrack(() => (editFor === s ? edit.profile : undefined)) ?? "matched");
    if (untrack(() => editFor) !== s) {
      commands.getEdit(s.view).then((e) => {
        if (shot !== s) return;
        edit = { ...NO_EDIT, ...e }; editFor = s;
        if (!saved.has(s.view)) saved.set(s.view, { ...edit });
        crop = e.crop ?? [0, 0, 1, 1];
        queueRender();
        refreshAfterSave(s.view);
      }).catch((e) => { if (shot === s) say.fail("read the edit", e); });
    } else untrack(queueRender);
  });
  /** The window came back: the open photo's edit is read again, so a change made outside the app
   *  (the CLI, an agent's applied suggestion) shows instead of being saved over by the copy held here.
   *  Only when nothing is being changed here (no save waiting, no drag, crop or spot tool). */
  function reloadIfChanged() {
    const s = shot;
    if (!s || editFor !== s || pendingSave || gesture || cropping || spotTool) return;
    commands.getEdit(s.view).then((e) => {
      if (shot !== s || editFor !== s || pendingSave || gesture || cropping) return;
      const disk = { ...NO_EDIT, ...e };
      if (JSON.stringify(disk) === JSON.stringify($state.snapshot(edit))) return;
      edit = disk; saved.set(s.view, { ...disk }); crop = e.crop ?? [0, 0, 1, 1];
      queueRender(); refreshAfterSave(s.view);
    }).catch(() => {});
  }
  // ---- Dust (stream DUST, named hunk): "Remove dust" and "Visualize spots". The preview needs the
  // photo's orientation to place the edit's spots (they are in sensor coordinates).
  let dustViz = $state(false), dustBusy = $state(false);
  function dustShow(s: Shot) {
    commands.exif(s.view).then((m) => { if (shot === s) orient = m?.orientation ?? 1; if (gl && shot === s) { gl.orientation = m?.orientation ?? 1; queueRender(); } }).catch(() => {});
    if (gl) { gl.viz = dustViz; gl.marks = []; }
    if (dustViz) commands.dustPhoto(s.view).then((d) => { if (gl && shot === s) { gl.orientation = d.orientation; orient = d.orientation; gl.marks = d.specks; queueRender(); } })
      .catch((e) => say.fail("find dust", e));
  }
  function toggleDustViz() { dustViz = !dustViz; dustShow(shot); queueRender(); }
  async function removeDust() {
    flushSave();
    const s = shot, was = saved.get(s.view) ?? { ...NO_EDIT };
    dustBusy = true;
    try {
      const e = await commands.removeDust(s.view);
      saved.set(s.view, e);
      if (shot === s) { edit = { ...NO_EDIT, ...e }; queueRender(); }
      const n = (e.spots ?? []).filter((x) => x.auto).length;
      say.note(n ? `Removed ${n} dust spot${n === 1 ? "" : "s"}` : "No dust found on this photo");
      undo.push(`Remove dust (${s.name})`, async () => {
        await commands.saveEdit(s.view, was);
        saved.set(s.view, was);
        if (app.viewer && shot === s) { edit = { ...was }; queueRender(); }
      });
    } catch (e) { say.fail("remove dust", e); } finally { dustBusy = false; }
  }
  // ---- end Dust

  // ---- Spot tool (stream DUST2, J5-11): spots placed by hand. A click adds one (the source is chosen
  // in Rust: nearby clean texture), a drag moves one, the selected one's source can be dragged; [ ] and
  // the wheel size the selected spot (else the next one), Delete removes it, H hides the circles. Each
  // action is one undo step through `changed` (its words, "Spot moved", come from the save).
  let spotTool = $state(false), spotsShown = $state(true), spotSel = $state(-1);
  let brush = $state(store.get("spotBrush", 0.012));
  let orient = $state(1);
  let lensCorr = $state<LensCorrection | null>(null);
  const handCount = $derived((edit.spots ?? []).filter((x) => !x.auto).length);
  const dustCount = $derived((edit.spots ?? []).filter((x) => x.auto).length);
  // The selection follows the spots (an undo can take the selected one away).
  $effect(() => { const sp = edit.spots ?? []; if (spotSel >= sp.length || (spotSel >= 0 && sp[spotSel].auto)) spotSel = -1; });
  /** How the view draws the photo, to map the pointer to the sensor (lib/gldust.ts). */
  const spotView = $derived.by((): SpotView | null => {
    if (!spotTool || !box) return null;
    const c = clampCrop(edit.crop);
    let w: number, h: number;
    if (gpu && gl?.w) { const odd = (edit.quarter ?? 0) % 2 === 1; w = odd ? gl.h : gl.w; h = odd ? gl.w : gl.h; }
    else if (img?.naturalWidth) { const [, , cw, ch] = c ?? [0, 0, 1, 1]; w = img.naturalWidth / cw; h = img.naturalHeight / ch; }
    else return null;
    // The turned photo reads as if the camera had written the turned orientation (preview::turn).
    return { w, h, orientation: turn(orient, edit.quarter ?? 0), angle: edit.angle, crop: c,
      lens: (edit.lens ?? "auto") !== "off" && lensCorr ? { lut: lensCorr.lut, center: lensCorr.center } : null };
  });
  /** The sensor's width / height (for source offsets). */
  const sensorAspect = $derived(spotView ? (spotView.orientation >= 5 ? spotView.h / spotView.w : spotView.w / spotView.h) : 1.5);
  export function toggleSpotTool() {
    if (!editable) { clipNote(); return; }
    if (!developing) toggleDevelop();
    if (cropping) commitCrop();
    if (subjectTool) { subjectTool = false; subjSel = -1; }
    spotTool = !spotTool;
    if (!spotTool) spotSel = -1;
    // The CPU route needs the lens table too, to place spots where the render draws them.
    if (spotTool && !gpu && !lensCorr && img?.naturalWidth) {
      const s = shot;
      commands.lensCorrection(s.view, 1000, 1000, edit.profile ?? null).then((c) => { if (shot === s) lensCorr = c; }).catch(() => {});
    }
    announce(spotTool ? `Spot tool on. ${spotWords(handCount)}. Click the photo to take out a speck.` : "Spot tool off");
    queueRender();
  }
  const spotWords = (n: number) => `${n === 1 ? "1 spot" : `${n} spots`} placed by hand`;
  /** Spot actions run one after another (each waits for its source), so fast clicks and keys keep order. */
  let spotQueue: Promise<unknown> = Promise.resolve();
  /** Spot actions finished and saved, their undo steps named (the overlay's `data-done`, for the UI test). */
  let spotsDone = $state(0);
  function spotOp(fn: () => Promise<void>) {
    spotQueue = spotQueue.then(fn).then(() => lastSave).catch((e) => say.fail("place the spot", e)).finally(() => { spotsDone++; });
  }
  /** The edit as it is now, with spot `i` replaced (or removed: `null`). */
  function withSpot(i: number, sp: SpotT | null): Edit {
    const cur = $state.snapshot(edit) as Edit, spots = [...(cur.spots ?? [])];
    if (sp) spots[i] = sp; else spots.splice(i, 1);
    return { ...cur, spots };
  }
  /** Its source for where it is now (Rust: kept if dragged by hand, else chosen again). */
  async function healed(s: Shot, i: number, sp: SpotT, source: [number, number] | null = null) {
    const others = ((edit.spots ?? []) as SpotT[]).filter((_, j) => j !== i);
    return commands.placeSpot(s.view, sp, others, source);
  }
  function addSpot(x: number, y: number) {
    if (!editLoaded) return;
    const s = shot;
    spotOp(async () => {
      const sp = await commands.placeSpot(s.view, { x, y, r: brush, hard: 1, depth: 0, heal: null, auto: false }, (edit.spots ?? []) as SpotT[], null);
      if (shot !== s || editFor !== s) return;
      const cur = $state.snapshot(edit) as Edit, spots = [...(cur.spots ?? []), sp];
      spotSel = spots.length - 1;
      changed({ ...cur, spots }, true);
      announce(`Spot added. ${spotWords(spots.filter((q) => !q.auto).length)}`);
    });
  }
  function moveSpot(i: number, x: number, y: number, commit: boolean) {
    const s = shot, sp0 = edit.spots?.[i];
    if (!editLoaded || !sp0 || sp0.auto) return;
    const sp = { ...sp0, x: Math.min(Math.max(x, 0), 1), y: Math.min(Math.max(y, 0), 1) };
    if (!commit) { changed(withSpot(i, sp), false); return; }
    spotOp(async () => {
      const placed = await healed(s, i, sp);
      if (shot === s && editFor === s) changed(withSpot(i, placed), true);
    });
  }
  function sourceSpot(i: number, dx: number, dy: number) {
    const s = shot, sp = edit.spots?.[i];
    if (!editLoaded || !sp || sp.auto) return;
    spotOp(async () => {
      const placed = await healed(s, i, { ...sp }, [dx, dy]);
      if (shot === s && editFor === s) changed(withSpot(i, placed), true);
    });
  }
  /** [ ] and the wheel: the selected spot's size (its source chosen again once you stop), else the brush's. */
  let resizeTimer: ReturnType<typeof setTimeout> | undefined;
  function resizeBy(f: number) {
    const sp = spotSel >= 0 ? edit.spots?.[spotSel] : undefined;
    if (!sp || sp.auto) {
      brush = Math.min(Math.max(brush * f, 0.002), 0.1); store.set("spotBrush", brush);
      return;
    }
    const i = spotSel, s = shot, r = Math.min(Math.max(sp.r * f, 0.001), 0.1);
    changed(withSpot(i, { ...sp, r }), false);
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => spotOp(async () => {
      const cur = edit.spots?.[i];
      if (!cur || shot !== s || editFor !== s) return;
      const placed = await healed(s, i, { ...cur });
      if (shot === s && editFor === s) changed(withSpot(i, placed), true);
    }), 350);
  }
  function deleteSpot() {
    const i = spotSel, sp = edit.spots?.[i];
    if (!editLoaded || !sp || sp.auto) return false;
    spotOp(async () => {
      const e = withSpot(i, null);
      changed(e, true);
      const left = (e.spots ?? []).filter((q) => !q.auto).length;
      spotSel = -1;
      announce(`Spot removed. ${spotWords(left)}`);
    });
  }
  // ---- end Spot tool

  // ---- Suggested edits and marked subjects (stream AIEDIT, ADR 0019 addendum) ----
  // An agent (or `suggest-edit --auto`) leaves the colour/subject half of an edit with its reason; here
  // the owner sees it over the photo (Y), applies it (Shift+Y: one undo step, the crop kept) or dismisses it.
  let suggestion = $state<SuggestionView | null>(null);
  let showSuggestion = $state(false);
  /** What the view draws: the suggestion while it is shown, else the edit. */
  const drawnEdit = (): Edit => (showSuggestion && suggestion ? ({ ...NO_EDIT, ...suggestion.edit } as Edit) : ($state.snapshot(edit) as Edit));
  function loadSuggestion(s: Shot) {
    commands.getSuggestion(s.view).then((g) => { if (shot === s) { suggestion = g; if (!g) showSuggestion = false; queueRender(); } }).catch(() => {});
  }
  $effect(() => {
    const s = shot, on = developing && editable, has = s.suggestion;
    untrack(() => { if (on && has) loadSuggestion(s); else if (!has) { suggestion = null; showSuggestion = false; } });
  });
  function toggleSuggestion() {
    if (!suggestion) return false;
    showSuggestion = !showSuggestion;
    announce(showSuggestion ? `Showing the suggested edit: ${suggestion.status.suggestion.reason}` : "Showing the photo's edit");
    queueRender();
  }
  /** After an apply or its undo: the panel shows what is saved now. */
  async function reloadEdit(s: Shot) {
    const e = { ...NO_EDIT, ...(await commands.getEdit(s.view)) } as Edit;
    saved.set(s.view, e);
    if (app.viewer && shot === s && editFor === s) { edit = { ...e }; crop = e.crop ?? [0, 0, 1, 1]; queueRender(); refreshAfterSave(s.view); }
    s.edited = !noEdit(e);
  }
  async function applySuggestion() {
    if (!suggestion || suggestion.status.stale || !editLoaded) return false;
    commitCrop();
    await flushSave();
    const s = shot;
    try {
      const a = await commands.applySuggestion(s.view);
      s.suggestion = null; suggestion = null; showSuggestion = false;
      // Said as soon as it's saved: the new render follows (it can take a moment on a big raw).
      const what = `Suggested edit applied (${s.name})`;
      undo.push(what, async () => {
        await commands.saveEdit(s.view, a.before);
        await commands.restoreSuggestion(s.view, a.suggestion);
        s.suggestion = "ready";
        await reloadEdit(s);
        if (shot === s) loadSuggestion(s);
      }, async () => {
        await commands.applySuggestion(s.view);
        s.suggestion = null;
        if (shot === s) { suggestion = null; showSuggestion = false; }
        await reloadEdit(s);
      });
      say.done(what, () => { undo.pop().catch(() => {}); });
      await reloadEdit(s);
    } catch (e) { say.fail("apply the suggestion", e); }
  }
  async function dismissSuggestion() {
    if (!suggestion) return;
    const s = shot;
    try {
      const was = await commands.dismissSuggestion(s.view);
      s.suggestion = null; suggestion = null; showSuggestion = false; queueRender();
      if (was) undo.push(`Suggested edit dismissed (${s.name})`, async () => {
        await commands.restoreSuggestion(s.view, was);
        s.suggestion = "ready";
        if (shot === s) loadSuggestion(s);
      }, async () => {
        await commands.dismissSuggestion(s.view);
        s.suggestion = null;
        if (shot === s) { suggestion = null; showSuggestion = false; queueRender(); }
      });
      announce("Suggestion dismissed");
    } catch (e) { say.fail("dismiss the suggestion", e); }
  }

  // Subjects marked by hand: in the cropped output's coordinates (the overlay covers just that).
  let subjectTool = $state(false), subjects = $state<Subject[]>([]), subjectsFor = $state<Shot | null>(null), subjSel = $state(-1), subjectsDone = $state(0);
  $effect(() => {
    const s = shot;
    if (!(developing && editable)) return;
    untrack(() => {
      if (subjectsFor === s) return;
      commands.getSubjects(s.view).then((l) => { if (shot === s) { subjects = l; subjectsFor = s; } }).catch(() => {});
    });
  });
  $effect(() => { if (subjSel >= subjects.length) subjSel = -1; });
  export function toggleSubjectTool() {
    if (!editable) { clipNote(); return; }
    if (!developing) toggleDevelop();
    if (cropping) commitCrop();
    if (spotTool) { spotTool = false; spotSel = -1; }
    subjectTool = !subjectTool;
    if (!subjectTool) subjSel = -1;
    announce(subjectTool ? `Subjects on. ${subjects.length === 1 ? "1 subject" : `${subjects.length} subjects`} marked. Click the photo to mark one.` : "Subjects off");
  }
  let subjectQueue: Promise<unknown> = Promise.resolve();
  /** Each finished change is saved (one after another) and is one undo step. */
  let subjectGesture: Subject[] | null = null;
  function subjectsChanged(next: Subject[], words: string, commit: boolean) {
    const s = shot;
    if (subjectsFor !== s) return;
    if (!subjectGesture) subjectGesture = $state.snapshot(subjects) as Subject[];
    subjects = next;
    if (!commit) return;
    const was = subjectGesture, now = $state.snapshot(next) as Subject[];
    subjectGesture = null;
    const aspect = gpu && gl?.w ? gl.w / gl.h : null;
    const put = (l: Subject[]) => async () => {
      if (shot === s) subjects = l;
      const kept = await commands.setSubjects(s.view, l, aspect);
      if (shot === s) subjects = kept;
    };
    subjectQueue = subjectQueue.then(put(now)).catch((e) => say.fail("mark the subject", e)).finally(() => { subjectsDone++; });
    undo.push(`${words} (${s.name})`, put(was), put(now));
    announce(`${words}. ${now.length === 1 ? "1 subject" : `${now.length} subjects`} marked.`);
  }
  function resizeSubject(f: number) {
    const i = subjSel, sub = subjects[i];
    if (!sub) return false;
    const next = subjects.map((x) => ({ ...x }));
    next[i] = { ...sub, r: Math.min(Math.max(sub.r * f, 0.01), 1) };
    subjectsChanged(next, "Subject resized", true);
  }
  function deleteSubject() {
    const i = subjSel;
    if (i < 0 || !subjects[i]) return false;
    subjSel = -1;
    subjectsChanged(subjects.filter((_, j) => j !== i), "Subject removed", true);
  }
  // ---- end suggested edits and subjects
  // ---- Looks (stream UICLUB, ADR 0028): nothing shows a look until a click applies it as one
  // edit (one undo step), the Amount scales it from the edit it was applied to (each drag one step).
  let lookApplied = $state<{ path: string; name: string; before: Edit; made: Edit; amount: number; why: string | null } | null>(null);
  let lookBusy = $state<string | null>(null);
  async function applyLook(id: string, name: string) {
    if (!editLoaded || lookBusy || cropping) return;
    const s = shot;
    lookBusy = id;
    try {
      await flushSave();
      const m = await commands.lookMake(s.view, id);
      if (shot !== s) return;
      const why = m.check && !m.check.ok ? m.check.why : null;
      changed({ ...NO_EDIT, ...m.edit } as Edit, true);
      lookApplied = { path: s.view, name: m.name, before: { ...NO_EDIT, ...m.before } as Edit, made: { ...NO_EDIT, ...m.edit } as Edit, amount: 100, why };
      announce(`${m.name} applied${why ? `. Needs a look: ${why}` : ""}`);
    } catch (e) { say.fail(`apply ${name}`, e); }
    finally { lookBusy = null; }
  }
  let amountSeq = 0;
  async function lookAmount(pct: number, commit: boolean) {
    const a = lookApplied;
    if (!a || a.path !== shot.view) return;
    a.amount = pct;
    const seq = ++amountSeq;
    const e = await commands.lookAmount(a.before, a.made, pct);
    if (shot.view !== a.path || (seq !== amountSeq && !commit)) return;
    changed({ ...NO_EDIT, ...e } as Edit, commit);
  }
  const looksHooks = $derived({
    path: shot.view,
    edit,
    applied: lookApplied && lookApplied.path === shot.view ? { name: lookApplied.name, amount: lookApplied.amount, why: lookApplied.why } : null,
    busy: lookBusy,
    apply: (id: string, name: string) => { applyLook(id, name); },
    amount: (pct: number, commit: boolean) => { lookAmount(pct, commit); },
    profile: (p: Profile) => { lookApplied = null; changed({ ...($state.snapshot(edit) as Edit), profile: p }, true); },
  });
  function queueRender() {
    if (gl && glShot === shot) {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        gl?.render(drawnEdit(), !cropping);
        glDrawn = glShot;
        if (histWanted) histFromGpu(); // same task: WebGPU's frame is still there
        flushSync();
        measure();
        // Stepped here zoomed in: the same zoom and point (Lightroom), now the picture has its size.
        if (keep && developing && fit && glShot === shot) {
          const k = keep, c = levelKs();
          keep = null;
          if (c) devZoomTo((k.level === "fill" ? c.fill : k.k) / c.fit, k.f);
        }
      });
      return;
    }
    clearTimeout(renderTimer);
    renderTimer = setTimeout(async () => {
      const s = shot, seq = ++renderSeq;
      const e = cropping ? { ...drawnEdit(), crop: null } : drawnEdit();
      try { const url = await commands.developPreview(s.view, e, 1600); if (seq === renderSeq && shot === s) devSrc = url; } catch (err) { say.fail("draw the edit", err); }
    }, 50);
  }
  /** A change from the panel: `commit` false while a slider is still moving (saved as it goes,
   *  without an undo step), true when the change is complete (one undo step from where it began). */
  function changed(e: Edit, commit = true) {
    if (!editLoaded) return;
    if (!gesture) gesture = { path: shot.view, name: shot.name, from: saved.get(shot.view) ?? { ...NO_EDIT } };
    edit = e;
    queueRender();
    clearTimeout(saveTimer);
    pendingSave = { path: shot.view, edit: $state.snapshot(e) as Edit };
    if (commit) flushSave();
    else saveTimer = setTimeout(() => flushSave(false), 400);
  }
  export function toggleDevelop() {
    if (!editable) return;
    if (developing) commitCrop();
    developing = !developing; store.set("developing", developing);
    ez = { k: 1, ox: 0, oy: 0 }; zoomed = false; keep = null; // each view starts at Fit
    if (!developing) { flushSave(); devSrc = null; before = false; spotTool = false; spotSel = -1; subjectTool = false; subjSel = -1; showSuggestion = false; }
    else if (toolsOpen) { toolsOpen = false; store.set("toolsOpen", false); toolSrc = null; }
  }
  export function toggleCrop() {
    if (!editable) { clipNote(); return; }
    if (!developing) toggleDevelop();
    if (spotTool) { spotTool = false; spotSel = -1; }
    if (subjectTool) { subjectTool = false; subjSel = -1; }
    if (cropping) commitCrop();
    else {
      crop = edit.crop ?? [0, 0, 1, 1]; cropShot = shot; cropStart = $state.snapshot(edit) as Edit; cropping = true;
      // Enter means Done while cropping: a button left focused (Export…, a ratio) mustn't take it.
      const a = document.activeElement as HTMLElement | null;
      if (a?.matches?.("button")) a.blur();
      const fa = frameAspect();
      portrait = !!fa && crop[2] * fa < crop[3] - 1e-6 ? true : (aspect === "free" ? !!fa && fa < 1 : portrait);
    }
    queueRender();
  }
  /** Esc: out of crop (cancelling it, J5-12), then out of Edit (one per press); E (`all`): straight
   *  back to the plain loupe (a crop being drawn is kept). */
  export function leaveTools(all = false) {
    let left = false;
    if (spotTool) { spotTool = false; spotSel = -1; if (!all) return true; left = true; }
    if (subjectTool) { subjectTool = false; subjSel = -1; if (!all) return true; left = true; }
    if (cropping) { if (all) commitCrop(); else { cancelCrop(); return true; } left = true; }
    if (developing) { toggleDevelop(); left = true; }
    return left;
  }
  /** D: Edit on (never off: Lightroom's D doesn't toggle). */
  export function isDeveloping() { return developing; }
  export function setDevelop(on: boolean) {
    if (!editable) { clipNote(); return; }
    if (developing !== on) toggleDevelop();
  }
  const clipNote = () => say.note("Clips can't be edited here: Edit, crop and export are for photos.");
  // A link's view (shotseer://open?path=…&view=edit|loupe): Edit on or off for the photo it opened.
  $effect(() => {
    const v = app.openView;
    if (!v) return;
    untrack(() => { app.openView = null; if (v === "edit") setDevelop(true); else if (developing) toggleDevelop(); });
  });
  function setAspect(a: string) {
    if (!cropping) toggleCrop();
    if (aspect !== a && a !== "free" && a !== "custom") { const fa = frameAspect(); portrait = !!fa && fa < 1; }
    aspect = a;
    fitAspect();
  }
  /** The largest rectangle of the chosen aspect inside the frame, centred where the crop is. */
  function fitAspect() {
    const r = aspectRatio(), fa = frameAspect();
    if (!r || !fa) return;
    let w = 1, h = fa / r;
    if (h > 1) { h = 1; w = r / fa; }
    const cx = crop[0] + crop[2] / 2, cy = crop[1] + crop[3] / 2;
    const x = Math.min(Math.max(cx - w / 2, 0), 1 - w), y = Math.min(Math.max(cy - h / 2, 0), 1 - h);
    crop = [x, y, w, h];
  }
  /** A corner drag snapped the frame between landscape and portrait: the ratio turns with it (the
   *  crop already has its new shape, so no refit). */
  function cropTurned() {
    if (aspect === "custom") custom = [custom[1], custom[0]];
    else portrait = !portrait;
  }
  /** Rotate 90° right (1) or left (-1): one undo step ("Rotate right"); a crop turns with the photo
   *  (it's a share of the turned frame), as does a locked ratio's orientation. */
  export function rotate(dir: 1 | -1) {
    if (!editable) { clipNote(); return; }
    commitCrop();
    const c = clampCrop(edit.crop);
    const crop: [number, number, number, number] | null = !c ? null
      : dir > 0 ? [1 - c[1] - c[3], c[0], c[3], c[2]] : [c[1], 1 - c[0] - c[2], c[3], c[2]];
    if (aspect !== "free" && aspect !== "1") { if (aspect === "custom") custom = [custom[1], custom[0]]; else portrait = !portrait; }
    changed({ ...edit, quarter: ((((edit.quarter ?? 0) + dir) % 4) + 4) % 4, crop }, true);
  }
  /** X while cropping: the frame turns between landscape and portrait. */
  function swapCrop() {
    if (!cropping) toggleCrop();
    if (aspect === "free") { aspect = "original"; }
    if (aspect === "custom") custom = [custom[1], custom[0]];
    else portrait = !portrait;
    fitAspect();
  }
  function setCustom(w: number, h: number) {
    if (!(w > 0) || !(h > 0)) return;
    custom = [w, h];
    if (aspect !== "custom") aspect = "custom";
    if (!cropping) toggleCrop();
    fitAspect();
  }
  /** Arrow keys while cropping move the frame (Shift: ten times as far). */
  function nudge(e: KeyboardEvent) {
    const d = e.shiftKey ? 0.05 : 0.005;
    const [dx, dy] = e.key === "ArrowLeft" ? [-d, 0] : e.key === "ArrowRight" ? [d, 0] : e.key === "ArrowUp" ? [0, -d] : [0, d];
    crop = [Math.min(Math.max(crop[0] + dx, 0), 1 - crop[2]), Math.min(Math.max(crop[1] + dy, 0), 1 - crop[3]), crop[2], crop[3]];
  }
  function aspectRatio() {
    if (aspect === "free") return null;
    const fa = frameAspect();
    if (aspect === "custom") return custom[0] / custom[1];
    const r = aspect === "original" ? (fa ? Math.max(fa, 1 / fa) : null) : +aspect;
    if (!r) return null;
    return portrait ? 1 / r : r;
  }
  // Where the image is drawn inside its box (object-fit: contain), for the crop overlay.
  function frameAspect() {
    if (gpu && gl?.w) { const odd = (edit.quarter ?? 0) % 2 === 1; return odd ? gl.h / gl.w : gl.w / gl.h; }
    return img?.naturalWidth ? img.naturalWidth / img.naturalHeight : null;
  }
  function measure() {
    if (ez.k > 1) return;
    const el: HTMLElement | undefined = gpu ? canvas : img;
    const nw = gpu ? canvas?.width : img?.naturalWidth, nh = gpu ? canvas?.height : img?.naturalHeight; // the canvas may be gone mid-switch
    if (!el || !stage || !nw || !nh) return;
    const r = el.getBoundingClientRect(), sr = stage.getBoundingClientRect();
    const s2 = Math.min(r.width / nw, r.height / nh);
    const w = nw * s2, h = nh * s2;
    fit = { left: r.left - sr.left + (r.width - w) / 2, top: r.top - sr.top + (r.height - h) / 2, width: w, height: h };
  }
  /** Pinch in Edit: zoom by `f` about a point on screen (from 1×, the whole photo, to 8×). */
  function editZoom(f: number, x: number, y: number) {
    if (!fit || !stage) return;
    const sr = stage.getBoundingClientRect(), px = x - sr.left, py = y - sr.top;
    const c = levelKs(), max = c ? Math.max(1, Math.max(MAX_K, 3) / c.fit) : 8;
    const k = Math.min(max, Math.max(1, ez.k * f));
    if (k === 1) { ez = { k: 1, ox: 0, oy: 0 }; sayZoom(); return; }
    const g = k / ez.k;
    ez = clampPan({ k, ox: px - g * (px - ez.ox), oy: py - g * (py - ez.oy) });
    loadFullDevelop();
    sayZoom();
  }
  /** Two-finger scroll in Edit while zoomed: move around the photo. */
  function editPan(dx: number, dy: number) {
    if (ez.k > 1) ez = clampPan({ ...ez, ox: ez.ox - dx, oy: ez.oy - dy });
  }
  /** The zoomed photo always covers the stage's middle (no panning off into nothing). */
  function clampPan(z: { k: number; ox: number; oy: number }) {
    if (!fit || !stage) return z;
    const W = stage.clientWidth, H = stage.clientHeight;
    const clamp = (o: number, start: number, size: number, view: number) => {
      const lo = view / 2 - (start + size) * 1, hi = view / 2 - start;
      return Math.min(hi, Math.max(lo, o));
    };
    const l = z.k * fit.left, t = z.k * fit.top, w = z.k * fit.width, h = z.k * fit.height;
    return { k: z.k, ox: clamp(z.ox, l, w, W), oy: clamp(z.oy, t, h, H) };
  }
  const zoomStyle = $derived(developing && ez.k > 1 && box ? `left:${box.left}px;top:${box.top}px;width:${box.width}px;height:${box.height}px;right:auto;bottom:auto;object-fit:fill` : undefined);
  function toggleRuler() {
    ruler = !ruler;
    if (ruler && !cropping) toggleCrop();
  }
  function level(delta: number) {
    const a = Math.max(-45, Math.min(45, Math.round((edit.angle + delta) * 10) / 10));
    changed({ ...edit, angle: a });
    ruler = false;
  }
  /** Export opens the Export sheet for this photo, the picks or the selection: a crop being drawn is
   *  kept and the edit saved first, so the export is exactly what's on screen (R5). */
  async function exportThis() {
    if (exporting) return;
    exporting = true;
    const s = shot;
    try {
      commitCrop();
      await flushSave();
      const photo = (x: Shot) => x.kind !== "video";
      const sel = grid.sel?.targets() ?? [];
      app.exportOpen = {
        title: s.name,
        current: [s.view],
        picks: v.list.filter((x) => photo(x) && markStore.of(x).flag === "pick").map((x) => x.view),
        selected: sel.length > 1 && sel.some((x) => x.thumb === s.thumb) ? sel.filter(photo).map((x) => x.view) : [],
        event: dayEvent(),
      };
    } catch (e) { say.fail("open the export", e); }
    exporting = false;
  }
  // stream DUST2 (J5-18, named hunk): "Save frame": the clip's frame at the player's time as a JPEG
  // beside the clip, with the clip's metadata; the day reloads so it shows, after the clip.
  let savingFrame = $state(false);
  async function saveFrame() {
    if (shot.kind !== "video" || savingFrame) return;
    const s = shot, at = stage?.querySelector("video")?.currentTime ?? 0;
    savingFrame = true;
    try {
      const f = await commands.saveFrame(s.view, at);
      const name = f.split(/[\\/]/).pop() ?? f;
      const view = app.view, day = view.kind === "library" && view.day ? view.day.path : null;
      if (day) {
        try {
          const fresh = await app.loadDay(day);
          const i = fresh.findIndex((x) => x.thumb === s.thumb);
          if (app.viewer && i >= 0) app.viewer = { list: fresh, index: i };
          app.dayChanged = { path: day, n: (app.dayChanged?.n ?? 0) + 1 };
        } catch { /* the day view says why */ }
      }
      say.note(`Saved the frame at ${at.toFixed(2)} s as ${name}`, { label: revealLabel, run: () => commands.reveal(f) });
    } catch (e) { say.fail("save the frame", e); } finally { savingFrame = false; }
  }
  /** The day's event name ("Fiesta del Sol"), for sequence names. */
  function dayEvent() {
    const d = app.view.kind === "library" ? app.view.day : null;
    return d ? d.name.replace(/^\d{4}-\d{2}-\d{2}\s*/, "") : "";
  }
  /** Auto straighten: the angle that levels the horizon (or verticals), replacing the edit's. */
  async function autoStraighten() {
    if (!editLoaded || autoBusy) return;
    const s = shot;
    autoBusy = true;
    try {
      const l = await commands.autoStraighten(s.view);
      if (shot !== s) return;
      if (l.angle == null) say.note("No horizon or upright lines found: use the Straighten tool or the Angle slider.");
      else { changed({ ...edit, angle: Math.round(l.angle * 10) / 10 }, true); say.note(`Straightened ${l.angle > 0 ? "+" : ""}${l.angle.toFixed(1)}°`); }
    } catch (e) { say.fail("straighten the photo", e); } finally { autoBusy = false; }
  }
  /** Reset: light, colour, crop and straighten; dust spots and the lens choice stay (J5-16). */
  function resetEdit() {
    if (!editLoaded) return;
    crop = [0, 0, 1, 1];
    changed({ ...NO_EDIT, spots: edit.spots ?? [], lens: edit.lens ?? "auto" }, true);
    say.done(`Reset light, colour, crop and straighten (${shot.name})`, () => { undo.pop().catch(() => {}); });
  }
  /** "Reset edit" from the photo's menu: in Edit, Reset; in the loupe, the saved edit reset the same
   *  way (dust spots and the lens choice stay), one undo step. */
  async function resetFromMenu() {
    if (developing) { resetEdit(); return; }
    const s = shot;
    try {
      const was = { ...NO_EDIT, ...(await commands.getEdit(s.view)) } as Edit;
      const reset = { ...NO_EDIT, spots: was.spots ?? [], lens: was.lens ?? "auto" } as Edit;
      await commands.saveEdit(s.view, reset);
      await reloadEdit(s);
      const what = `Reset light, colour, crop and straighten (${s.name})`;
      undo.push(what, async () => { await commands.saveEdit(s.view, was); await reloadEdit(s); }, async () => { await commands.saveEdit(s.view, reset); await reloadEdit(s); });
      say.done(what, () => { undo.pop().catch(() => {}); });
    } catch (e) { say.fail("reset the edit", e); }
  }
  /** History: go back to a saved step (as a new change, so Undo returns). */
  function goToStep(h: Step_Serialize) {
    if (!editLoaded) return;
    crop = h.edit.crop ?? [0, 0, 1, 1];
    changed({ ...NO_EDIT, ...h.edit }, true);
  }

  // ---- The picture shown, and zoom (stream DESKUI; lib/zoom.ts has the maths) ----
  // The first frame of a photo is already its edit: an edited photo opens on its grid tile's edited
  // thumbnail (same crop and turn, so the frame never jumps), then its 2560 px edited render, never the
  // camera's picture; an unedited one on its 400 px thumbnail, then 2560 px. Zoomed, the picture is the
  // edit at full size (the same geometry as the fit view, so fractions carry over), on the fit
  // picture until it has loaded.
  /** The grid's rung for an edited tile (Tile.svelte), so the loupe opens on the picture already loaded. */
  const tileRung = () => gridRung(app.tile, typeof devicePixelRatio === "number" ? devicePixelRatio : 1);
  /** The 2560 px picture as it looks: edited when it has an edit. */
  /** A merged set (HDR, NR) unedited: the merge, never its top frame's camera picture. */
  const lookUrl = (s: Shot, st: string | null) => s.kind === "video" ? thumbUrl(s.thumb, 2560) : !st && isMerged(s) ? developedUrl(s.view, 2560) : thumbUrl(s.view, 2560, undefined, 0, st);
  const fullUrl = (s: Shot, st: string | null) => !st && isMerged(s) ? developedUrl(s.view, 8192) : thumbUrl(s.view, 8192, undefined, 0, st);
  /** The picture before the edit (Before in Edit): a merged set's merge, else the camera's picture. */
  const plainUrl = $derived(isMerged(shot) ? developedUrl(shot.view, 2560) : thumbUrl(shot.view, 2560));
  /** The full-size picture while zoomed (its URL), once it has loaded. */
  let zoomSrc = $state<string | null>(null);
  /** Image pixels to screen pixels while zoomed (1 = 1:1). */
  let zk = $state(1);
  /** The zoomed picture's full size: known once loaded, estimated from the shown one until then. */
  let full = $state<Size | null>(null);
  /** The shown picture's own size, and whether it's the 2560 px render (or the full one). */
  let shownSize = $state<(Size & { big: boolean }) | null>(null);
  /** The level a click zooms to (the picker sets it; Lightroom's Navigator). */
  let zoomPref = $state<Level>(store.get("loupeZoom", 1));
  /** The zoom said briefly when it changes ("100%"). */
  let pctShown = $state<string | null>(null);
  let pctTimer: ReturnType<typeof setTimeout> | undefined;
  /** Zoomed in, stepping keeps the zoom and the point looked at (Lightroom; J3-13): applied once the next
   *  photo's picture has a size. */
  let keep: { k: number; level: Level | null; f: [number, number] } | null = null;
  const dpr = () => (typeof devicePixelRatio === "number" && devicePixelRatio > 0 ? devicePixelRatio : 1);
  const viewSize = (): Size => ({ w: stage?.clientWidth ?? 1, h: stage?.clientHeight ?? 1 });
  /** The fit view's box: the stage less the picture's insets (16 64 8, as the CSS). */
  const fitView = (): Size => ({ w: Math.max(1, viewSize().w - 128), h: Math.max(1, viewSize().h - 24) });
  const fullNow = (): Size | null => {
    if (full) return full;
    if (shownSize?.big) return estimateFull(shownSize, fullRatio);
    // A thumbnail (or nothing yet): its shape (else the shot's), at the size the last photo had.
    const a = shownSize ? shownSize.w / shownSize.h : shot.aspect || 1.5, long = 2560 * fullRatio;
    return a >= 1 ? { w: long, h: long / a } : { w: long * a, h: long };
  };
  const zoomSize = $derived.by((): Size | null => {
    void shownSize; void full;
    const f = fullNow();
    return zoomed && f ? { w: (f.w * zk) / dpr(), h: (f.h * zk) / dpr() } : null;
  });
  const imgZoomStyle = $derived(!developing && zoomSize ? `width:${zoomSize.w}px;height:${zoomSize.h}px` : undefined);
  /** Fit and Fill for the picture shown, as zooms. */
  function levelKs(): { fit: number; fill: number } | null {
    const f = developing ? devFull() : fullNow();
    if (!f || !stage) return null;
    return developing && fit ? { fit: (fit.width * dpr()) / f.w, fill: fillK(f, viewSize(), dpr()) } : { fit: fitK(f, fitView(), dpr()), fill: fillK(f, viewSize(), dpr()) };
  }
  /** The zoom now: Fit's when not zoomed. */
  function kNow(): number {
    const c = levelKs();
    if (!c) return 1;
    if (developing) return ez.k * c.fit;
    return zoomed ? zk : c.fit;
  }
  function sayZoom() {
    const c = levelKs();
    const k = kNow(), l = c ? levelAt(k, c.fit, c.fill) : null;
    pctShown = l === "fit" || (!zoomed && !developing) || (developing && ez.k <= 1) ? "Fit" : l === "fill" ? `Fill · ${percent(k)}` : percent(k);
    clearTimeout(pctTimer);
    // Said once the zoom settles (a pinch is many steps): the overlay is for the eyes only.
    pctTimer = setTimeout(() => { if (pctShown) announce(`Zoom ${pctShown}`); pctShown = null; }, 1100);
  }
  /** The picture's fractions at the middle of the view (or `at`), zoomed. */
  function fractionsNow(at?: [number, number]): [number, number] {
    const v = viewSize(), a = at ?? [v.w / 2, v.h / 2];
    return zoomSize ? fractionAt(a, [stage.scrollLeft, stage.scrollTop], zoomSize, v) : [0.5, 0.5];
  }
  /** Scroll the zoomed picture so its point `f` is under `at` (the middle without one). */
  /** Where the last zoom aimed (the picture's fractions, under that point of the view) and the scroll it
   *  ended at: while the scroll is still there (nobody moved the view), the full-size picture arriving
   *  re-aims at the same place. Measuring instead would keep a scroll the browser clamped while the
   *  zoomed picture was still its estimated size (off the middle by a few dozen pixels). */
  let aim: { f: [number, number]; at?: [number, number]; left: number; top: number } | null = null;
  function place(f: [number, number], at?: [number, number]) {
    if (!zoomSize || !stage) return;
    const v = viewSize();
    const [x, y] = scrollFor(f, at ?? [v.w / 2, v.h / 2], zoomSize, v);
    stage.scrollLeft = x; stage.scrollTop = y;
    aim = { f, at, left: stage.scrollLeft, top: stage.scrollTop };
  }
  /** Is the view still where the last zoom put it? */
  const unmoved = () => !!aim && !!stage && Math.abs(stage.scrollLeft - aim.left) < 1 && Math.abs(stage.scrollTop - aim.top) < 1;
  /** The fractions of the fit picture under a point on screen, and that point in the stage. */
  function fitPoint(x: number, y: number): { f: [number, number]; at: [number, number] } {
    const sr = stage.getBoundingClientRect();
    const el = (developing && gpu ? canvas : img) as HTMLElement | undefined;
    const r = el?.getBoundingClientRect();
    const a = shownSize ? shownSize.w / shownSize.h : 1.5;
    const b = r ? contained({ left: r.left, top: r.top, width: r.width, height: r.height }, developing && gpu && canvas ? canvas.width / canvas.height : a) : null;
    const f: [number, number] = b ? [Math.min(1, Math.max(0, (x - b.left) / b.width)), Math.min(1, Math.max(0, (y - b.top) / b.height))] : [0.5, 0.5];
    return { f, at: [x - sr.left, y - sr.top] };
  }
  $effect(() => {
    const s = shot;
    const keepNow = untrack(() => {
      if (s.kind === "video") return null;
      if (developing && ez.k > 1 && fit) { const c = levelKs(); return c ? { k: ez.k * c.fit, level: levelAt(ez.k * c.fit, c.fit, c.fill), f: devFractions() } : null; }
      if (!zoomed) return null;
      const c = levelKs();
      return { k: zk, level: c ? levelAt(zk, c.fit, c.fill) : null, f: fractionsNow() };
    });
    keep = keepNow;
    if (!keepNow) zoomed = false;
    loadingFull = false; meta = null; lensRep = null; ez = { k: 1, ox: 0, oy: 0 };
    // Zoomed, the next photo is drawn at the last one's size until its own is known (a burst's are the same).
    const prevFull = untrack(() => full);
    zoomSrc = null; full = keepNow && !untrack(() => developing) ? prevFull : null; shownSize = null;
    const st = untrack(() => stampOf(s));
    // The first frame: what the grid already has (edited when edited), so nothing flashes.
    src = s.kind === "video" ? thumbUrl(s.thumb, 400) : st ? thumbUrl(s.thumb, tileRung(), "edit", 0, st) : thumbUrl(s.thumb, 400);
    if (keepNow && !untrack(() => developing)) untrack(() => loadFull(s));
    // stream H: no prefetch while a key is held (the frames go by faster than they decode); the server keeps only
    // the loupe's newest requests, so the frame you stop on comes first. Same URLs as the frames (edited
    // when edited: the loupe's list is the view's, its filter applied), so the WebView reuses the bytes.
    if (!held) for (const n of [1, -1]) {
      const o = v.list[v.index + n];
      if (o) new Image().src = lookUrl(o, o.kind === "video" ? null : stampOf(o));
    }
    tags = [];
    if (s.kind !== "video") commands.exif(s.thumb).then((m) => { if (shot === s) meta = m; }).catch(() => {});
    if (s.kind !== "video") commands.lensReport(s.view).then((l) => { if (shot === s) lensRep = l; }).catch(() => {});
    if (s.kind !== "video" && app.ai.available) commands.shotTags(s.thumb).then((t) => { if (shot === s) tags = t; }).catch(() => {});
  });
  // The 2560 px picture as it looks (its edit, again whenever it's saved), swapped in once decoded.
  $effect(() => {
    const s = shot, st = s.kind === "video" ? null : stampOf(s);
    const url = lookUrl(s, st);
    let live = true;
    preload(url).then((ok) => { if (live && ok && shot === s) { src = url; if (zoomSrc && s.kind !== "video" && zoomSrc !== fullUrl(s, st)) zoomSrc = null; } });
    return () => { live = false; };
  });
  /** The picture shown has loaded: its size (the zoom's estimate until the full one is in). */
  function shownLoaded() {
    if (!img?.naturalWidth) return;
    const big = /[?&]w=(2560|8192)\b/.test(img.currentSrc || img.src);
    shownSize = { w: img.naturalWidth, h: img.naturalHeight, big };
    measure();
    if (keep && !developing) {
      const k = keep; keep = null;
      if (!zoomSrc) full = null; // its own size from now (the estimate, until the full picture is in)
      full = fullNow();
      const c = levelKs();
      if (!c) return;
      zk = k.level === "fill" ? c.fill : k.k;
      zoomed = true;
      flushSync();
      place(k.f);
    }
  }
  /** The full-size picture for zooming (its edit at every pixel the crop has), swapped in when decoded. */
  let fullAsked = "";
  function loadFull(s: Shot) {
    const st = stampOf(s), url = fullUrl(s, st);
    if (zoomSrc === url || (loadingFull && fullAsked === url)) return;
    fullAsked = url;
    loadingFull = true;
    const im = new Image();
    im.src = url;
    im.decode().then(() => {
      if (shot !== s) return;
      const again = zoomed && zoomSize && unmoved() ? aim : null;
      const was = zoomed && zoomSize && !again ? fractionsNow() : null;
      full = { w: im.naturalWidth, h: im.naturalHeight };
      fullRatio = Math.max(1, Math.max(full.w, full.h) / 2560);
      zoomSrc = url; loadingFull = false;
      if (again) { flushSync(); place(again.f, again.at); }
      else if (was) { flushSync(); place(was); }
    }, () => { if (shot === s) loadingFull = false; });
  }
  const shown = $derived(zoomed && !developing ? zoomSrc ?? src : src);
  /** What the picture element shows: in Edit until the GPU has drawn (or without it), the edited picture
   *  (the CPU render once in, uncropped while cropping); Before, the camera's; a tool's preview; else `shown`. */
  const imgSrc = $derived(developing && editable ? (before ? plainUrl : devSrc ?? (cropping ? plainUrl : src))
    : toolsOpen && toolSrc && !toolBefore ? toolSrc : shown);
  const win = $derived(filmWindow(v.list.length, v.index)); // stream E2: long days don't draw every frame
  // The filmstrip follows the photo: one step glides, a held key or a jump (> 3 frames) is there at once,
  // so the strip never lags behind the keys.
  let stripAt = -1;
  const still = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  $effect(() => {
    const i = v.index;
    const el = strip?.children[i - win[0]] as HTMLElement | undefined;
    if (!el || !strip) return;
    const jump = stripAt < 0 || Math.abs(i - stripAt) > 3 || held || still;
    stripAt = i;
    strip.scrollTo({ left: el.offsetLeft - strip.clientWidth / 2 + el.offsetWidth / 2, behavior: jump ? "instant" : "smooth" });
  });

  let held = false; // stream H: the step came from a repeating key
  export function step(d: number, repeat = false) { held = repeat; go(v.index + d); }
  /** stream E (J3-10): the ends stop (never wrap): the last photo says how the day stands. */
  function go(i: number) {
    commitCrop(); flushSave();
    if (i >= v.list.length || i < 0) {
      if (i >= v.list.length && v.list.length) {
        const left = v.list.filter((s) => !s.status && !markStore.of(s).flag).length;
        say.note(left ? `Last photo. ${fmtN(left)} still without a flag.` : "Last photo: every one has a flag. Day done.");
      }
      return;
    }
    v.index = i;
  }
  /** stream E: where the photo sits in its stack ("frame 2 of 7 · Burst"), J3-03. */
  const inStack = $derived.by(() => {
    const id = stackId(shot);
    if (!id) return "";
    const m = v.list.filter((s) => stackId(s) === id);
    if (isMerged(shot)) return ` · ${kindName(shot)} merged from ${m.length > 1 ? m.length : shot.stack?.size} frames`;
    return m.length > 1 ? ` · ${kindName(shot)}: frame ${m.findIndex((s) => s.thumb === shot.thumb) + 1} of ${m.length}` : "";
  });
  const chips = $derived(verdictChips(app.dayCull[shot.id]));
  // Stream F (J13-02): each photo the loupe steps to is said ("DSC09814, 4 of 15, Pick, 3 stars"), once.
  $effect(() => {
    const s = shot, i = v.index, n = v.list.length;
    untrack(() => announce(shotWords(s, { marks, verdicts: chips, position: [i + 1, n] })));
  });
  /** Back to the grid, keeping a crop being drawn. */
  export function close() { commitCrop(); flushSave(); app.viewer = null; }
  export function toggleFilm() { film = !film; store.set("filmstrip", film); }
  /** Back to Fit (Esc's first step). */
  export function unzoom() {
    if (developing && ez.k > 1) { ez = { k: 1, ox: 0, oy: 0 }; sayZoom(); return true; }
    if (!zoomed) return false;
    zoomed = false; keep = null; sayZoom(); return true;
  }
  /** A click (Z, Space): Fit ↔ the chosen level, about the point clicked (the middle from the keyboard). */
  function zoom(e?: MouseEvent) {
    if (shot.kind === "video") return;
    if (developing ? ez.k > 1 : zoomed) { unzoom(); return; }
    const c = levelKs();
    if (!c) return;
    const p = e ? fitPoint(e.clientX, e.clientY) : null;
    zoomTo(kOf(zoomPref, c.fit, c.fill), p?.f ?? [0.5, 0.5], p?.at);
  }
  /** Zoom to `k` with the picture's point `f` under `at` (the middle without one); Fit or less is Fit. */
  function zoomTo(k: number, f: [number, number], at?: [number, number]) {
    const s = shot, c = levelKs();
    if (s.kind === "video" || !stage || !c) return;
    if (k <= c.fit * 1.001) { unzoom(); return; }
    k = Math.min(k, Math.max(MAX_K, 3));
    if (developing) { devZoomTo(k / c.fit, f, at); sayZoom(); return; }
    full = fullNow();
    zk = k; zoomed = true;
    flushSync();
    place(f, at);
    loadFull(s);
    sayZoom();
  }
  /** Pinch or Ctrl/⌘-scroll: zoom by `by` about a point on screen, smoothly. */
  function zoomBy(by: number, x: number, y: number) {
    if (shot.kind === "video" || !stage) return;
    if (developing) { editZoom(by, x, y); return; }
    const c = levelKs();
    if (!c) return;
    const sr = stage.getBoundingClientRect(), at: [number, number] = [x - sr.left, y - sr.top];
    if (!zoomed) { if (by > 1) zoomTo(c.fit * by, fitPoint(x, y).f, at); return; }
    const f = fractionsNow(at), k = Math.min(Math.max(MAX_K, 3), zk * by);
    if (k <= c.fit * 1.001) { unzoom(); return; }
    zk = k;
    flushSync();
    place(f, at);
    sayZoom();
  }
  /** Ctrl/⌘ + = and −: the next level up or down. */
  function zoomStep(dir: 1 | -1) {
    if (shot.kind === "video") return false;
    const c = levelKs();
    if (!c) return false;
    const l = stepLevel(kNow(), dir, c.fit, c.fill);
    if (l === "fit") { unzoom(); sayZoom(); return; }
    zoomTo(kOf(l, c.fit, c.fill), developing ? devFractions() : zoomed ? fractionsNow() : [0.5, 0.5]);
  }
  /** The zoom picker: a level for clicks from now on, and zoomed to it now. */
  function pickLevel(value: string) {
    const l: Level = value === "fit" || value === "fill" ? value : +value;
    if (l === "fit") { unzoom(); sayZoom(); return; }
    zoomPref = l; store.set("loupeZoom", l);
    const c = levelKs();
    if (c) zoomTo(kOf(l, c.fit, c.fill), developing ? devFractions() : zoomed ? fractionsNow() : [0.5, 0.5]);
  }
  /** What the picker shows: the level the view is at ("" between levels, after a pinch). */
  const pickerValue = $derived.by(() => {
    void zk; void zoomed; void ez; void shownSize; void full; void fit;
    if (!(developing ? ez.k > 1 : zoomed)) return "fit";
    const c = levelKs();
    const l = c ? levelAt(kNow(), c.fit, c.fill) : null;
    return l === null ? "" : String(l);
  });

  // Edit (develop) zooms the GPU picture with `ez` (screen = o + k · fitted point; k = 1 is Fit).
  // Past the 2560 px source's own pixels it switches to the full-size develop, so 1:1 is the photo's.
  /** The cropped output's full size in Edit: the GPU's output scaled by how much the source was reduced. */
  function devFull(): Size | null {
    if (!(gpu && gl?.w && canvas?.width)) return fullNow();
    const r = glFullFor === shot || Math.max(gl.w, gl.h) < 2559 ? 1 : fullRatio;
    return { w: canvas.width * r, h: canvas.height * r };
  }
  function devFractions(): [number, number] {
    if (!fit || ez.k <= 1) return [0.5, 0.5];
    const v = viewSize();
    return [Math.min(1, Math.max(0, ((v.w / 2 - ez.ox) / ez.k - fit.left) / fit.width)), Math.min(1, Math.max(0, ((v.h / 2 - ez.oy) / ez.k - fit.top) / fit.height))];
  }
  function devZoomTo(kk: number, f: [number, number], at?: [number, number]) {
    if (!fit || !stage) return;
    const v = viewSize(), a = at ?? [v.w / 2, v.h / 2];
    if (kk <= 1.001) { ez = { k: 1, ox: 0, oy: 0 }; return; }
    ez = clampPan({ k: kk, ox: a[0] - kk * (fit.left + f[0] * fit.width), oy: a[1] - kk * (fit.top + f[1] * fit.height) });
    loadFullDevelop();
  }
  /** The full-size develop for Edit's GPU picture once zoomed past the 2560 px source. */
  let glFullFor: Shot | null = null, glFullAsked: Shot | null = null;
  function loadFullDevelop() {
    const s = shot;
    if (!gl || glShot !== s || glFullAsked === s || !fit || !canvas?.width) return;
    if (ez.k * fit.width * dpr() <= canvas.width * 1.02 || Math.max(gl.w, gl.h) < 2559) return;
    glFullAsked = s;
    const im = new Image();
    im.crossOrigin = "anonymous";
    im.src = sourceUrl(s, 8192, glProfile);
    im.onload = () => {
      if (shot !== s || !gl || glShot !== s) { glFullAsked = null; return; }
      // The full-size develop has no gain plane at its size: HDR stays with the 2560 px one.
      try { gl.setImage(im); gl.setGain(null); hdrReady = false; glFullFor = s; } catch { return; }
      fullRatio = Math.max(1, Math.max(im.naturalWidth, im.naturalHeight) / 2560);
      commands.lensCorrection(s.view, im.naturalWidth, im.naturalHeight, glProfile).then((c) => { if (shot === s && gl) { gl.setLens(c); lensCorr = c; queueRender(); } }).catch(() => {});
      queueRender();
    };
  }
  // Space in Edit: held and dragged, the hand (even with a tool on); tapped, Fit ↔ the zoom level.
  let spaceHeld = false, spaceDragged = false;
  function spaceUp(e: KeyboardEvent) {
    if (e.key !== " " || !spaceHeld) return;
    spaceHeld = false;
    if (!spaceDragged) zoom();
  }
  /** Drag to pan in Edit while zoomed: with no tool on, or with Space held. */
  let devDrag: { x: number; y: number; ox: number; oy: number; id: number } | null = null;
  let devDragged = false;
  function devDown(e: PointerEvent) {
    devDragged = false; // a drag that ended off the picture sent no click to clear it
    if (!developing || ez.k <= 1 || e.button !== 0) return;
    const tool = cropping || spotTool || subjectTool;
    if (tool && !spaceHeld) return;
    devDrag = { x: e.clientX, y: e.clientY, ox: ez.ox, oy: ez.oy, id: e.pointerId };
    if (spaceHeld) { spaceDragged = true; e.stopPropagation(); }
    e.preventDefault();
  }
  function devMove(e: PointerEvent) {
    if (!devDrag) return;
    if (!(e.buttons & 1)) { devDrag = null; return; }
    const dx = e.clientX - devDrag.x, dy = e.clientY - devDrag.y;
    if (!devDragged && Math.hypot(dx, dy) < 4) return;
    if (!devDragged) { devDragged = true; try { stage.setPointerCapture(devDrag.id); } catch { /* finished */ } }
    ez = clampPan({ k: ez.k, ox: devDrag.ox + dx, oy: devDrag.oy + dy });
    if (spaceHeld) e.stopPropagation();
  }
  function devUp() { devDrag = null; }
  /** A click on Edit's picture with no tool on zooms (the drag that panned isn't a click). */
  function devClick(e: MouseEvent) {
    if (devDragged) { devDragged = false; return; }
    if (cropping || spotTool || subjectTool) return;
    zoom(e);
  }
  // ---- keys (the table is lib/keys.ts) ----
  let copyTools = $state<CopyTool[]>(store.get("copyTools", COPY_TOOLS.filter((t) => t.on).map((t) => t.tool)));
  const toolNames = (t: CopyTool[]) => COPY_TOOLS.filter((x) => t.includes(x.tool)).map((x) => x.label.toLowerCase()).join(", ");
  async function copySettings(tools: CopyTool[] = copyTools) {
    if (!editable) return;
    copyTools = tools; store.set("copyTools", tools);
    const e = editLoaded ? ($state.snapshot(edit) as Edit) : { ...NO_EDIT, ...(await commands.getEdit(shot.view)) };
    copied = { edit: e, tools, from: shot.name };
    say.note(tools.length ? `Copied ${toolNames(tools)} from ${shot.name}` : "Nothing ticked to copy");
  }
  /** Where a paste goes: the selection when this photo is in it, else this photo. */
  const pasteTargets = $derived.by(() => {
    const t = (grid.sel?.targets() ?? []).filter((x) => x.kind !== "video");
    return t.length > 1 && t.some((x) => x.thumb === shot.thumb) ? t : [shot];
  });
  async function pasteSettings() {
    if (!editable || !copied?.tools.length) return;
    const c = copied, targets = pasteTargets, s = shot;
    commitCrop();
    await flushSave();
    const paths = targets.map((x) => x.view);
    const before = await commands.pasteEdit(paths, c.edit, c.tools);
    const reload = async () => {
      for (const [p] of before) saved.delete(p);
      if (app.viewer && shot === s && editFor === s) {
        const e = { ...NO_EDIT, ...(await commands.getEdit(s.view)) };
        saved.set(s.view, e); edit = e; crop = e.crop ?? [0, 0, 1, 1]; queueRender(); refreshAfterSave(s.view);
      }
    };
    // The undo step goes in as soon as the paste is saved: an Undo pressed while the panel reloads
    // takes back this paste, not the step before it.
    const what = `Paste ${toolNames(c.tools)} (${targets.length === 1 ? targets[0].name : `${targets.length} photos`})`;
    undo.push(what, async () => { await commands.saveEdits(before); await reload(); }, async () => { await commands.pasteEdit(paths, c.edit, c.tools); await reload(); });
    await reload();
    say.done(`Pasted ${toolNames(c.tools)} onto ${targets.length === 1 ? targets[0].name : `${targets.length} photos`}`, () => { undo.pop().catch(() => {}); });
  }
  onMount(() => bind({
    zoom: () => { if (shot.kind === "video") return false; zoom(); },
    // In Edit, Space is the hand while held (a drag pans, a tool or not), Fit ↔ zoom when tapped (on keyup).
    "zoom-space": (e) => {
      if (shot.kind === "video") return false;
      if (developing) { if (!spaceHeld) { spaceHeld = true; spaceDragged = false; } return; }
      if (!e.repeat) zoom();
    },
    "zoom-in": () => { if (shot.kind === "video") return false; zoomStep(1); },
    "zoom-out": () => { if (shot.kind === "video") return false; zoomStep(-1); },
    before: () => { if (!editable) { clipNote(); return; } if (toolsOpen && toolSrc) { toolBefore = !toolBefore; return; } if (!developing) return false; before = !before; if (!before) queueRender(); },
    reset: () => { if (!developing || !editable || !editLoaded) return false; resetEdit(); },
    "crop-done": () => { if (!cropping) return false; toggleCrop(); },
    "crop-swap": () => { if (!cropping) return false; swapCrop(); },
    "rotate-left": () => { if (!developing || !editable) return false; rotate(-1); },
    "rotate-right": () => { if (!developing || !editable) return false; rotate(1); },
    "crop-nudge": (e) => { if (!cropping) return false; nudge(e); },
    "copy-settings": () => { copySettings().catch((e) => say.fail("copy the settings", e)); },
    "paste-settings": () => { pasteSettings().catch((e) => say.fail("paste the settings", e)); },
    export: () => { if (!editable) { say.note("Clips can't be exported here: only photos."); return; } if (exporting) return false; exportThis(); },
    // A pending edit is saved first, so Ctrl/⌘+Z takes back the latest change (App does the undo).
    undo: () => { commitCrop(); flushSave(); undoAt = performance.now(); return false; },
    // stream E: C / N from the loupe: this photo's stack (or the grid's selection) in Compare / Survey.
    compare: () => { if (app.compare) return false; return openCompare(compareSet(shot, grid.sel?.targets() ?? [], v.list), shot); },
    survey: () => { if (app.compare) return false; return openCompare(compareSet(shot, grid.sel?.targets() ?? [], v.list), shot, true); },
    redo: () => { commitCrop(); flushSave(); undoAt = performance.now(); return false; },
    // stream DUST2 (J5-11): the Spot tool's keys (Lightroom's Q, H, [ ], Delete).
    "spot-tool": () => { toggleSpotTool(); },
    // stream DUST (ADR 0007): automatic dust and Visualize spots (Lightroom's A); also Photo › Find Dust Spots.
    "find-dust": () => {
      if (!developing || !editable) return false;
      if (!editLoaded) { say.note("The edit is still loading: find dust spots in a moment."); return; }
      if (!dustBusy) removeDust();
    },
    "dust-visualize": () => { if (!developing || !editable || glFailed) return false; toggleDustViz(); },
    // ADR 0029: the HDR preview on and off (only where it can be shown).
    hdr: () => { if (!developing || !hdrReady) return false; toggleHdr(); },
    // stream AIEDIT: subjects and the suggested edit.
    "subject-tool": () => { toggleSubjectTool(); },
    "suggestion-show": () => { if (!developing || !suggestion) return false; return toggleSuggestion(); },
    "suggestion-apply": () => { if (!developing || !suggestion) return false; applySuggestion(); },
    "spot-overlay": () => { if (!spotTool) return false; spotsShown = !spotsShown; announce(spotsShown ? "Spots shown" : "Spots hidden"); },
    // [ ] and Delete act on the Subjects tool's selected mark while it is on (stream AIEDIT).
    "spot-smaller": () => { if (subjectTool) return subjSel < 0 ? false : resizeSubject(1 / 1.25); if (!spotTool) return false; resizeBy(1 / 1.25); },
    "spot-bigger": () => { if (subjectTool) return subjSel < 0 ? false : resizeSubject(1.25); if (!spotTool) return false; resizeBy(1.25); },
    "spot-delete": () => { if (subjectTool) return subjSel < 0 ? false : deleteSubject(); if (!spotTool || spotSel < 0) return false; return deleteSpot(); },
    "loupe-lights": () => { cycleLights(); },
    "loupe-info": () => { toggleInfo(); },
    histogram: () => toggleHist(),
    clipping: () => toggleClip("both"),
    // Lights dimmed or off: a flag, stars or a label also shows briefly in the middle (the views mark;
    // these only look, then pass the key on).
    ...Object.fromEntries((["pick", "reject", "unflag", "pick-next", "reject-next", "unflag-next", "flag-toggle", "flag-up", "flag-down",
      "rate", "rate-next", "rate-up", "rate-down", "label", "label-next"] as const).map((id) => [id, (e: KeyboardEvent) => { if (!e.repeat) markHud(id); return false; }])),
  }));
  /** Under the histogram, as Lightroom's: ISO, focal length, aperture, shutter. */
  const histInfo = $derived(meta ? [
    meta.iso && `ISO ${meta.iso}`, meta.focal && `${Math.round(meta.focal)} mm`, meta.aperture && `f/${+meta.aperture.toFixed(1)}`,
    meta.shutter && (meta.shutter >= 1 ? `${+meta.shutter.toFixed(1)} s` : `1/${Math.round(1 / meta.shutter)} s`),
  ].filter((x): x is string => !!x) : []);
  const exif = $derived(meta ? [
    meta.model && ["", meta.model], meta.lens && ["", meta.lens], meta.focal && ["", `${Math.round(meta.focal)} mm`],
    meta.aperture && ["f/", String(+meta.aperture.toFixed(1))],
    meta.shutter && ["", meta.shutter >= 1 ? `${+meta.shutter.toFixed(1)} s` : `1/${Math.round(1 / meta.shutter)} s`],
    meta.iso && ["ISO ", String(meta.iso)],
  ].filter(Boolean) as [string, string][] : []);
  // ---- Safelight: the chrome steps back while you look, and comes back when you reach for it ----
  /** L (Lightroom's Lights Out): the panels dimmed (full again under the pointer), then only the photo.
   *  The whole window follows (<html data-lights>: the sidebar and title bar too, App.svelte). */
  const lightsState = new Lights(); // lib/lights.svelte.ts, shared with Compare
  const lights = $derived(lightsState.level);
  function cycleLights() { lightsState.cycle(); }
  /** With the lights down, a flag, stars or a label shows for a moment in the middle ("Pick ✓ · 4 of 15").
   *  For the eyes only: marks are said already (announce). */
  let hud = $state<string | null>(null), hudKey = $state(0);
  let hudTimer: ReturnType<typeof setTimeout> | undefined;
  function markHud(id: string) {
    if (!lights || !markable) return;
    const s = shot, list = v.list;
    // After the view has marked it (and maybe moved on): the photo's marks as they are now.
    queueMicrotask(() => {
      const m = markStore.of(s), i = list.indexOf(s);
      const what = /^(pick|reject|unflag|flag)/.test(id)
        ? (m.flag === "pick" ? `${FLAG_WORDS.pick} ✓` : m.flag === "reject" ? `${FLAG_WORDS.reject} ✕` : "Flag cleared")
        : id.startsWith("rate") ? (m.rating ? stars(m.rating) : "No stars")
        : (m.label ? `${m.label} label` : "No label");
      hud = i >= 0 ? `${what} · ${i + 1} of ${fmtN(list.length)}` : what;
      hudKey++;
      clearTimeout(hudTimer);
      hudTimer = setTimeout(() => (hud = null), 700);
    });
  }
  /** I: the photo's file name and exposure over its top-left corner. */
  let infoOn = $state(store.get("loupeInfo", false));
  function toggleInfo() { infoOn = !infoOn; store.set("loupeInfo", infoOn); announce(infoOn ? `Info shown: ${infoWords || shot.name}` : "Info hidden"); }
  const infoWords = $derived([
    shot.name,
    meta?.shutter ? (meta.shutter >= 1 ? `${+meta.shutter.toFixed(1)} s` : `1/${Math.round(1 / meta.shutter)} s`) : "",
    meta?.aperture ? `f/${+meta.aperture.toFixed(1)}` : "",
    meta?.iso ? `ISO ${meta.iso}` : "",
    meta?.focal ? `${Math.round(meta.focal)} mm` : "",
  ].filter(Boolean).join(" · "));
  /** The floating chrome (the arrows over the photo; the header and footer step back to 0.35) dissolves
   *  after 2 s without a pointer move. */
  let idle = $state(false);
  let idleTimer: ReturnType<typeof setTimeout> | undefined;
  function wake() {
    if (idle) idle = false;
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => (idle = true), 2000);
  }
  onMount(() => {
    // Idle starts with the first pointer move (keys alone never fade the chrome, and nothing fades while
    // nobody has touched the mouse yet).
    // The stage changes size without the window (the filmstrip, the panels): the photo's box follows.
    const stopSize = onResize([stage], () => { if (!zoomed) measure(); });
    return () => { clearTimeout(idleTimer); clearTimeout(hudTimer); stopSize(); };
  });

  // ---- The histogram window (Lightroom's Ctrl/⌘+0) and the clipping overlay (J): counted from what
  // is drawn: the GPU canvas right after each render, else the picture shown (lib/histogram.ts) ----
  let histOpen = $state({ loupe: store.get("histogramLoupe", false), edit: store.get("histogramEdit", true) });
  const histShown = $derived(editable && (developing ? histOpen.edit : histOpen.loupe));
  /** The loupe's own right panel for the histogram (Edit has its panel; Tools takes the place while open). */
  const histSide = $derived(histShown && !developing && !toolsOpen && app.panels && lights !== 2);
  let clipShow = $state({ shadows: false, highlights: false });
  const clipOn = $derived(editable && (clipShow.shadows || clipShow.highlights));
  const histWanted = $derived(histShown || clipOn);
  let hist = $state<Hist | null>(null);
  let clipCv = $state<HTMLCanvasElement>();
  /** A picture shown without the GPU (the loupe, Before, the Rust fallback), counted the same way:
   *  nearest-sample decimation (no averaging, so a clipped pixel stays clipped) to 400 px on the long
   *  edge (~100k samples), 1200 while the clipping overlay is on; at most ~12 times a second. */
  const sample = typeof document !== "undefined" ? document.createElement("canvas") : null;
  const sampleCtx = sample?.getContext("2d") ?? null;
  let histTrail: ReturnType<typeof setTimeout> | undefined, histLast = 0;
  /** Too soon after the last count? Then the latest frame once things are still (`again`). */
  function histTooSoon(again: () => void) {
    clearTimeout(histTrail);
    if (performance.now() - histLast >= 80) { histLast = performance.now(); return false; }
    histTrail = setTimeout(again, 120);
    return true;
  }
  /** Edit's GPU picture: scaled down on the GPU and only that read back (lib/gpu `sample`), never the
   *  full-size canvas through a 2D canvas (that read back every pixel and stalled the frame). */
  function histFromGpu() {
    if (!gl || histTooSoon(() => { if (gpu) queueRender(); })) return;
    const s = shot, got = gl.sample(clipOn ? 1200 : 400);
    if (!got) { histLast = 0; return; }
    got.data.then((px) => { if (shot === s) histTake(new ImageData(new Uint8ClampedArray(px), got.w, got.h)); }).catch(() => {});
  }
  function histTake(d: ImageData) {
    hist = count(d.data);
    drawClip(d);
  }
  function histCapture(src: CanvasImageSource, w: number, h: number) {
    if (!sample || !sampleCtx || !w || !h || histTooSoon(() => histCapture(src, w, h))) return;
    const k = Math.min(1, (clipOn ? 1200 : 400) / Math.max(w, h));
    const sw = Math.max(1, Math.round(w * k)), sh = Math.max(1, Math.round(h * k));
    if (sample.width !== sw || sample.height !== sh) { sample.width = sw; sample.height = sh; }
    sampleCtx.imageSmoothingEnabled = false;
    let d: ImageData;
    try {
      sampleCtx.drawImage(src, 0, 0, sw, sh);
      d = sampleCtx.getImageData(0, 0, sw, sh);
    } catch { hist = null; return; } // a picture the page may not read
    histTake(d);
  }
  let lastSample: ImageData | null = null;
  function drawClip(d: ImageData | null = lastSample) {
    lastSample = d;
    const cv = clipCv;
    if (!cv || !d || !clipOn) return;
    if (cv.width !== d.width || cv.height !== d.height) { cv.width = d.width; cv.height = d.height; }
    const out = new ImageData(d.width, d.height);
    clipMask(d.data, out.data, clipShow.shadows, clipShow.highlights);
    cv.getContext("2d")!.putImageData(out, 0, 0);
  }
  // The picture element's source when the GPU isn't drawing (the loupe, Before, the Rust fallback): read
  // through a CORS request (thumb:// answers the app's origin), so the page may count it.
  $effect(() => {
    const url = imgSrc, want = histWanted && editable && !gpu;
    if (!want || !url) return;
    const s = shot;
    const im = new Image();
    im.crossOrigin = "anonymous";
    im.decoding = "async";
    im.onload = () => { if (shot === s && !gpu) histCapture(im, im.naturalWidth, im.naturalHeight); };
    im.src = url;
    return () => { im.onload = null; };
  });
  // Another photo: nothing counted until it is drawn; the GPU's frame is counted when switched on.
  $effect(() => { void shot; hist = null; lastSample = null; });
  $effect(() => { if (histWanted && gpu) untrack(queueRender); });
  $effect(() => { void clipShow.shadows; void clipShow.highlights; void clipCv; untrack(() => drawClip()); });
  function toggleHist() {
    if (!editable) return false;
    const k = developing ? "edit" : "loupe";
    histOpen = { ...histOpen, [k]: !histOpen[k] };
    store.set(developing ? "histogramEdit" : "histogramLoupe", histOpen[k]);
    announce(histOpen[k] ? "Histogram shown" : "Histogram hidden");
  }
  function toggleClip(which: "shadows" | "highlights" | "both") {
    if (!editable) return false;
    if (which === "both") { const on = !(clipShow.shadows && clipShow.highlights); clipShow = { shadows: on, highlights: on }; }
    else clipShow = { ...clipShow, [which]: !clipShow[which] };
    const words = [clipShow.shadows && "shadows", clipShow.highlights && "highlights"].filter(Boolean).join(" and ");
    announce(words ? `Showing clipped ${words}` : "Clipping hidden");
  }
  /** Where the clipping overlay sits: on the picture as drawn (Edit's zoom included); none while the
   *  loupe is zoomed (the picture scrolls there). */
  const clipBox = $derived(developing ? box : zoomed ? null : fit);
  // ---- The header on one row, the photo first: the secondary buttons fold into More, one by one (the
  // rarest first), when they don't fit; Grid, the name, Edit and the zoom always stay ----
  let bar = $state<HTMLElement>(), titleEl = $state<HTMLElement>();
  let moreOpen = $state(false), moreBtn = $state<HTMLButtonElement>(), morePop = $state<HTMLElement>();
  type Slot = "hdr" | "save-frame" | "export" | "tools" | "advance" | "filmstrip";
  /** The secondary buttons there are now, in the row's order. */
  const slots = $derived<Slot[]>([
    ...(developing && editable && hdrReady ? ["hdr"] as Slot[] : []),
    ...(shot.kind === "video" ? ["save-frame"] as Slot[] : []),
    ...(editable ? ["export"] as Slot[] : []),
    "tools", ...(markable ? ["advance"] as Slot[] : []), "filmstrip",
  ]);
  /** Which fold first. */
  const FOLD: Slot[] = ["hdr", "filmstrip", "advance", "export", "save-frame", "tools"];
  let foldN = $state(0);
  const folded = $derived(new Set(FOLD.filter((x) => slots.includes(x)).slice(0, foldN)));
  /** Each button's width when it was last in the row (to know when it fits again). */
  const slotW = new Map<Slot, number>();
  function fitBar() {
    if (!bar) return;
    // What the row needs: its items at their own widths (the title whole, the spacer nothing) and the gaps.
    const cs = getComputedStyle(bar), gap = parseFloat(cs.columnGap) || 0;
    const kids = [...bar.children] as HTMLElement[];
    let need = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0) + gap * Math.max(0, kids.length - 1);
    for (const k of kids) need += k === titleEl ? k.scrollWidth : k.classList.contains("spacer") ? 0 : k.offsetWidth;
    for (const el of bar.querySelectorAll<HTMLElement>(".group > [data-slot]")) slotW.set(el.dataset.slot as Slot, el.offsetWidth);
    const order = FOLD.filter((x) => slots.includes(x));
    if (foldN > order.length) { foldN = order.length; return; }
    if (need > bar.clientWidth + 1) { if (foldN < order.length) foldN++; return; }
    // Room again for the last one folded (8 px to spare: no flicker at the edge)?
    const back = order[foldN - 1];
    if (back && need + (slotW.get(back) ?? Infinity) + gap + 8 <= bar.clientWidth) foldN--;
  }
  $effect(() => {
    const b = bar;
    if (!b) return;
    return onResize([b], fitBar);
  });
  // What the row holds changes with the photo and the mode (and each fold): measured again once drawn.
  $effect(() => {
    void [shot.name, inStack, slots, foldN, before, showSuggestion, toolsOpen, toolSrc, marks?.flag, marks?.rating, marks?.label, app.tether?.running, exporting, savingFrame, dustBusy, app.panels];
    tick().then(fitBar);
  });
  function toggleMore() {
    moreOpen = !moreOpen;
    if (moreOpen) tick().then(() => (morePop?.querySelector("button:not(:disabled), select") as HTMLElement | null)?.focus());
  }
  function closeMore(focusBack = false) { moreOpen = false; if (focusBack) moreBtn?.focus(); }
  function moreKey(e: KeyboardEvent) {
    const items = [...(morePop?.querySelectorAll<HTMLElement>("button:not(:disabled)") ?? [])];
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeMore(true); }
    else if (e.key === "ArrowDown") { e.preventDefault(); e.stopPropagation(); items[(i + 1) % items.length]?.focus(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); e.stopPropagation(); items[(i - 1 + items.length) % items.length]?.focus(); }
    else if (e.key === "Tab") closeMore();
  }
  /** The photo's menu (right-click; Control-click on the Mac): Find similar, its day, its folder… */
  const inDay = $derived(app.view.kind === "library" && !!app.view.day);
  function photoMenu(e: MouseEvent) {
    if (cropping || spotTool || subjectTool) return;
    const s = shot;
    loupeMenu(e, s, v.list, {
      inDay: inDay || s.kind === "video", leave: () => { app.viewer = null; }, exportThis: s.kind === "video" ? undefined : () => { exportThis(); },
      resetEdit: s.kind === "video" ? undefined : { run: () => { resetFromMenu(); }, disabled: developing ? !editLoaded || noEdit(edit) : !s.edited },
    });
  }
  function findSimilar() { const s = shot; closeMore(); app.viewer = null; app.findSimilar(s); }
  function showDay() { const s = shot; closeMore(); app.viewer = null; app.showDayOf(s); }
  function reveal() { closeMore(); commands.reveal(shot.thumb).catch((e) => say.fail("show the file", e)); }

  // ---- The footer: the camera's words in the UI's font, a date people say ("Sun 8 Nov · 14:27") ----
  const taken = $derived.by(() => {
    const d = new Date(shot.taken);
    if (Number.isNaN(d.getTime())) return shot.taken.replace("T", " ");
    const sameYear = d.getFullYear() === new Date().getFullYear();
    const day = d.toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short", ...(sameYear ? {} : { year: "numeric" }) });
    return `${day} · ${d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}`;
  });
  /** The lens line in a word or two ("Manual lens", "FE 85mm F1.4 GM · corrected"); the sentence in its tooltip. */
  const lensShort = $derived.by(() => {
    const r = lensRep;
    if (!r) return "";
    if (!r.identified) return "Manual lens";
    const n = r.note;
    const state = /^Not corrected/.test(n) ? "not corrected" : /^Corrected (with|from)/.test(n) ? "corrected" : /^(Already corrected|Corrected in camera)/.test(n) ? "corrected in camera" : "";
    return [r.lens ?? "Lens", state].filter(Boolean).join(" · ");
  });

  // ---- Undo feedback: an undo or redo that changes another photo outlines its frame in the filmstrip ----
  let undoAt = 0;
  let flashed = $state<Set<string>>(new Set());
  const markSig = (s: Shot) => { const m = markStore.of(s); return `${m.flag}|${m.rating}|${m.label}|${stampOf(s) ?? ""}`; };
  let sigs = new Map<string, string>();
  $effect(() => {
    const list = v.list.slice(win[0], win[1]);
    const now = new Map(list.map((s) => [s.thumb, markSig(s)] as [string, string]));
    untrack(() => {
      const recent = performance.now() - undoAt < 1500;
      const changed = recent ? [...now].filter(([k, sig]) => sigs.has(k) && sigs.get(k) !== sig && k !== shot.thumb).map(([k]) => k) : [];
      sigs = now;
      if (!changed.length) return;
      flashed = new Set([...flashed, ...changed]);
      setTimeout(() => { flashed = new Set([...flashed].filter((k) => !changed.includes(k))); }, 900);
    });
  });
  /** Where the photo is drawn on the stage (fit, not zoomed): the overlays sit on its corners. */
  const photoBox = $derived(!zoomed && !(developing && ez.k > 1) ? fit : null);
  /** The pick stamp: a photo picked here gets it with one bounce, then it settles into the badge. Only
   *  decoration: the flag is set at once and said by marks. */
  let stampKey = $state(0), stampFresh = $state(false);
  let flagShot: Shot | null = null, flagWas: string | null = null;
  $effect(() => {
    const s = shot, f = marks?.flag ?? null;
    untrack(() => {
      if (s === flagShot && f === "pick" && flagWas !== "pick") { stampFresh = true; stampKey++; }
      else if (s !== flagShot || f !== "pick") stampFresh = false;
      flagShot = s; flagWas = f;
    });
  });
  const dimmed = (i: number) => { const s = v.list[i]; return !!s.status && (s.status !== "new" || (app.imp?.sel ? !app.imp.sel.has(s.id) : false)); };
</script>

<svelte:window onresize={() => { ez = { k: 1, ox: 0, oy: 0 }; measure(); }} onfocus={reloadIfChanged} onkeyup={spaceUp} onblur={() => { spaceHeld = false; }}
  onpointermove={wake} onpointerdowncapture={(e) => { if (moreOpen && !(e.target as HTMLElement)?.closest?.(".more")) closeMore(); }} />

<section id="viewer" class="viewer on-stage" class:dev={((developing && editable) || (toolsOpen && !developing) || histSide) && app.panels}
  class:lights-dim={lights === 1} class:lights-off={lights === 2} class:idle={idle && !moreOpen} data-lights={["on", "dim", "off"][lights]} aria-label={shot.kind === "video" ? "Clip" : "Photo"} tabindex="-1">
  <!-- Safelight: one row, the photo first. Grid, the name, Edit and the zoom stay; the rest folds into
       More when the row is short (More always holds Find similar, the photo's day and its folder). -->
  {#snippet slot(id: Slot)}
    {#if id === "hdr"}<button class="btn ghost" id="develop-hdr" type="button" aria-pressed={hdrOn} onclick={toggleHdr} title="Show the photo's light above white, as far as this screen reaches (HDR exports keep it)">HDR <kbd>{kbd("hdr")}</kbd></button>
    {:else if id === "save-frame"}<button class="btn ghost" id="viewer-save-frame" type="button" disabled={savingFrame} onclick={saveFrame} title="The frame on screen as a JPEG beside the clip, with the clip's time and camera">{savingFrame ? "Saving frame…" : "Save frame"}</button>
    {:else if id === "export"}<button class="btn ghost" id="viewer-export" type="button" disabled={exporting} onclick={exportThis}>Export… <kbd>{kbd("export")}</kbd></button>
    {:else if id === "tools"}<button class="btn ghost" id="tools-toggle" type="button" aria-pressed={toolsOpen && !(developing && editable)} onclick={toggleTools}>Tools</button>
    {:else if id === "advance"}<CullToggles latest />
    {:else if id === "filmstrip"}<button class="btn ghost" id="filmstrip-toggle" type="button" aria-pressed={film} onclick={toggleFilm}><Icon name="film" /> Filmstrip <kbd>{kbd("filmstrip")}</kbd></button>{/if}
  {/snippet}
  <header class="bar" bind:this={bar}>
    <button class="btn ghost" id="viewer-close" type="button" onclick={close}><Icon name="back" /> Grid <kbd>{kbd("grid")}</kbd></button>
    <span class="name" id="viewer-title" bind:this={titleEl}>{shot.name}  ·  {v.index + 1} of {fmtN(v.list.length)}{inStack}</span>
    {#if marks}<span class="marks" id="viewer-marks">
      {#if marks.flag === "pick"}<span class="flag pick">Pick</span>{:else if marks.flag === "reject"}<span class="flag rej">Rejected</span>{/if}
      {#if marks.rating}<span class="stars" title={`${marks.rating} of 5 stars`}>{stars(marks.rating)}</span>{/if}
      {#if marks.label}<span class="label" style:--label={LABEL_COLORS[marks.label]}>{marks.label}</span>{/if}
    </span>{/if}
    {#if before}<span class="before" id="viewer-before">Before</span>{/if}
    {#if showSuggestion && suggestion && !before}<span class="before" id="viewer-suggestion">Suggested edit</span>{/if}
    {#if toolsOpen && toolSrc}<span class="before" id="viewer-tool-state">{toolBefore ? "Before" : "Tool preview"}</span>{/if}
    <span class="spacer"></span>
    <span class="group">{#each slots.filter((x) => !folded.has(x)) as id (id)}<span class="slot" data-slot={id}>{@render slot(id)}</span>{/each}</span>
    {#if editable}<button class="btn ghost" id="develop-toggle" type="button" aria-pressed={developing} onclick={toggleDevelop}>Edit <kbd>{kbd("develop")}</kbd></button>{/if}
    {#if editable}<label class="zoom-pick"><span class="sr">Zoom</span><select id="viewer-zoom" value={pickerValue} onchange={(e) => pickLevel((e.currentTarget as HTMLSelectElement).value)} title={`Zoom: a click, ${kbd("zoom")} or Space goes between Fit and the level chosen here (${kbd("zoom-in")} / ${kbd("zoom-out")} step)`}>
      {#if pickerValue === ""}<option value="">{percent(kNow())}</option>{/if}
      {#each LEVELS as l (l)}<option value={String(l)}>{levelLabel(l)}</option>{/each}
    </select></label>{/if}
    <span class="more">
      <button class="btn ghost" id="viewer-more" type="button" aria-expanded={moreOpen} aria-controls="viewer-more-menu" bind:this={moreBtn} onclick={toggleMore}
        title="More: Find similar, the photo's day, its folder{folded.size ? ', and the buttons that don’t fit' : ''}"><span aria-hidden="true">•••</span><span class="sr">More</span></button>
      {#if moreOpen}
        <!-- svelte-ignore a11y_no_noninteractive_element_interactions (arrow keys move between its buttons, Esc closes it; each item is a button) -->
        <div class="more-pop" id="viewer-more-menu" role="group" aria-label="More" bind:this={morePop} onkeydown={moreKey}>
          {#if folded.size}<div class="more-row">{#each slots.filter((x) => folded.has(x)) as id (id)}<span class="slot">{@render slot(id)}</span>{/each}</div><hr />{/if}
          {#if shot.kind !== "video"}<button class="item" type="button" id="viewer-similar" onclick={findSimilar}>Find similar photos</button>{/if}
          {#if shot.kind !== "video" && !inDay}<button class="item" type="button" id="viewer-day" onclick={showDay}>Show in its day</button>{/if}
          <button class="item" type="button" id="viewer-reveal" onclick={reveal}>{revealLabel} <kbd>{kbd("reveal")}</kbd></button>
        </div>
      {/if}
    </span>
  </header>
  <!-- svelte-ignore a11y_no_static_element_interactions (drag to move around a zoomed photo in Edit; the arrow keys and Z work by keyboard) -->
  <div class="viewer-stage" class:zoomed={zoomed && !developing} class:dev-zoomed={developing && ez.k > 1} class:loading={loadingFull && !developing} bind:this={stage} use:pannable={() => zoomed && !developing}
    use:editZoomable={{ active: () => shot.kind !== "video", zoom: zoomBy, pan: (dx, dy) => { if (developing) editPan(dx, dy); else if (zoomed) stage.scrollBy(dx, dy); } }}
    onpointerdowncapture={devDown} onpointermovecapture={devMove} onpointerup={devUp} onpointercancel={devUp}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (click to zoom; Z and Space zoom by keyboard) -->
    {#if shot.kind === "video"}
      {#key shot.view}<VideoPlayer path={shot.view} poster={thumbUrl(shot.thumb, 1280, "view")} start={moments.get(shot.view) ?? 0} />{/key}
    {:else}
    <img id="viewer-img" alt={shot.name} class:under={gpu} style={developing ? zoomStyle : imgZoomStyle} src={imgSrc} data-edited={/[?&]e=/.test(imgSrc) ? "" : undefined} data-zoom={zoomed && !developing ? zk : undefined}
      draggable={!developing && !zoomed} ondragstart={(e) => dragOut(e, shot, [shot])} bind:this={img} onclick={(e) => { if (developing) devClick(e); else zoom(e); }} onload={shownLoaded} oncontextmenu={photoMenu} />
    {/if}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (click to zoom, as the picture outside Edit; Z and Space zoom by keyboard) -->
    {#if developing && editable && !glFailed}<canvas id="viewer-canvas" class:under={!gpu} style={zoomStyle} data-path={shot.view} data-gpu={gpuKind} bind:this={canvas} aria-label={shot.name} onclick={devClick} oncontextmenu={photoMenu}></canvas>{/if}
    {#if clipOn && clipBox && !cropping}<canvas class="clip" id="viewer-clip" aria-hidden="true" bind:this={clipCv}
      style:left={`${clipBox.left}px`} style:top={`${clipBox.top}px`} style:width={`${clipBox.width}px`} style:height={`${clipBox.height}px`}></canvas>{/if}
    {#if cropping && box}<CropOverlay rect={box} bind:crop aspect={aspectRatio()} {ruler} onlevel={level} onorient={cropTurned} />{/if}
    {#if spotTool && box && spotView && !before && editLoaded}<SpotOverlay rect={box} view={spotView} spots={(edit.spots ?? []) as SpotT[]} {brush} bind:selected={spotSel}
      shown={spotsShown} done={spotsDone} aspect={sensorAspect} onadd={addSpot} onmove={moveSpot} onsource={sourceSpot} onwheel={resizeBy} />{/if}
    {#if subjectTool && box && !before && !cropping && subjectsFor === shot}<SubjectOverlay rect={box} {subjects} bind:selected={subjSel} done={subjectsDone} onchange={subjectsChanged} />{/if}
  </div>
  <!-- Safelight: over the photo's corners (the stage's grid area, never scrolled with a zoom). -->
  <div class="over">
    {#if infoOn}<p class="info-chip" id="viewer-info-chip" style:left={`${(photoBox?.left ?? 64) + 8}px`} style:top={`${(photoBox?.top ?? 16) + 8}px`}>{infoWords}</p>{/if}
    {#if marks?.flag === "pick" || marks?.flag === "reject"}
      {#key stampKey}
        <span class="stamp" class:pick={marks.flag === "pick"} class:rej={marks.flag === "reject"} class:fresh={stampFresh && marks.flag === "pick"} aria-hidden="true"
          style:left={photoBox ? `${photoBox.left + photoBox.width - 48}px` : undefined} style:right={photoBox ? undefined : "72px"} style:top={`${(photoBox?.top ?? 16) + 8}px`}>
          <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round">
            {#if marks.flag === "pick"}<path d="M5 12.5l4.5 4.5L19 7.5" />{:else}<path d="M7 7l10 10M17 7L7 17" />{/if}
          </svg>
        </span>
      {/key}
    {/if}
  </div>
  {#if pctShown}<div class="zoom-pct" id="viewer-zoom-pct" aria-hidden="true">{pctShown}</div>{/if}
  {#if hud}{#key hudKey}<div class="hud" id="viewer-hud" aria-hidden="true">{hud}</div>{/key}{/if}
  <button class="nav prev" id="viewer-prev" type="button" aria-label="Previous" onclick={() => step(-1)}>‹</button>
  <button class="nav next" id="viewer-next" type="button" aria-label="Next" onclick={() => step(1)}>›</button>
  <footer class="info" id="viewer-info">
    <span class="exif"><span title={shot.taken.replace("T", " ")}>{taken}</span><span>{shot.files.map((f) => f.name.split(".").pop()!.toUpperCase()).join(" + ")}</span><span>{fmtBytes(shot.files.reduce((a, f) => a + f.size, 0))}</span></span>
    <span class="exif" id="viewer-exif">{#each exif as [pre, val] (pre + val)}<span>{pre}<b>{val}</b></span>{/each}</span>
    {#if lensRep}<span class="exif" id="viewer-lens" title={lensRep.lens ? `${lensRep.lens}: ${lensRep.note}` : lensRep.note}>{lensShort}</span>{/if}
    {#if chips.length}{#key shot.id}<LoupeReadings id="viewer-why" {chips} />{/key}{/if}
    {#if tags.length}<span class="tags">{#each tags as t (t.tag)}<button type="button" class="tag" title={`${Math.round(t.p * 100)}% · find more`} onclick={() => app.search(t.tag)}>{t.tag}</button>{/each}</span>{/if}
    <!-- stream G (G-X6, named hunk): the aesthetic hint, apart from the technical verdicts. -->
    {#if aesthetic && aestheticFor === shot.thumb}<span class="look aesthetic" id="viewer-aesthetic" title={`${aesthetic.words} (score ${aesthetic.score.toFixed(2)}). A hint only: it never changes picks or the cull.`}>{aesthetic.level[0].toUpperCase() + aesthetic.level.slice(1)} picture</span>{/if}
    {#if shot.kind !== "video"}<span class="look" title={shot.kind === "raw" ? "The camera's own rendering, from the preview built into the RAW. Lightroom renders the RAW its own way." : "The camera's own JPEG rendering."}>In-camera colour</span>{/if}
    <span class="spacer"></span>
    <!-- A few keys for what you do here, on one line (every key: ? or the Help menu). -->
    {#if shot.kind !== "video"}<KeyHints class="hint" items={[...(developing ? ["before"] : []), ...(markable ? ["pick", "reject", "unflag"] : []), "prev", "next", ...(inStack ? ["compare"] : []), "loupe-lights", "loupe-info", ["help", -1]]} />{/if}
    {#if shot.kind === "video"}<KeyHints class="hint" items={["video-play", "video-back", "video-forward", ...(markable ? ["pick", "reject"] : []), "prev", "next", ["help", -1]]} />{/if}
  </footer>
  {#if toolsOpen && !(developing && editable) && app.panels}
    <ToolsPanel {shot} targets={toolTargets} picks={toolPicks} before={toolBefore} onbefore={() => (toolBefore = !toolBefore)}
      onpreview={(s) => { toolSrc = s; toolBefore = false; }} ondone={toolDone} />
  {/if}
  {#snippet histogram()}
    <Histogram {hist} shadows={clipShow.shadows} highlights={clipShow.highlights} onclip={toggleClip} onclose={toggleHist}
      note={gpu && hdrOn && hdrReady ? "HDR shown: light past white counts as clipped here" : null}
      info={histInfo}
      edit={developing && editLoaded && !before && !showSuggestion && !cropping ? edit : null}
      onchange={(e, c) => { lookApplied = null; changed(e, c); }} />
  {/snippet}
  {#if histSide}<aside class="side" id="histogram-panel" aria-label="Histogram">{@render histogram()}</aside>{/if}
  {#if developing && editable && app.panels}
    <DevelopPanel top={histShown ? histogram : undefined} {edit} merge={isMerged(shot) ? { kind: shot.stack?.kind === "hdr" ? "hdr" : "nr", frames: shot.stack?.size ?? 0 } : null} disabled={!editLoaded} {cropping} {aspect} {portrait} {custom} onchange={(e, c) => { lookApplied = null; changed(e, c); }} looks={editLoaded ? looksHooks : null} oncrop={toggleCrop} onaspect={setAspect}
      onswap={swapCrop} onrotate={rotate} oncustom={setCustom} {ruler} onruler={toggleRuler} onreset={resetEdit} onexport={exportThis}
      onauto={autoStraighten} {autoBusy} lensNote={lensRep ? (!lensRep.identified ? "Manual lens: not corrected." : lensRep.lens ? `${lensRep.lens}: ${lensRep.note}` : lensRep.note) : null}
      {before} onbefore={() => { before = !before; if (!before) queueRender(); }} {history} onhistory={goToStep}
      oncopy={(t) => { copySettings(t).catch((e) => say.fail("copy the settings", e)); }} onpaste={() => { pasteSettings().catch((e) => say.fail("paste the settings", e)); }}
      pasteCount={pasteTargets.length} canPaste={!!copied?.tools.length} {sizeNote} {origin}
      {spotTool} {spotsShown} {brush} {handCount} spotSelected={spotSel >= 0} onspottool={toggleSpotTool} onspotsshown={() => (spotsShown = !spotsShown)}
      ondeletespot={() => { deleteSpot(); }}
      {dustCount} {dustBusy} {dustViz} canVisualize={!glFailed} ondust={() => { removeDust(); }} ondustviz={toggleDustViz}
      {suggestion} {showSuggestion} onsuggestion={() => { toggleSuggestion(); }} onapplysuggestion={() => { applySuggestion(); }} ondismisssuggestion={() => { dismissSuggestion(); }}
      {subjectTool} subjectCount={subjects.length} onsubjecttool={toggleSubjectTool} />
  {/if}
  <div class="filmstrip" id="filmstrip" aria-hidden="true" hidden={!film} bind:this={strip}
    onwheel={(e) => { if (strip && Math.abs(e.deltaY) > Math.abs(e.deltaX)) { strip.scrollLeft += e.deltaY; e.preventDefault(); } }}>
    {#each v.list.slice(win[0], win[1]) as s, k (s.id + (win[0] + k))}
      {@const i = win[0] + k}
      {@const sid = stackId(s)}
      <button class="film" class:flash={flashed.has(s.thumb)} class:dim={dimmed(i)} class:rej={!s.status && markStore.of(s).flag === "reject"} class:pick={!s.status && markStore.of(s).flag === "pick"}
        class:stacked={!!sid} class:stack-start={!!sid && (i === 0 || stackId(v.list[i - 1]) !== sid)} class:stack-end={!!sid && (i === v.list.length - 1 || stackId(v.list[i + 1]) !== sid)}
        type="button" tabindex="-1" title={s.name} aria-current={i === v.index ? "true" : undefined}
        style:--ar={(s.aspect || 1.5).toFixed(3)} style:--camera={stampOf(s) ? `url("${thumbUrl(s.thumb, 240)}")` : undefined}
        onclick={() => go(i)} draggable="true" ondragstart={(e) => dragOut(e, s, [s])}>
        <!-- stream D2: with its edit (the grid's tile has usually drawn it already); the camera's picture
             shows under it until the edited one arrives, never an empty frame -->
        <img src={thumbUrl(s.thumb, 240, stampOf(s) ? "edit" : undefined, 0, stampOf(s))} alt="" loading="lazy" decoding="async" draggable="false" />
        {#if app.dayCull[s.id]?.suggested}<span class="sug" aria-label="Suggested"></span>{/if}
      </button>
    {/each}
  </div>
</section>

<style>
  .viewer.dev { grid-template-columns: minmax(0, 1fr) 18.75rem; }
  .viewer.dev > :global(.develop) { grid-column: 2; grid-row: 1 / -1; }
  .viewer.dev > :not(:global(.develop)) { grid-column: 1; }
  .viewer:focus { outline: none; /* focus moves into it */ }
  .viewer { position: absolute; inset: 0; z-index: 20; display: grid; grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(0, 1fr) auto auto; background: var(--stage); color: var(--stage-fg); }
  /* One row: a long name ends in an ellipsis; the secondary buttons fold into More (fitBar) before that. */
  .bar { display: flex; flex-wrap: nowrap; align-items: center; gap: 12px; padding: 8px 14px; min-width: 0; border-bottom: 1px solid var(--stage-raised); }
  .bar .name { font: 600 var(--step-1) var(--font-display); white-space: pre; min-width: 0; flex: 0 1 auto; overflow: hidden; text-overflow: ellipsis; }
  .bar > :not(.name, .spacer) { flex: none; }
  .bar .spacer { min-width: 0; }
  .group, .slot { display: flex; align-items: center; gap: 12px; }
  .group:empty { display: none; }
  .more { position: relative; display: inline-flex; }
  .more-pop { position: absolute; right: 0; top: calc(100% + 6px); z-index: 30; min-width: 14rem; display: flex; flex-direction: column; gap: 2px; padding: 4px;
    border-radius: var(--r2); background: var(--stage-raised); border: 1px solid var(--stage-line); box-shadow: var(--e-overlay); animation: pop-in var(--t-quick) var(--ease-out); }
  @keyframes pop-in { from { opacity: 0; translate: 0 -4px; } }
  .more-row, .more-row .slot { display: flex; flex-direction: column; align-items: stretch; gap: 2px; }
  .more-row :global(.btn) { justify-content: flex-start; }
  .more-pop hr { border: 0; border-top: 1px solid var(--stage-line); margin: 4px 2px; width: auto; }
  .more-pop .item { display: flex; justify-content: space-between; gap: 18px; padding: 6px 10px; border: 0; border-radius: var(--r2); background: none; color: var(--stage-fg); text-align: left; font: inherit; cursor: default; }
  .more-pop .item:hover, .more-pop .item:focus-visible { background: var(--accent); color: var(--accent-ink); outline: 2px solid var(--focus); outline-offset: -2px; }
  .more-pop .item kbd { color: inherit; font-size: var(--step--1); }
  .info { min-width: 0; }
  .spacer { flex: 1; }
  .bar :global(.btn.ghost) { color: var(--stage-muted); }
  .bar :global(.btn.ghost:hover) { background: var(--stage-raised); color: var(--stage-fg); }
  /* Stream F: a pressed toggle is raised with an edge; an unpressed one is plain, never faded (J5-13). */
  .bar :global(.btn[aria-pressed="true"]) { background: var(--stage-raised); color: var(--stage-fg); border-color: var(--stage-line); }
  .bar kbd { color: var(--stage-muted); border-color: var(--stage-line); }
  /* Placed, not auto-placed: the histogram's layer shares this cell (an auto-placed stage would move to the next row). */
  .viewer-stage { grid-row: 2; grid-column: 1; position: relative; min-height: 0; overflow: hidden; }
  .viewer-stage canvas { position: absolute; inset: 16px 64px 8px; width: calc(100% - 128px); height: calc(100% - 24px); object-fit: contain; }
  .viewer-stage .under { visibility: hidden; }
  .viewer-stage canvas.clip { inset: auto; pointer-events: none; object-fit: fill; image-rendering: pixelated; z-index: 1; }
  /* The loupe's histogram panel: Edit's panel's place and look, the histogram alone in it. */
  .viewer.dev > .side { grid-column: 2; grid-row: 1 / -1; width: 18.75rem; background: oklch(0.2 0.002 260); border-left: 1px solid oklch(1 0 0 / 0.07); overflow: hidden auto; }
  .viewer-stage img { position: absolute; inset: 16px 64px 8px; width: calc(100% - 128px); height: calc(100% - 24px); object-fit: contain; cursor: zoom-in; }
  .viewer-stage.zoomed { overflow: auto; display: grid; }
  /* Stream DESKUI: sized by the zoom (image px per screen px), centred while smaller than the stage (Fill,
     50%), scrolled when larger; the hand to drag, as Lightroom. */
  .viewer-stage.zoomed img { position: static; margin: auto; max-width: none; max-height: none; cursor: grab; }
  .viewer-stage.zoomed:global(.panning) img { cursor: grabbing; } /* stream E2: drag pans */
  .viewer-stage.dev-zoomed canvas { cursor: grab; }
  .zoom-pct { position: absolute; left: 50%; top: 50%; transform: translate(-50%, -50%); z-index: 5; padding: 6px 12px; border-radius: var(--r2); background: var(--scrim); color: var(--scrim-fg); font: 600 var(--step-1) var(--font-ui); pointer-events: none; }
  .zoom-pick select { min-height: var(--target); padding: 2px 6px; border-radius: var(--r2); border: 1px solid var(--stage-line); background: var(--stage-well); color: var(--stage-fg); font: inherit; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
  .viewer-stage.loading::after { content: "Loading full size…"; position: absolute; left: 50%; top: 50%; translate: -50% -50%; padding: 6px 12px; border-radius: var(--r2); background: var(--scrim); color: var(--scrim-fg); font-size: var(--step--1); }
  .nav { position: absolute; top: 45%; translate: 0 -50%; width: 40px; height: 60px; border: 0; border-radius: var(--r2); font-size: 1.875rem; line-height: 1; background: var(--stage-well); color: var(--stage-fg); cursor: default; }
  .nav:hover { background: var(--stage-raised); }
  .prev { left: 12px; } .next { right: 12px; }
  .info { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 18px; padding: 8px 16px; border-top: 1px solid var(--stage-raised); font-variant-numeric: tabular-nums; }
  /* The camera's words in the UI's font, numbers lined up (tabular), never the code font. */
  .exif { display: flex; gap: 12px; flex-wrap: wrap; color: var(--stage-muted); font-family: var(--font-ui); font-size: var(--step--1); font-variant-numeric: tabular-nums; }
  .exif b { color: var(--stage-fg); font-weight: 600; }
  .tags { display: flex; gap: 4px; flex-wrap: wrap; }
  .tag { font-size: var(--step--1); padding: 2px 8px; border-radius: 99px; border: 0; background: var(--stage-raised); color: var(--stage-fg); cursor: default; }
  .tag:hover { background: var(--accent); color: var(--accent-ink); }
  .look { font-size: var(--step--1); padding: 2px 8px; border-radius: 99px; border: 1px solid var(--stage-raised); color: var(--stage-muted); }
  /* The hint bar is one line: what doesn't fit is left out, never wrapped. */
  .info :global(.hint) { color: var(--stage-muted); flex-wrap: nowrap; white-space: nowrap; overflow: hidden; min-width: 0; max-width: 100%; }
  .info :global(.hint kbd) { color: var(--stage-muted); border-color: var(--stage-line); }
  .marks { display: flex; align-items: center; gap: 8px; font-size: var(--step--1); }
  .marks .flag { font-weight: 600; padding: 2px 8px; border-radius: var(--r1); }
  .marks .pick { background: var(--accent); color: var(--accent-ink); }
  .marks .rej { background: var(--stage-danger); color: var(--accent-ink); }
  .marks .stars { color: var(--accent); letter-spacing: 0.08em; }
  .marks .label::before { content: ""; display: inline-block; width: 10px; height: 10px; border-radius: var(--r1); margin-right: 5px; background: var(--label); vertical-align: -1px; }
  .before { font-size: var(--step--1); font-weight: 600; padding: 2px 8px; border-radius: var(--r1); background: var(--stage-raised); }
  .info :global(.btn) { background: var(--stage-raised); border-color: var(--stage-line); color: var(--stage-fg); padding: 5px 12px; }
  /* Scrolled by the step's effect (a glide for one step, at once for a held key or a jump): no CSS smoothing. */
  .filmstrip { display: flex; gap: 4px; align-items: center; height: 92px; padding: 8px 12px; overflow-x: auto; overflow-y: hidden; background: var(--stage-well); border-top: 1px solid var(--stage-raised); scrollbar-width: thin; }
  .film { flex: none; height: 72px; aspect-ratio: var(--ar); padding: 0; border: 0; border-radius: var(--r1); overflow: hidden; background: var(--stage); opacity: 0.62; cursor: default; outline: 2px solid transparent; outline-offset: 1px; transition: opacity var(--t-quick), outline-color var(--t-glide) var(--ease-out); }
  /* Undo changed this photo (not the one on screen): its frame lights up for a moment. */
  .film.flash { opacity: 1; outline-color: var(--stage-focus); }
  .film:hover { opacity: 0.9; }
  .film[aria-current="true"] { opacity: 1; outline-color: var(--accent); }
  .film.dim { filter: grayscale(0.6) brightness(0.7); }
  .film img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .film { background-image: var(--camera, none); background-size: cover; background-position: center; }
  /* stream E: marks and stacks in the filmstrip (a bracket under each stack's frames, J3-03). */
  .film { position: relative; }
  .film.rej img { opacity: 0.4; filter: grayscale(0.7); }
  .film.pick { box-shadow: inset 0 0 0 2px var(--accent); }
  .film.stacked { box-shadow: 0 5px 0 -2px var(--accent-soft); }
  .film.stack-start { margin-left: 8px; }
  .film.stack-end { margin-right: 8px; }
  .film .sug { position: absolute; right: 3px; top: 3px; width: 9px; height: 9px; border-radius: 50%; border: 2px solid var(--accent); box-sizing: border-box; }
  .viewer.dev .next { right: calc(18.75rem + 12px); }

  /* ---- Safelight ---- */
  /* Tile → loupe: the opened tile's picture grows into this one (Tile.svelte's zoomOpen). */
  /* Overlays on the stage's grid area: they don't scroll with a zoomed photo. */
  .over { position: absolute; grid-row: 2; grid-column: 1; inset: 0; pointer-events: none; overflow: hidden; z-index: 4; }
  .info-chip { position: absolute; margin: 0; max-width: calc(100% - 144px); padding: 4px 10px; border-radius: var(--r2); background: var(--scrim); color: var(--scrim-fg);
    font: 500 var(--step--1) var(--font-mono); font-variant-numeric: tabular-nums; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  /* The pick stamp: 40 px, one bounce in, a hold, then it settles to the badge it stays as. Reject: a ✕ (shape, not only colour). */
  .stamp { position: absolute; width: 40px; height: 40px; border-radius: 50%; display: grid; place-items: center; box-sizing: border-box; scale: 0.6; transform-origin: top right; box-shadow: var(--e-float); }
  .stamp.pick { background: var(--accent); color: var(--accent-ink); }
  .stamp.rej { background: var(--scrim); color: var(--danger); border: 2px solid var(--danger); }
  .stamp.fresh { animation: stamp-in var(--t-zoom) var(--ease-spring) both, stamp-settle var(--t-glide) var(--ease-out) calc(var(--t-zoom) + var(--t-dissolve)) forwards; }
  @keyframes stamp-in { from { scale: 0; opacity: 0; } to { scale: 1; opacity: 1; } }
  @keyframes stamp-settle { from { scale: 1; } to { scale: 0.6; } }
  /* Floating chrome dissolves while you look (2 s without a pointer move): the arrows go, the header and
     footer step back to 0.35; all back at once under the pointer, and never while focus is inside. */
  .nav { transition: opacity var(--t-quick) var(--ease-out); }
  .viewer.idle .viewer-stage:not(.zoomed, .dev-zoomed) { cursor: none; }
  .viewer.idle .nav:not(:focus-visible) { opacity: 0; transition-duration: var(--t-dissolve); }
  /* The header and footer stay readable when idle (WCAG 1.4.3: a control you can use must meet contrast);
     they recede only when you lower the lights (L). */
  /* L: dimmed, the panels step back (full under the pointer or with focus inside); off, only the photo, its
     pick stamp and info chip (.over) and the brief HUD. Down slowly (--t-dissolve), back at once (--t-quick). */
  .viewer { transition: background-color var(--t-quick) var(--ease-out); }
  .viewer > :global(:not(.viewer-stage, .over, .zoom-pct, .hud, .nav)) { transition: opacity var(--t-quick) var(--ease-out); }
  .viewer:is(.lights-dim, .lights-off) > :global(:not(.viewer-stage, .over, .zoom-pct, .hud, .nav)) { transition-duration: var(--t-dissolve); }
  .viewer.lights-dim > :global(:not(.viewer-stage, .over, .zoom-pct, .hud, :hover, :focus-within)) { opacity: 0.25; }
  .viewer.lights-off > :global(:not(.viewer-stage, .over, .zoom-pct, .hud, :focus-within)) { opacity: 0; pointer-events: none; }
  .viewer.lights-off { background: var(--stage-well); transition-duration: var(--t-dissolve); }
  /* The HUD with the lights down: a flag, stars or a label, for 700 ms, in the middle. */
  .hud { position: absolute; left: 50%; top: 50%; translate: -50% -50%; z-index: 6; padding: 10px 18px; border-radius: var(--r3); background: var(--scrim); color: var(--scrim-fg);
    font: 600 var(--step-2) var(--font-ui); font-variant-numeric: tabular-nums; white-space: nowrap; pointer-events: none; box-shadow: var(--e-float); animation: hud-in var(--t-quick) var(--ease-out); }
  .viewer.dev .hud { left: calc(50% - 9.375rem); }
  @keyframes hud-in { from { opacity: 0; scale: 0.96; } }
  @media (forced-colors: active) { .stamp { border: 2px solid CanvasText; } .info-chip { border: 1px solid CanvasText; } }
</style>
