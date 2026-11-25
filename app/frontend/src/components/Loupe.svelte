<script lang="ts">
  import VideoPlayer from "./VideoPlayer.svelte";
  // One photo large inside the centre pane, filmstrip below (Lightroom-style). Click to zoom 100%.
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { thumbUrl } from "../lib/api";
  import { fmtBytes, fmtN, store } from "../lib/format";
  import { untrack } from "svelte";
  import { NO_EDIT, type Edit, type Meta, type Shot, type TagScore } from "../lib/types";
  import Icon from "./Icon.svelte";
  import DevelopPanel from "./DevelopPanel.svelte";
  import CropOverlay from "./CropOverlay.svelte";
  import { GlDevelop } from "../lib/gldevelop";

  const v = $derived(app.viewer!);
  const shot = $derived(v.list[v.index]);
  let film = $state(store.get("filmstrip", true));
  let zoomed = $state(false), loadingFull = $state(false);
  let src = $state("");
  let meta = $state<Meta | null>(null);
  let tags = $state<TagScore[]>([]);
  let stage: HTMLDivElement, strip: HTMLDivElement | undefined = $state();
  let img = $state<HTMLImageElement>() as HTMLImageElement; // absent while a video is shown

  // ---- Develop ----
  let developing = $state(store.get("developing", false));
  let edit = $state<Edit>({ ...NO_EDIT });
  // Whose settings `edit` holds: until this shot's getEdit returns, the panel is off and changes are
  // ignored, so the previous photo's settings can never be saved onto this one.
  let editFor = $state<Shot | null>(null);
  const editLoaded = $derived(editFor === shot);
  let cropping = $state(false);
  let cropShot: Shot | null = null; // the photo the crop being drawn belongs to
  let ruler = $state(false);
  let aspect = $state("free");
  let exporting = $state(false);
  let devSrc = $state<string | null>(null);
  let box = $state<{ left: number; top: number; width: number; height: number } | null>(null);
  let crop = $state<[number, number, number, number]>([0, 0, 1, 1]);
  let renderTimer: ReturnType<typeof setTimeout> | undefined, saveTimer: ReturnType<typeof setTimeout> | undefined, renderSeq = 0;
  const editable = $derived(shot.kind !== "video");
  // GPU rendering (WebGL2); without it, Rust renders each change.
  let canvas = $state<HTMLCanvasElement>();
  let gl: GlDevelop | null = null, frame = 0;
  let glFailed = $state(false);
  let glShot = $state<unknown>(null);
  const gpu = $derived(developing && editable && !glFailed && glShot === shot);
  $effect(() => {
    if (!canvas) { gl?.dispose(); gl = null; return; }
    try { gl = new GlDevelop(canvas); } catch { glFailed = true; gl = null; }
    // Give the GPU context back when the canvas goes (WebView2 allows only a few at once).
    return () => { gl?.dispose(); gl = null; };
  });
  // The pending save carries its own path and edit, taken when the change was made: stepping to the
  // next photo flushes it, so an edit can never land on the wrong photo or be lost.
  let pendingSave: { path: string; edit: Edit } | null = null;
  function flushSave() {
    clearTimeout(saveTimer);
    const p = pendingSave;
    pendingSave = null;
    if (p) commands.saveEdit(p.path, p.edit).catch((e) => app.showToast(`Couldn't save the edit: ${e}`, true));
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
    pendingSave = { path: s.view, edit: e };
    saveTimer = setTimeout(flushSave, 400);
  }
  $effect(() => () => { commitCrop(); flushSave(); }); // leaving the viewer
  let lastShot: Shot | null = null;
  $effect(() => {
    const s = shot;
    untrack(() => {
      commitCrop();
      flushSave();
      if (s !== lastShot) { lastShot = s; edit = { ...NO_EDIT }; editFor = null; crop = [0, 0, 1, 1]; devSrc = null; }
    });
    if (!developing || !editable) { devSrc = null; return; }
    glShot = null;
    if (!glFailed) {
      const im = new Image();
      im.crossOrigin = "anonymous";
      im.src = thumbUrl(s.view, 2560);
      im.onload = () => {
        if (shot !== s || !gl) return;
        try { gl.setImage(im); glShot = s; queueRender(); } catch { glFailed = true; queueRender(); }
      };
    }
    if (untrack(() => editFor) !== s) {
      commands.getEdit(s.view).then((e) => {
        if (shot !== s) return;
        edit = { ...NO_EDIT, ...e }; editFor = s;
        crop = e.crop ?? [0, 0, 1, 1];
        queueRender();
      }).catch((e) => { if (shot === s) app.showToast(`Couldn't read the edit: ${e}`, true); });
    } else untrack(queueRender);
  });
  function queueRender() {
    if (gl && glShot === shot) {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => { gl?.render($state.snapshot(edit) as Edit, !cropping); measure(); });
      return;
    }
    clearTimeout(renderTimer);
    renderTimer = setTimeout(async () => {
      const s = shot, seq = ++renderSeq;
      const e = cropping ? { ...$state.snapshot(edit), crop: null } : ($state.snapshot(edit) as Edit);
      try { const url = await commands.developPreview(s.view, e, 1600); if (seq === renderSeq && shot === s) devSrc = url; } catch (err) { app.showToast(String(err), true); }
    }, 50);
  }
  function changed(e: Edit) {
    if (!editLoaded) return;
    edit = e;
    queueRender();
    clearTimeout(saveTimer);
    pendingSave = { path: shot.view, edit: $state.snapshot(e) as Edit };
    saveTimer = setTimeout(flushSave, 400);
  }
  export function toggleDevelop() {
    if (!editable) return;
    if (developing) commitCrop();
    developing = !developing; store.set("developing", developing);
    if (!developing) { flushSave(); devSrc = null; }
  }
  export function toggleCrop() {
    if (!developing) toggleDevelop();
    if (cropping) commitCrop();
    else { crop = edit.crop ?? [0, 0, 1, 1]; cropShot = shot; cropping = true; }
    queueRender();
  }
  export function leaveTools() {
    if (cropping) { toggleCrop(); return true; }
    if (developing) { toggleDevelop(); return true; }
    return false;
  }
  function setAspect(a: string) {
    aspect = a;
    if (!cropping) toggleCrop();
    const r = aspectRatio();
    const fa = frameAspect();
    if (!r || !fa) return;
    const frame = fa;
    // Largest centred rectangle of that aspect inside the frame.
    let w = 1, h = frame / r;
    if (h > 1) { h = 1; w = r / frame; }
    crop = [(1 - w) / 2, (1 - h) / 2, w, h];
  }
  function aspectRatio() {
    if (aspect === "free") return null;
    if (aspect === "original") return frameAspect();
    return +aspect;
  }
  // Where the image is drawn inside its box (object-fit: contain), for the crop overlay.
  function frameAspect() {
    if (gpu && gl?.w) return gl.w / gl.h;
    return img?.naturalWidth ? img.naturalWidth / img.naturalHeight : null;
  }
  function measure() {
    const el: HTMLElement | undefined = gpu ? canvas : img;
    const nw = gpu ? canvas!.width : img?.naturalWidth, nh = gpu ? canvas!.height : img?.naturalHeight;
    if (!el || !stage || !nw || !nh) return;
    const r = el.getBoundingClientRect(), sr = stage.getBoundingClientRect();
    const s2 = Math.min(r.width / nw, r.height / nh);
    const w = nw * s2, h = nh * s2;
    box = { left: r.left - sr.left + (r.width - w) / 2, top: r.top - sr.top + (r.height - h) / 2, width: w, height: h };
  }
  function toggleRuler() {
    ruler = !ruler;
    if (ruler && !cropping) toggleCrop();
  }
  function level(delta: number) {
    const a = Math.max(-15, Math.min(15, Math.round((edit.angle + delta) * 10) / 10));
    changed({ ...edit, angle: a });
    ruler = false;
  }
  async function exportThis() {
    exporting = true;
    try {
      const [out] = await commands.exportPhotos([shot.view], 92);
      app.showToast(`Exported ${out.split(/[\\/]/).pop()}`, false, ["Show", () => commands.reveal(out)]);
    } catch (e) { app.showToast(String(e), true); }
    exporting = false;
  }

  $effect(() => {
    const s = shot;
    zoomed = false; loadingFull = false; meta = null;
    src = thumbUrl(s.thumb, 400); // instant from cache, then sharpen
    const big = new Image();
    big.src = thumbUrl(s.kind === "video" ? s.thumb : s.view, 2560);
    big.onload = () => { if (shot === s && !zoomed) src = big.src; };
    for (const n of [1, -1]) {
      const o = v.list[(v.index + n + v.list.length) % v.list.length];
      if (o) new Image().src = thumbUrl(o.kind === "video" ? o.thumb : o.view, 2560);
    }
    tags = [];
    if (s.kind !== "video") commands.exif(s.thumb).then((m) => { if (shot === s) meta = m; }).catch(() => {});
    if (s.kind !== "video" && app.ai.available) commands.shotTags(s.thumb).then((t) => { if (shot === s) tags = t; }).catch(() => {});
  });
  $effect(() => {
    const i = v.index;
    const el = strip?.children[i] as HTMLElement | undefined;
    if (el && strip) strip.scrollLeft = el.offsetLeft - strip.clientWidth / 2 + el.offsetWidth / 2;
  });

  export function step(d: number) { go(v.index + d); }
  function go(i: number) { commitCrop(); flushSave(); v.index = (i + v.list.length) % v.list.length; }
  /** Back to the grid, keeping a crop being drawn. */
  export function close() { commitCrop(); flushSave(); app.viewer = null; }
  export function toggleFilm() { film = !film; store.set("filmstrip", film); }
  export function unzoom() { if (!zoomed) return false; zoomed = false; src = thumbUrl(shot.view, 2560); return true; }
  function zoom(e: MouseEvent) {
    if (shot.kind === "video") return;
    if (zoomed) { unzoom(); return; }
    const r = img.getBoundingClientRect();
    const fx = (e.clientX - r.left) / r.width, fy = (e.clientY - r.top) / r.height;
    const s = shot, full = new Image();
    full.src = thumbUrl(s.view, 8192);
    zoomed = true; loadingFull = true;
    full.onload = () => {
      if (shot !== s) return;
      src = full.src; loadingFull = false;
      requestAnimationFrame(() => { stage.scrollLeft = fx * img.naturalWidth - stage.clientWidth / 2; stage.scrollTop = fy * img.naturalHeight - stage.clientHeight / 2; });
    };
  }
  const exif = $derived(meta ? [
    meta.model && ["", meta.model], meta.lens && ["", meta.lens], meta.focal && ["", `${Math.round(meta.focal)} mm`],
    meta.aperture && ["f/", String(+meta.aperture.toFixed(1))],
    meta.shutter && ["", meta.shutter >= 1 ? `${+meta.shutter.toFixed(1)} s` : `1/${Math.round(1 / meta.shutter)} s`],
    meta.iso && ["ISO ", String(meta.iso)],
  ].filter(Boolean) as [string, string][] : []);
  const dimmed = (i: number) => { const s = v.list[i]; return !!s.status && (s.status !== "new" || (app.imp?.sel ? !app.imp.sel.has(s.id) : false)); };
</script>

<svelte:window onresize={measure} />

<section id="viewer" class="viewer" class:dev={developing && editable} aria-label="Photo">
  <header class="bar">
    <button class="btn ghost" id="viewer-close" type="button" onclick={close}><Icon name="back" /> Grid <kbd>G</kbd></button>
    <span class="name" id="viewer-title">{shot.name}  ·  {v.index + 1} of {fmtN(v.list.length)}</span>
    <span class="spacer"></span>
    {#if editable}<button class="btn ghost" id="develop-toggle" type="button" aria-pressed={developing} onclick={toggleDevelop}>Edit <kbd>D</kbd></button>{/if}
    <button class="btn ghost" id="filmstrip-toggle" type="button" aria-pressed={film} onclick={toggleFilm}><Icon name="film" /> Filmstrip <kbd>F6</kbd></button>
  </header>
  <div class="viewer-stage" class:zoomed class:loading={loadingFull} bind:this={stage}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
    {#if shot.kind === "video"}
      {#key shot.view}<VideoPlayer path={shot.view} poster={thumbUrl(shot.thumb, 1280)} />{/key}
    {:else}
    <img id="viewer-img" alt={shot.name} class:under={gpu} src={developing && devSrc ? devSrc : src} bind:this={img} onclick={(e) => { if (!developing) zoom(e); }} onload={measure} />
    {/if}
    {#if developing && editable && !glFailed}<canvas id="viewer-canvas" class:under={!gpu} data-path={shot.view} bind:this={canvas} aria-label={shot.name}></canvas>{/if}
    {#if cropping && box}<CropOverlay rect={box} bind:crop aspect={aspectRatio()} {ruler} onlevel={level} />{/if}
  </div>
  <button class="nav prev" id="viewer-prev" type="button" aria-label="Previous" onclick={() => step(-1)}>‹</button>
  <button class="nav next" id="viewer-next" type="button" aria-label="Next" onclick={() => step(1)}>›</button>
  <footer class="info" id="viewer-info">
    <span class="exif num"><span>{shot.taken.replace("T", " ")}</span><span>{shot.files.map((f) => f.name.split(".").pop()!.toUpperCase()).join(" + ")}</span><span>{fmtBytes(shot.files.reduce((a, f) => a + f.size, 0))}</span></span>
    <span class="exif" id="viewer-exif">{#each exif as [pre, val] (pre + val)}<span>{pre}<b>{val}</b></span>{/each}</span>
    {#if tags.length}<span class="tags">{#each tags as t (t.tag)}<button type="button" class="tag" title={`${Math.round(t.p * 100)}% · find more`} onclick={() => app.search(t.tag)}>{t.tag}</button>{/each}</span>{/if}
    {#if shot.kind !== "video"}<span class="look" title={shot.kind === "raw" ? "The camera's own rendering, from the preview built into the RAW. Lightroom renders the RAW its own way." : "The camera's own JPEG rendering."}>In-camera colour</span>{/if}
    <span class="spacer"></span>
    {#if shot.kind !== "video"}<span class="hint">Click to zoom 100%</span>{/if}
    <button class="btn" type="button" onclick={() => commands.reveal(shot.thumb)}>Show in folder</button>
  </footer>
  {#if developing && editable}
    <DevelopPanel {edit} disabled={!editLoaded} {cropping} {aspect} {exporting} onchange={changed} oncrop={toggleCrop} onaspect={setAspect}
      {ruler} onruler={toggleRuler} onreset={() => { crop = [0, 0, 1, 1]; changed({ ...NO_EDIT }); }} onexport={exportThis} />
  {/if}
  <div class="filmstrip" id="filmstrip" role="listbox" aria-label="Filmstrip" hidden={!film} bind:this={strip}
    onwheel={(e) => { if (strip && Math.abs(e.deltaY) > Math.abs(e.deltaX)) { strip.scrollLeft += e.deltaY; e.preventDefault(); } }}>
    {#each v.list as s, i (s.id + i)}
      <button class="film" class:dim={dimmed(i)} type="button" role="option" tabindex="-1" title={s.name} aria-selected={i === v.index}
        style:--ar={(s.aspect || 1.5).toFixed(3)} onclick={() => go(i)}>
        <img src={thumbUrl(s.thumb, 240)} alt="" loading="lazy" decoding="async" draggable="false" />
      </button>
    {/each}
  </div>
</section>

<style>
  .viewer.dev { grid-template-columns: minmax(0, 1fr) 300px; }
  .viewer.dev > :global(.develop) { grid-column: 2; grid-row: 1 / -1; }
  .viewer.dev > :not(:global(.develop)) { grid-column: 1; }
  .viewer { position: absolute; inset: 0; z-index: 20; display: grid; grid-template-rows: auto minmax(0, 1fr) auto auto; background: oklch(0.17 0.002 260); color: oklch(0.94 0 0); }
  .bar { display: flex; align-items: center; gap: 12px; padding: 8px 14px; border-bottom: 1px solid oklch(1 0 0 / 0.07); }
  .bar .name { font: 600 var(--step-1) var(--font-display); white-space: pre; }
  .spacer { flex: 1; }
  .bar :global(.btn.ghost) { color: oklch(0.82 0 0); }
  .bar :global(.btn.ghost:hover) { background: oklch(1 0 0 / 0.07); color: oklch(0.96 0 0); }
  .bar :global(.btn[aria-pressed="false"]) { opacity: 0.6; }
  .bar kbd { color: oklch(0.65 0 0); border-color: oklch(1 0 0 / 0.15); }
  .viewer-stage { position: relative; min-height: 0; overflow: hidden; }
  .viewer-stage canvas { position: absolute; inset: 16px 64px 8px; width: calc(100% - 128px); height: calc(100% - 24px); object-fit: contain; }
  .viewer-stage .under { visibility: hidden; }
  .viewer-stage img { position: absolute; inset: 16px 64px 8px; width: calc(100% - 128px); height: calc(100% - 24px); object-fit: contain; cursor: zoom-in; }
  .viewer-stage.zoomed { overflow: auto; }
  .viewer-stage.zoomed img { position: static; width: auto; height: auto; max-width: none; max-height: none; cursor: zoom-out; }
  .viewer-stage.loading::after { content: "Loading full size…"; position: absolute; left: 50%; top: 50%; translate: -50% -50%; padding: 6px 12px; border-radius: 6px; background: oklch(0 0 0 / 0.6); color: oklch(0.9 0 0); font-size: var(--step--1); }
  .nav { position: absolute; top: 45%; translate: 0 -50%; width: 40px; height: 60px; border: 0; border-radius: 8px; font-size: 30px; line-height: 1; background: oklch(1 0 0 / 0.05); color: oklch(0.94 0 0); cursor: default; }
  .nav:hover { background: oklch(1 0 0 / 0.12); }
  .prev { left: 12px; } .next { right: 12px; }
  .info { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 18px; padding: 8px 16px; border-top: 1px solid oklch(1 0 0 / 0.07); font-variant-numeric: tabular-nums; }
  .exif { display: flex; gap: 14px; flex-wrap: wrap; color: oklch(0.80 0 0); font-family: var(--font-mono); font-size: var(--step--1); }
  .exif b { color: oklch(0.96 0 0); font-weight: 600; }
  .tags { display: flex; gap: 4px; flex-wrap: wrap; }
  .tag { font-size: var(--step--1); padding: 2px 8px; border-radius: 99px; border: 0; background: oklch(1 0 0 / 0.09); color: oklch(0.92 0 0); cursor: default; }
  .tag:hover { background: var(--accent); color: var(--accent-ink); }
  .look { font-size: var(--step--1); padding: 2px 8px; border-radius: 99px; border: 1px solid oklch(1 0 0 / 0.18); color: oklch(0.9 0 0); }
  .info .hint { color: oklch(0.6 0 0); }
  .info :global(.btn) { background: oklch(1 0 0 / 0.06); border-color: oklch(1 0 0 / 0.1); color: oklch(0.9 0 0); padding: 5px 12px; }
  .filmstrip { display: flex; gap: 4px; align-items: center; height: 92px; padding: 8px 12px; overflow-x: auto; overflow-y: hidden; scroll-behavior: smooth; background: oklch(0.14 0.002 260); border-top: 1px solid oklch(1 0 0 / 0.07); scrollbar-width: thin; }
  .film { flex: none; height: 72px; aspect-ratio: var(--ar); padding: 0; border: 0; border-radius: 3px; overflow: hidden; background: oklch(0.2 0 0); opacity: 0.62; cursor: default; outline: 2px solid transparent; outline-offset: 1px; transition: opacity 0.12s; }
  .film:hover { opacity: 0.9; }
  .film[aria-selected="true"] { opacity: 1; outline-color: var(--accent); }
  .film.dim { filter: grayscale(0.6) brightness(0.7); }
  .film img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .viewer.dev .next { right: 312px; }
</style>
