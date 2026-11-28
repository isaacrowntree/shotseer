<script lang="ts">
  // Tools (ADR 0021): a panel built from each tool's parameter schema (slider, switch, choice, text),
  // presets, a before/after preview of this photo, and a run over the selection with progress and
  // Cancel. The tool writes new files next to the photos; Siftshot shows each right after its original.
  import { app } from "../lib/state.svelte";
  import { commands, events, type ToolInfo, type ToolProgress, type ToolParam } from "../lib/bindings";
  import { fmtBytes, plural, store } from "../lib/format";
  import type { Shot } from "../lib/types";
  import { onMount } from "svelte";

  let { shot, targets, onpreview, before, onbefore, ondone }: {
    shot: Shot; targets: Shot[]; onpreview: (src: string | null) => void; before: boolean; onbefore: () => void;
    ondone: (outputs: [string, string][]) => void;
  } = $props();

  let tools = $state<ToolInfo[] | null>(null);
  let listError = $state<string | null>(null);
  let toolId = $state<string>(store.get("tool", ""));
  const tool = $derived(tools?.find((t) => t.id === toolId) ?? tools?.[0] ?? null);
  let values = $state<Record<string, unknown>>({});
  let previewBusy = $state(false), previewErr = $state<string | null>(null), hasPreview = $state(false);
  let progress = $state<ToolProgress | null>(null);
  let running = $state<"run" | "install" | null>(null);
  let result = $state<string | null>(null);

  async function load() {
    try { tools = await commands.toolsList(); listError = null; } catch (e) { listError = String(e); tools = []; }
  }
  onMount(() => {
    load();
    const offs = [
      events.toolProgress.listen(({ payload: p }) => { progress = p; }),
      events.toolDone.listen(({ payload: d }) => {
        progress = null;
        const was = running;
        running = null;
        if (d.install) {
          result = d.problem ? `Couldn't install: ${d.problem}` : "Installed.";
          load();
          return;
        }
        if (was !== "run") return;
        result = d.cancelled ? `Cancelled after ${plural(d.ok, "photo")}.` : d.problem ?? `Made ${plural(d.ok, "photo")}.`;
        if (d.outputs.length) ondone(d.outputs);
      }),
    ];
    return () => offs.forEach((o) => o.then((f) => f()));
  });

  // The tool's defaults (or the values last used with it) whenever the tool changes.
  let valuesFor = "";
  $effect(() => {
    const t = tool;
    if (!t || valuesFor === t.id) return;
    valuesFor = t.id;
    store.set("tool", t.id);
    const saved = store.get<Record<string, unknown> | null>(`tool-params:${t.id}`, null);
    values = { ...JSON.parse(t.defaults), ...(saved ?? {}) };
    clearPreview();
  });
  // A new photo: its preview is gone.
  let previewOf = "";
  $effect(() => { if (shot.view !== previewOf) { previewOf = shot.view; clearPreview(); } });

  function clearPreview() { hasPreview = false; previewErr = null; onpreview(null); }
  function set(p: ToolParam, v: unknown) {
    values = { ...values, [p.key]: v };
    if (tool) store.set(`tool-params:${tool.id}`, $state.snapshot(values));
    if (hasPreview) schedulePreview();
  }
  function applyPreset(params: string) {
    if (!tool) return;
    values = { ...JSON.parse(tool.defaults), ...JSON.parse(params) };
    store.set(`tool-params:${tool.id}`, $state.snapshot(values));
    if (hasPreview) schedulePreview();
  }
  const preset = $derived(tool?.presets.find((p) => Object.entries(JSON.parse(p.params)).every(([k, v]) => values[k] === v))?.name ?? "");

  let previewTimer: ReturnType<typeof setTimeout> | undefined, previewSeq = 0;
  function schedulePreview() { clearTimeout(previewTimer); previewTimer = setTimeout(preview, 350); }
  async function preview() {
    if (!tool || !runnable) return;
    const seq = ++previewSeq, s = shot;
    previewBusy = true; previewErr = null;
    try {
      const src = await commands.toolPreview(tool.id, s.view, JSON.stringify($state.snapshot(values)));
      if (seq !== previewSeq || s !== shot) return;
      hasPreview = true;
      onpreview(src);
    } catch (e) {
      if (seq === previewSeq) previewErr = String(e);
    } finally {
      if (seq === previewSeq) previewBusy = false;
    }
  }

  const ext = (p: string) => p.split(".").pop()!.toLowerCase();
  /** The photos this tool takes, of the selection (or this photo). */
  const inputs = $derived(tool ? targets.filter((s) => s.kind !== "video" && (!tool.formats.length || tool.formats.includes(ext(s.view)))) : []);
  const runnable = $derived(!!tool && !!tool.source && !tool.cant_run_here && !tool.problem);

  async function run() {
    if (!tool || !inputs.length) return;
    result = null; running = "run";
    progress = { tool: tool.id, done: 0, total: inputs.length, stage: "starting", input: null, bytes: null, total_bytes: null };
    try { await commands.toolRun(tool.id, inputs.map((s) => s.view), JSON.stringify($state.snapshot(values))); }
    catch (e) { running = null; progress = null; result = String(e); }
  }
  async function install() {
    if (!tool) return;
    result = null; running = "install";
    try { await commands.toolInstall(tool.id); } catch (e) { running = null; result = String(e); }
  }
  const cancel = () => commands.toolCancel();
  const fmt = (p: ToolParam, v: unknown) => p.control.kind === "slider" ? `${Number(v)}${p.control.unit ?? ""}` : "";
</script>

<aside class="develop tools" id="tools-panel" aria-label="Tools">
  {#if tools === null}
    <section><p class="muted">Looking for tools…</p></section>
  {:else if !tools.length}
    <section><h3>Tools</h3><p class="muted">{listError ?? "No tools are installed."}</p></section>
  {:else if tool}
    <section class="head-sec">
      <div class="head">
        <h3>Tool</h3>
        {#if tools.length > 1}
          <select id="tool-pick" aria-label="Tool" value={tool.id} onchange={(e) => (toolId = (e.currentTarget as HTMLSelectElement).value)}>
            {#each tools as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
          </select>
        {:else}<span class="name" id="tool-name">{tool.name}</span>{/if}
      </div>
      <p class="muted">{tool.summary}{#if tool.version} <span class="ver">{tool.version}</span>{/if}</p>
      {#if tool.problem}<p class="note bad" role="alert">This tool didn't answer: {tool.problem}</p>{/if}
      {#if tool.cant_run_here}<p class="note" id="tool-hardware" role="note">Can't run on this computer: {tool.cant_run_here}</p>{/if}
      {#if !tool.source}
        <p class="note">Not installed.{#if tool.download} Downloads about {fmtBytes(tool.download)} (the tool, its own Python and its model).{/if}</p>
        <button class="btn primary" id="tool-install" type="button" disabled={!!running} onclick={install}>{running === "install" ? "Installing…" : `Install ${tool.name}`}</button>
      {:else if tool.download}<p class="muted">Its model ({fmtBytes(tool.download)}) downloads on the first run.</p>{/if}
    </section>
    {#if tool.source && tool.controls.length}
      {#if tool.presets.length}
        <section>
          <h3>Presets</h3>
          <div class="seg presets" role="group" aria-label="Presets">
            {#each tool.presets as p (p.name)}<button type="button" aria-pressed={preset === p.name} onclick={() => applyPreset(p.params)}>{p.name}</button>{/each}
          </div>
        </section>
      {/if}
      <section class="params" inert={!runnable}>
        <h3>Settings</h3>
        {#each tool.controls as p (p.key)}
          {#if p.control.kind === "slider"}
            {@const c = p.control}
            <label class="slider" title={p.description ?? ""} ondblclick={() => set(p, c.default)}>
              <span>{p.title}</span><input type="range" data-param={p.key} min={c.min} max={c.max} step={c.step} value={Number(values[p.key] ?? c.default)}
                oninput={(e) => set(p, +(e.currentTarget as HTMLInputElement).value)} /><output>{fmt(p, values[p.key] ?? c.default)}</output>
            </label>
          {:else if p.control.kind === "switch"}
            <label class="switch" title={p.description ?? ""}><input type="checkbox" data-param={p.key} checked={Boolean(values[p.key])} onchange={(e) => set(p, (e.currentTarget as HTMLInputElement).checked)} /> {p.title}</label>
          {:else if p.control.kind === "choice"}
            <label class="choice" title={p.description ?? ""}><span>{p.title}</span>
              <select data-param={p.key} value={String(values[p.key] ?? p.control.default)} onchange={(e) => set(p, (e.currentTarget as HTMLSelectElement).value)}>
                {#each p.control.options as o (o)}<option value={o}>{o}</option>{/each}
              </select></label>
          {:else}
            <label class="text" title={p.description ?? ""}><span>{p.title}</span>
              <input type="text" data-param={p.key} value={String(values[p.key] ?? "")} onchange={(e) => set(p, (e.currentTarget as HTMLInputElement).value)} /></label>
          {/if}
        {/each}
      </section>
    {/if}
    {#if tool.source}
      <section>
        <div class="row">
          {#if tool.preview}<button class="btn" id="tool-preview" type="button" disabled={!runnable || previewBusy || shot.kind === "video"} onclick={preview}>{previewBusy ? "Previewing…" : hasPreview ? "Refresh preview" : "Preview"}</button>{/if}
          {#if hasPreview}<button class="btn" id="tool-before" type="button" aria-pressed={before} onclick={onbefore}>{before ? "Showing before" : "Showing after"}</button>{/if}
        </div>
        {#if previewErr}<p class="note bad" role="alert">{previewErr}</p>{/if}
      </section>
    {/if}
    <footer>
      {#if progress}
        <div class="progress" id="tool-progress" role="status">
          <span>{running === "install" ? progress.stage : `${progress.done} of ${progress.total}${progress.stage ? ` · ${progress.stage}` : ""}`}{#if progress.bytes != null && progress.total_bytes} · {fmtBytes(progress.bytes)} of {fmtBytes(progress.total_bytes)}{/if}</span>
          <progress max={progress.total_bytes ?? progress.total} value={progress.bytes ?? progress.done}></progress>
        </div>
      {/if}
      {#if result}<p class="result" id="tool-result" role="status">{result}</p>{/if}
      <div class="row end">
        {#if running}<button class="btn" id="tool-cancel" type="button" onclick={cancel}>Cancel</button>{/if}
        {#if tool.source}<button class="btn primary" id="tool-run" type="button" disabled={!runnable || !!running || !inputs.length} onclick={run}>{running === "run" ? "Running…" : inputs.length > 1 ? `Run on ${inputs.length} photos` : "Run on this photo"}</button>{/if}
      </div>
    </footer>
  {/if}
</aside>

<style>
  .develop { width: 18.75rem; box-sizing: border-box; min-width: 0; display: flex; flex-direction: column; background: oklch(0.2 0.002 260); border-left: 1px solid oklch(1 0 0 / 0.07); overflow: hidden auto; color: oklch(0.92 0 0); }
  section { display: grid; gap: 8px; padding: 14px 16px; border-bottom: 1px solid oklch(1 0 0 / 0.07); }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-width: 0; }
  .head select { flex: 1; }
  h3 { margin: 0; font: 600 var(--step-0) var(--font-ui); letter-spacing: 0.02em; color: oklch(0.85 0 0); }
  .name { font-weight: 600; }
  .muted { margin: 0; font-size: var(--step--1); color: oklch(0.72 0 0); }
  .ver { font-family: var(--font-mono); color: oklch(0.6 0 0); }
  .note { margin: 0; font-size: var(--step--1); padding: 6px 8px; border-radius: var(--r2); background: oklch(0.8 0.12 85 / 0.14); color: oklch(0.9 0.08 85); }
  .note.bad { background: oklch(0.55 0.17 28 / 0.2); color: oklch(0.9 0.06 28); }
  .slider { display: grid; grid-template-columns: 88px minmax(0, 1fr) 44px; align-items: center; gap: 8px; font-size: var(--step--1); color: oklch(0.8 0 0); }
  .slider input { width: 100%; min-width: 0; accent-color: var(--accent); }
  output { text-align: right; font-variant-numeric: tabular-nums; color: oklch(0.95 0 0); }
  .switch { display: flex; align-items: center; gap: 8px; font-size: var(--step--1); }
  .choice, .text { display: grid; grid-template-columns: 88px minmax(0, 1fr); align-items: center; gap: 8px; font-size: var(--step--1); color: oklch(0.8 0 0); }
  select, input[type="text"] { min-width: 0; max-width: 100%; box-sizing: border-box; background: oklch(1 0 0 / 0.06); color: oklch(0.92 0 0); border: 1px solid oklch(1 0 0 / 0.12); border-radius: var(--r2); padding: 3px 6px; font: inherit; }
  .presets { flex-wrap: wrap; background: oklch(1 0 0 / 0.05); }
  .presets button { color: oklch(0.8 0 0); font-size: var(--step--1); padding: 3px 7px; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .row.end { justify-content: flex-end; }
  .btn:not(.primary) { background: oklch(1 0 0 / 0.06); border-color: oklch(1 0 0 / 0.1); color: oklch(0.9 0 0); padding: 5px 12px; }
  .btn[aria-pressed="true"] { background: var(--accent); color: var(--accent-ink); }
  footer { margin-top: auto; display: grid; gap: 8px; padding: 14px 16px; }
  .progress { display: grid; gap: 4px; font-size: var(--step--1); color: oklch(0.85 0 0); }
  .progress progress { width: 100%; accent-color: var(--accent); }
  .result { margin: 0; font-size: var(--step--1); color: oklch(0.88 0 0); }
  .params[inert] { opacity: 0.55; }
</style>
