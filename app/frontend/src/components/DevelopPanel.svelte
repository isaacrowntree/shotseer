<script lang="ts">
  import type { Edit } from "../lib/types";
  import { kbd } from "../lib/format";
  let { edit, disabled = false, cropping, aspect, ruler, onchange, oncrop, onaspect, onruler, onreset, onexport, exporting }: {
    edit: Edit; disabled?: boolean; cropping: boolean; aspect: string; ruler: boolean;
    onchange: (e: Edit) => void; oncrop: () => void; onaspect: (a: string) => void;
    onruler: () => void; onreset: () => void; onexport: () => void; exporting: boolean;
  } = $props();
  const MOD = navigator.userAgent.includes("Mac") ? "⌘" : "Ctrl";
  type Key = "exposure" | "contrast" | "highlights" | "shadows" | "temp" | "tint" | "vibrance" | "saturation" | "angle";
  const groups: { title: string; rows: { k: Key; label: string; min: number; max: number; step: number }[] }[] = [
    { title: "Light", rows: [
      { k: "exposure", label: "Exposure", min: -4, max: 4, step: 0.05 },
      { k: "contrast", label: "Contrast", min: -100, max: 100, step: 1 },
      { k: "highlights", label: "Highlights", min: -100, max: 100, step: 1 },
      { k: "shadows", label: "Shadows", min: -100, max: 100, step: 1 },
    ] },
    { title: "Colour", rows: [
      { k: "temp", label: "Temperature", min: -100, max: 100, step: 1 },
      { k: "tint", label: "Tint", min: -100, max: 100, step: 1 },
      { k: "vibrance", label: "Vibrance", min: -100, max: 100, step: 1 },
      { k: "saturation", label: "Saturation", min: -100, max: 100, step: 1 },
    ] },
  ];
  const set = (k: Key, v: number) => onchange({ ...edit, [k]: v });
  const fmt = (k: Key, v: number) => (k === "exposure" ? `${v > 0 ? "+" : ""}${v.toFixed(2)}` : k === "angle" ? `${v.toFixed(1)}°` : `${v > 0 ? "+" : ""}${Math.round(v)}`);
  const ASPECTS = [["free", "Free"], ["original", "Original"], ["1", "1:1"], ["0.8", "4:5"], ["1.5", "3:2"], ["1.7778", "16:9"], ["0.5625", "9:16"]];
</script>

<aside class="develop" class:disabled aria-label="Develop" aria-busy={disabled} inert={disabled}>
  <section class="lens">
    <div class="head"><h3>Lens correction</h3>
      <div class="seg aspects" role="group" aria-label="Lens correction">
        {#each [["auto", "Auto"], ["off", "Off"]] as [v, t] (v)}<button type="button" aria-pressed={(edit.lens ?? "auto") === v} onclick={() => onchange({ ...edit, lens: v as "auto" | "off" })}>{t}</button>{/each}
      </div>
    </div>
  </section>
  <section>
    <div class="head"><h3>Crop &amp; straighten</h3><button class="btn ghost small" type="button" aria-pressed={cropping} onclick={oncrop}>{cropping ? "Done" : "Crop"} <kbd>{kbd("crop")}</kbd></button></div>
    <div class="seg aspects" role="group" aria-label="Aspect ratio">
      {#each ASPECTS as [v, t] (v)}<button type="button" aria-pressed={aspect === v} onclick={() => onaspect(v)}>{t}</button>{/each}
    </div>
    <label class="slider" ondblclick={() => set("angle", 0)}>
      <span>Angle</span><input type="range" min="-15" max="15" step="0.1" value={edit.angle} oninput={(e) => set("angle", +(e.currentTarget as HTMLInputElement).value)} /><output>{fmt("angle", edit.angle)}</output>
    </label>
    <button class="btn small ruler" type="button" aria-pressed={ruler} onclick={onruler}
      title={`Draw along something that should be level or upright: a horizon, table edge or door frame. ${MOD}-drag does the same while cropping.`}>Straighten tool <kbd>{MOD}-drag</kbd></button>
  </section>
  {#each groups as g (g.title)}
    <section>
      <h3>{g.title}</h3>
      {#each g.rows as r (r.k)}
        <label class="slider" ondblclick={() => set(r.k, 0)} title="Double-click to reset">
          <span>{r.label}</span><input type="range" min={r.min} max={r.max} step={r.step} value={edit[r.k]} oninput={(e) => set(r.k, +(e.currentTarget as HTMLInputElement).value)} /><output>{fmt(r.k, edit[r.k])}</output>
        </label>
      {/each}
    </section>
  {/each}
  <footer>
    <button class="btn" type="button" onclick={onreset}>Reset</button>
    <button class="btn primary" type="button" onclick={onexport} disabled={exporting}>{exporting ? "Exporting…" : "Export JPEG"}</button>
  </footer>
</aside>

<style>
  .develop { width: 300px; display: flex; flex-direction: column; background: oklch(0.2 0.002 260); border-left: 1px solid oklch(1 0 0 / 0.07); overflow: hidden auto; color: oklch(0.92 0 0); }
  .develop.disabled { opacity: 0.55; }
  section { display: grid; gap: 8px; padding: 14px 16px; border-bottom: 1px solid oklch(1 0 0 / 0.07); }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h3 { margin: 0; font: 600 var(--step-0) var(--font-ui); letter-spacing: 0.02em; color: oklch(0.85 0 0); }
  .slider { display: grid; grid-template-columns: 84px 1fr 48px; align-items: center; gap: 8px; font-size: var(--step--1); color: oklch(0.8 0 0); }
  .slider input { width: 100%; accent-color: var(--accent); }
  output { text-align: right; font-variant-numeric: tabular-nums; color: oklch(0.95 0 0); }
  .aspects { flex-wrap: wrap; background: oklch(1 0 0 / 0.05); }
  .aspects button { color: oklch(0.8 0 0); font-size: var(--step--1); padding: 3px 7px; }
  .btn.small { padding: 4px 10px; font-size: var(--step--1); background: oklch(1 0 0 / 0.06); border-color: oklch(1 0 0 / 0.1); color: oklch(0.9 0 0); }
  .btn.small.ruler[aria-pressed="true"], .btn.ghost.small[aria-pressed="true"] { background: var(--accent); color: var(--accent-ink); }
  footer { margin-top: auto; display: flex; gap: 8px; justify-content: flex-end; padding: 14px 16px; }
  footer .btn:not(.primary) { background: oklch(1 0 0 / 0.06); border-color: oklch(1 0 0 / 0.1); color: oklch(0.9 0 0); }
</style>
