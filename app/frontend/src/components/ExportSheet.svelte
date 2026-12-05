<script lang="ts">
  // stream D: the Export sheet (J5-03…J5-08). What (this photo, the day's picks or the selection), a
  // preset for the job (from Rust: EXPORT_PRESETS) or your own size and quality, sharpening for
  // screens, HDR (ADR 0029: a gain map for photos developed from their raw), names, what happens when a file is already there, which metadata goes, a picture or text
  // watermark (stream D2: text, shadow; stream WATERMARK: your saved watermarks, ticked while they're on in
  // Settings, unticked here for this export only; "Save as my watermark" keeps the one made here), and where the files go; then progress with Cancel and a result that stays until you
  // close it, with Show in folder and Copy path. The last choices are remembered.
  import { onMount, tick } from "svelte";
  import { app } from "../lib/state.svelte";
  import { commands, events, EXPORT_PRESETS } from "../lib/bindings";
  import type { Clash, Corner, ExportPlan_Serialize as Plan, ExportReport_Serialize as Report, Naming, Options_Serialize as Options, Size } from "../lib/bindings";
  import { plural, os, store } from "../lib/format";
  import { announce, announceProgress } from "../lib/announce"; // stream F
  import { say, problemText } from "../lib/messages.svelte";
  import { CORNERS, cornerText, markOf } from "../lib/watermarks"; // stream WATERMARK
  import type { SavedWatermark } from "../lib/types";

  const src = app.exportOpen!;
  let dlg: HTMLDialogElement;
  type What = "current" | "picks" | "selected";
  let what = $state<What>(src.current.length ? (src.selected.length > 1 ? "selected" : "current") : src.selected.length ? "selected" : "picks");
  const photos = $derived(what === "current" ? src.current : what === "picks" ? src.picks : src.selected);

  const DEFAULT: Options = { size: { kind: "long_edge", px: 2048 }, quality: 80, sharpen: true, include: { camera: true, caption: true, keywords: true, location: false }, watermarks: [], naming: { kind: "original" }, clash: "keep_both", hdr: false };
  type Mark = { kind: "picture" | "text"; image: string; text: string; corner: Corner; size: number; opacity: number; shadow: boolean };
  const MARK: Mark = { kind: "picture", image: "", text: "", corner: "bottom_right", size: 0.15, opacity: 0.8, shadow: false };
  const saved = store.get<{ opts: Options; preset: string; dest: string | null; useMark: boolean; mark: Partial<Mark> }>("export", {
    opts: DEFAULT, preset: "sharing", dest: null, useMark: false, mark: MARK,
  });
  let opts = $state<Options>({ ...DEFAULT, ...saved.opts, include: { ...DEFAULT.include, ...saved.opts.include } });
  let preset = $state(saved.preset);
  let dest = $state<string | null>(saved.dest);
  let useMark = $state(saved.useMark);
  let mark = $state<Mark>({ ...MARK, ...saved.mark });
  // Your saved watermarks: each ticked when it's on; a tick changed here is for this export only.
  let marks = $state<SavedWatermark[]>(app.settings?.watermarks ?? []);
  let useSaved = $state<boolean[]>((app.settings?.watermarks ?? []).map((m) => m.on));
  // Name fields kept apart from the choice, so switching back and forth keeps what was typed.
  const was = saved.opts.naming ?? { kind: "original" };
  let suffix = $state(was.kind === "suffix" ? was.text : "web");
  let seqName = $state(src.event || (was.kind === "sequence" ? was.name : "") || src.title);
  let naming = $state<Naming["kind"]>(was.kind);

  let plan = $state<Plan | null>(null);
  let running = $state(false);
  let done = $state(0), total = $state(0);
  let report = $state<Report | null>(null);
  // Stream F: progress is said now and then, the result once (with its own words, errors at once).
  $effect(() => { if (running && total) announceProgress("export", `Exporting ${done} of ${total}`, done === 0); });
  $effect(() => {
    const r = report;
    if (r) announce(`${r.cancelled ? "Stopped: " : ""}${plural(r.written, "photo")} exported${r.failed ? `, ${r.failed} failed` : ""}.`, r.failed > 0);
  });
  let problem = $state<string | null>(null);
  // The result shows at the top of the sheet and is brought into view when the export ends (the body
  // may be scrolled down to the watermark by then).
  let resultEl = $state<HTMLDivElement>();
  async function showResult() {
    await tick();
    const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
    resultEl?.scrollIntoView({ block: "nearest", behavior: reduce ? "auto" : "smooth" });
  }

  function applyPreset(id: string) {
    const p = EXPORT_PRESETS.find((x) => x.id === id);
    if (!p) return;
    preset = id;
    opts = { ...opts, size: { ...p.size } as Size, quality: p.quality, sharpen: p.sharpen, include: { ...opts.include, location: p.location } };
  }
  /** Any change by hand makes it your own (no preset shown pressed). */
  const custom = () => (preset = "custom");
  const sizeKind = $derived(opts.size.kind);
  function setSizeKind(k: Size["kind"]) {
    custom();
    opts.size = k === "full" ? { kind: "full" } : k === "long_edge" ? { kind: "long_edge", px: 2048 } : { kind: "fit", w: 1080, h: 1350 };
  }
  const num = (v: string, d: number) => { const n = Math.round(+v); return Number.isFinite(n) && n >= 16 ? Math.min(n, 16384) : d; };

  const finalOptions = (): Options => ({
    ...$state.snapshot(opts) as Options,
    naming: naming === "suffix" ? { kind: "suffix", text: suffix } : naming === "sequence" ? { kind: "sequence", name: seqName, start: 1 } : { kind: "original" },
    watermarks: [...marks.filter((_, i) => useSaved[i]).map(markOf), ...(oneOff() ? [oneOff()!] : [])],
  });
  /** The watermark made in this sheet, if it's ticked and complete. */
  const oneOff = () => !useMark ? null
    : mark.kind === "text" ? (mark.text.trim() ? { image: "", text: mark.text, corner: mark.corner, size: mark.size, opacity: mark.opacity, shadow: mark.shadow } : null)
    : mark.image ? { image: mark.image, text: null, corner: mark.corner, size: mark.size, opacity: mark.opacity, shadow: mark.shadow } : null;
  /** "Save as my watermark": the one made here joins your watermarks (on), and is ticked from the list. */
  let savingMark = $state(false);
  async function saveMark() {
    const w = oneOff();
    if (!w) { problem = mark.kind === "text" ? "Write the watermark's text first." : "Choose a picture for the watermark first."; return; }
    savingMark = true;
    try {
      const name = mark.kind === "text" ? mark.text.trim().split("\n")[0].slice(0, 40) : name_(mark.image).replace(/\.[^.]+$/, "");
      const list = (await commands.watermarkSave({ ...w, name, on: true })) as SavedWatermark[];
      const ticks = list.map((m) => { const i = marks.findIndex((o) => o.name.toLowerCase() === m.name.toLowerCase()); return i >= 0 && m.name.toLowerCase() !== name.toLowerCase() ? useSaved[i] : true; });
      marks = list; useSaved = ticks; useMark = false; problem = null;
      if (app.settings) app.settings.watermarks = list;
      say.note(`Saved as your watermark: Settings › Watermarks`);
    } catch (e) { problem = problemText(e, "save the watermark"); } finally { savingMark = false; }
  }

  $effect(() => {
    const first = photos[0], size = $state.snapshot(opts.size) as Size, d = dest;
    if (!first) { plan = null; return; }
    commands.exportPlan(first, size, d).then((p) => (plan = p as Plan)).catch(() => (plan = null));
  });

  onMount(() => {
    dlg.showModal();
    const off = events.exportProgress.listen(({ payload: [d, t] }) => { done = d; total = t; });
    return () => { off.then((f) => f()); };
  });

  function remember() {
    store.set("export", { opts: finalOptions(), preset, dest, useMark, mark: $state.snapshot(mark) });
  }
  async function go() {
    if (running || !photos.length) return;
    if (useMark && mark.kind === "picture" && !mark.image) { problem = "Choose a picture for the watermark, or untick Watermark."; return; }
    if (useMark && mark.kind === "text" && !mark.text.trim()) { problem = "Write the watermark's text, or untick Watermark."; return; }
    problem = null; report = null; running = true; done = 0; total = photos.length;
    remember();
    try {
      report = (await commands.exportPhotos([...photos], finalOptions(), dest)) as Report;
    } catch (e) { problem = problemText(e, "export the photos"); } finally { running = false; }
    showResult();
  }
  function close() {
    if (running) commands.exportCancel();
    dlg.close();
    app.exportOpen = null;
    if (report?.written) {
      const r = report, out = r.results.find((x) => x.out && !x.skipped)?.out ?? null;
      say.note(`Exported ${plural(r.written, "photo")} to ${r.folders[0] ?? "your exports folder"}`, out ? { label: reveal, run: () => commands.reveal(out) } : undefined);
    }
  }
  async function chooseFolder() {
    const f = await commands.pickFolder("Export to this folder", dest ?? plan?.folder ?? null);
    if (f) dest = f;
  }
  async function chooseMark() {
    const f = await commands.pickImage();
    if (f) { mark.image = f; mark.kind = "picture"; useMark = true; }
  }
  const name = (p: string) => p.split(/[\\/]/).pop() ?? p;
  const name_ = name;
  const reveal = os.reveal;
  const firstOut = $derived(report?.results.find((r) => r.out)?.out ?? null);
  /** The export went through (something written, nothing failed): Done leads, Export again steps back. */
  const finished = $derived(!running && !!report && report.written > 0 && !report.failed && !report.cancelled);
  let doneBtn = $state<HTMLButtonElement>();
  // The focus moves to Done once the export ends (Enter closes the sheet; never while it runs).
  $effect(() => { if (finished && doneBtn) doneBtn.focus({ preventScroll: true }); });
  let copiedPath = $state(false);
  async function copyPath() {
    try { await navigator.clipboard.writeText(report?.folders[0] ?? ""); copiedPath = true; setTimeout(() => (copiedPath = false), 1500); } catch (e) { problem = problemText(e, "copy the folder's path"); }
  }
  const sizeText = (s: Size) => s.kind === "full" ? "full size" : s.kind === "long_edge" ? `${s.px} px long edge` : `fits ${s.w} × ${s.h}`;
</script>

<dialog id="export" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); close(); }}>
  <header>
    <h1>Export</h1>
    <p>{src.title}</p>
  </header>
  <div class="body">
    {#if problem}<p class="problem" role="alert" id="export-problem">{problem}</p>{/if}
    {#if report}
      <div class="result" id="export-result" bind:this={resultEl}>
        <p><b>{report.cancelled ? "Stopped: " : ""}{plural(report.written, "photo")} exported{report.skipped ? `, ${report.skipped} already there (skipped)` : ""}{report.failed ? `, ${report.failed} failed` : ""}.</b></p>
        {#each report.folders as f (f)}<p class="folder" data-folder={f}>{f}</p>{/each}
        {#if report.failed}<ul class="failures">{#each report.results.filter((r) => r.error) as r (r.photo)}<li>{name(r.photo)}: {r.error}</li>{/each}</ul>{/if}
        <!-- stream D2: photos exported with Lightroom's edit read back, and what of it couldn't be carried -->
        {#if report.results.some((r) => r.note)}<ul class="notes" id="export-notes">{#each report.results.filter((r) => r.note) as r (r.photo)}<li>{name(r.photo)}: {r.note}</li>{/each}</ul>{/if}
        <p class="row">
          {#if firstOut}<button class="btn" type="button" id="export-show" onclick={() => commands.reveal(firstOut!)}>{reveal}</button>{/if}
          {#if report.folders.length}<button class="btn" type="button" id="export-copy-path" onclick={copyPath}>{copiedPath ? "Copied" : "Copy path"}</button>{/if}
        </p>
      </div>
    {/if}
    <fieldset disabled={running}>
      <legend>What</legend>
      {#if src.current.length}<label><input type="radio" name="export-what" id="export-what-current" value="current" bind:group={what} /> This photo</label>{/if}
      <label><input type="radio" name="export-what" id="export-what-picks" value="picks" bind:group={what} disabled={!src.picks.length} /> Picks ({src.picks.length})</label>
      <label><input type="radio" name="export-what" id="export-what-selected" value="selected" bind:group={what} disabled={!src.selected.length} /> Selected photos ({src.selected.length})</label>
    </fieldset>

    <fieldset disabled={running}>
      <legend>For</legend>
      <div class="presets" role="group" aria-label="Preset">
        {#each EXPORT_PRESETS as p (p.id)}
          <button type="button" class="preset" id={`export-preset-${p.id}`} aria-pressed={preset === p.id} onclick={() => applyPreset(p.id)}>
            <b>{p.label}</b><span>{sizeText(p.size as Size)} · quality {p.quality}</span><span class="muted">{p.note}</span>
          </button>
        {/each}
      </div>
      <div class="grid2">
        <label for="export-size">Size</label>
        <span class="row">
          <select id="export-size" value={sizeKind} onchange={(e) => setSizeKind(e.currentTarget.value as Size["kind"])}>
            <option value="full">Full size</option><option value="long_edge">Long edge</option><option value="fit">Fit inside</option>
          </select>
          {#if opts.size.kind === "long_edge"}<input class="px" type="text" inputmode="numeric" id="export-px" aria-label="Long edge in pixels" value={opts.size.px} onchange={(e) => { custom(); opts.size = { kind: "long_edge", px: num(e.currentTarget.value, 2048) }; }} /> px{/if}
          {#if opts.size.kind === "fit"}{@const f = opts.size}<input class="px" type="text" inputmode="numeric" aria-label="Width in pixels" value={f.w} onchange={(e) => { custom(); opts.size = { ...f, w: num(e.currentTarget.value, 1080) }; }} /> × <input class="px" type="text" inputmode="numeric" aria-label="Height in pixels" value={f.h} onchange={(e) => { custom(); opts.size = { ...f, h: num(e.currentTarget.value, 1350) }; }} /> px{/if}
        </span>
        <label for="export-quality">Quality</label>
        <span class="row"><input id="export-quality" type="range" min="30" max="100" step="1" bind:value={opts.quality} oninput={custom} /><span class="num">{opts.quality}</span></span>
        <span></span>
        <label class="check"><input type="checkbox" id="export-sharpen" bind:checked={opts.sharpen} onchange={custom} /> Sharpen for screens</label>
        <span></span>
        <label class="check"><input type="checkbox" id="export-hdr" bind:checked={opts.hdr} aria-describedby="export-hdr-hint" /> HDR</label>
        <span></span>
        <span class="hint" id="export-hdr-hint">Photos developed from their raw keep their brightest lights above white on HDR screens (a gain map, as phones write). Everywhere else they look as usual.</span>
      </div>
      {#if plan?.width && plan?.height && photos.length === 1}
        <p class="muted" id="export-size-line">{plan.width} × {plan.height} px{plan.raw_preview ? ", from the camera's preview inside the RAW" : ""}{plan.small ? ". That preview is small: fine for screens, small for print." : ""}</p>
      {/if}
    </fieldset>

    <fieldset disabled={running}>
      <legend>Files</legend>
      <div class="grid2">
        <label for="export-naming">Names</label>
        <span class="row">
          <select id="export-naming" bind:value={naming}>
            <option value="original">The photo's name</option><option value="suffix">The photo's name and…</option><option value="sequence">A name and a number</option>
          </select>
          {#if naming === "suffix"}<input type="text" aria-label="Suffix" bind:value={suffix} />{/if}
          {#if naming === "sequence"}<input type="text" aria-label="Name" bind:value={seqName} />{/if}
        </span>
        <label for="export-clash">If it's there</label>
        <select id="export-clash" bind:value={opts.clash}>
          <option value="keep_both">Keep both (adds _1)</option><option value="replace">Replace it</option><option value="skip">Skip this photo</option>
        </select>
        <span>To</span>
        <span class="dest">
          <span class="folder" id="export-folder" title={dest ?? plan?.folder ?? ""}>{dest ?? (plan?.folder ? `${plan.folder}` : "Your exports folder, by year and day")}</span>
          <span class="row">
            <button class="link" type="button" id="export-choose" onclick={chooseFolder}>Choose a folder…</button>
            {#if dest}<button class="link" type="button" onclick={() => (dest = null)}>Exports folder (by year and day)</button>{/if}
          </span>
        </span>
      </div>
    </fieldset>

    <fieldset disabled={running}>
      <legend>Metadata</legend>
      <label><input type="checkbox" id="export-inc-camera" bind:checked={opts.include.camera} /> Camera, lens and settings</label>
      <label><input type="checkbox" id="export-inc-caption" bind:checked={opts.include.caption} /> Title, caption, creator and copyright</label>
      <label><input type="checkbox" id="export-inc-keywords" bind:checked={opts.include.keywords} /> Keywords</label>
      <label><input type="checkbox" id="export-inc-location" bind:checked={opts.include.location} onchange={custom} /> Place (city, country) <span class="muted">GPS is never written</span></label>
    </fieldset>

    <fieldset disabled={running}>
      <legend>Watermark</legend>
      {#each marks as m, i (i)}
        <label><input type="checkbox" id={`export-saved-mark-${i}`} bind:checked={useSaved[i]} /> {m.name} <span class="muted">{cornerText(m.corner)}{m.on ? "" : " · off in Settings"}</span></label>
      {/each}
      {#if !marks.length}<p class="muted" id="export-marks-none">Set yours once in Settings › Watermarks, and it's ticked here every time.</p>{/if}
      <label><input type="checkbox" id="export-mark" bind:checked={useMark} /> {marks.length ? "Another watermark, for this export" : "Put a watermark on each photo"}</label>
      {#if useMark}
        <div class="grid2">
          <span id="export-mark-kind-label">Kind</span>
          <span class="row" role="radiogroup" aria-labelledby="export-mark-kind-label">
            <label><input type="radio" name="export-mark-kind" id="export-mark-picture" value="picture" bind:group={mark.kind} /> Picture</label>
            <label><input type="radio" name="export-mark-kind" id="export-mark-text-kind" value="text" bind:group={mark.kind} /> Text</label>
          </span>
          {#if mark.kind === "picture"}
            <span>Picture</span>
            <span class="row"><span class="folder">{mark.image ? name(mark.image) : "None chosen"}</span><button class="link" type="button" onclick={chooseMark}>Choose…</button></span>
          {:else}
            <label for="export-mark-text">Text</label>
            <input id="export-mark-text" type="text" placeholder="© Your name 2026" bind:value={mark.text} />
          {/if}
          <label for="export-mark-corner">Where</label>
          <select id="export-mark-corner" bind:value={mark.corner}>
            {#each CORNERS as [v, label] (v)}<option value={v}>{label}</option>{/each}
          </select>
          <label for="export-mark-size">Size</label>
          <span class="row"><input id="export-mark-size" type="range" min="0.05" max="0.5" step="0.01" bind:value={mark.size} /><span class="num">{Math.round(mark.size * 100)}% of the width</span></span>
          <label for="export-mark-opacity">Opacity</label>
          <span class="row"><input id="export-mark-opacity" type="range" min="0.1" max="1" step="0.05" bind:value={mark.opacity} /><span class="num">{Math.round(mark.opacity * 100)}%</span></span>
          <span></span>
          <label><input type="checkbox" id="export-mark-shadow" bind:checked={mark.shadow} /> Shadow, so it reads on light and dark parts</label>
        </div>
        <p class="row"><button class="link" type="button" id="export-mark-save" disabled={savingMark} onclick={saveMark}>Save as my watermark</button><span class="muted">for every export from now on</span></p>
      {/if}
    </fieldset>

  </div>
  <footer>
    <!-- Progress lives in the footer, outside the scrolling body, so it's in view the whole time. -->
    {#if running}
      <div class="progress" id="export-progress">
        <div class="bar" role="progressbar" aria-label="Export" aria-valuemin={0} aria-valuemax={total} aria-valuenow={done}><span style:width={`${total ? Math.round((done / total) * 100) : 0}%`}></span></div>
        <p>Exporting {done} of {total}…</p>
        <button class="btn small" type="button" id="export-cancel" onclick={() => commands.exportCancel()}>Cancel</button>
      </div>
    {/if}
    {#if finished && report}
      <!-- Safelight: after an export the next step is to leave (or look at the files); Export again is the quiet one. -->
      <button class="btn ghost" type="button" id="export-go" disabled={!photos.length} onclick={go}>Export again</button>
      <button class="btn primary" type="button" id="export-close" bind:this={doneBtn} onclick={close}>Done</button>
    {:else}
      <button class="btn" type="button" id="export-close" onclick={close}>{running ? "Stop and close" : report ? "Done" : "Cancel"}</button>
      <button class="btn primary" type="button" id="export-go" disabled={running || !photos.length} onclick={go}>Export {plural(photos.length, "photo")}</button>
    {/if}
  </footer>
</dialog>

<style>
  .sheet { width: min(640px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: var(--e-overlay); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; } /* stream F: one scroller, the body */
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  header p { margin: 0; color: var(--muted); }
  .body { overflow: auto; padding: 10px 24px 14px; display: grid; gap: 8px; align-content: start; }
  label { display: block; }
  fieldset { border: 1px solid var(--line); border-radius: var(--r2); padding: 8px 12px 10px; margin: 4px 0 0; display: grid; gap: 6px; }
  legend { color: var(--muted); font-size: var(--step--1); padding: 0 4px; }
  .presets { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 6px; }
  .preset { display: grid; gap: 1px; text-align: left; padding: 6px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; font-size: var(--step--1); cursor: default; }
  .preset[aria-pressed="true"] { border-color: var(--accent-text); box-shadow: inset 0 0 0 1px var(--accent-text); }
  .grid2 { display: grid; grid-template-columns: max-content 1fr; gap: 6px 12px; align-items: center; }
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; margin: 0; }
  .check { display: flex; gap: 6px; align-items: center; }
  select, input[type="text"] { padding: 5px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; max-width: 100%; }
  .px { width: 72px; }
  .dest { display: grid; gap: 2px; min-width: 0; }
  /* Not the global .path (a bordered picker control): a plain path in text. */
  .folder { font-family: var(--font-mono); font-size: var(--step--1); overflow-wrap: anywhere; margin: 0; }
  .muted { color: var(--muted); margin: 0; font-size: var(--step--1); }
  .num { font-variant-numeric: tabular-nums; }
  .problem { margin: 0; color: var(--danger); }
  .progress { flex: 1; min-width: 0; display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; gap: 4px 10px; }
  .progress .bar { grid-column: 1 / -1; }
  .progress p { margin: 0; color: var(--muted); font-size: var(--step--1); }
  .bar { height: 6px; border-radius: var(--r1); background: var(--well); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--accent); transition: width var(--t-glide); }
  .result { display: grid; gap: 4px; padding: 10px 12px; border: 1px solid var(--ok); border-radius: var(--r2); background: var(--well); scroll-margin: 8px; }
  .result p { margin: 0; }
  .failures, .notes { margin: 0; padding-left: 18px; font-size: var(--step--1); }
  /* A primary that can't act reads as neutral, never as washed-out violet. */
  footer .btn.primary:disabled { background: var(--well); color: var(--muted); border-color: var(--control-border); opacity: 1; }
  footer { display: flex; justify-content: flex-end; align-items: center; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
</style>
