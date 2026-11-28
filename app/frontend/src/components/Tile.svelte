<script lang="ts">
  import { thumbUrl } from "../lib/api";
  import { LABEL_COLORS, stars } from "../lib/format";
  import type { Marks } from "../lib/marks.svelte";
  import type { Cull, Shot } from "../lib/types";

  let { shot, onopen, dim = false, pick = null, marks = null, verdict = null, collapsed = true, onexpand = null, reason = null }: {
    shot: Shot;
    onopen: () => void;
    dim?: boolean;
    pick?: { on: boolean; toggle: () => void } | null;
    /** Your flag, stars and label (library shots; lib/marks.svelte.ts). */
    marks?: Marks | null;
    /** The automatic verdict (library days, once analysed): chips only, never a reject (D3). */
    verdict?: Cull | null;
    /** A burst's best frame stands for the collapsed burst. */
    collapsed?: boolean;
    onexpand?: (() => void) | null;
    /** Stream SAFE-CARD (B2): why a dimmed import tile isn't new ("In library", "Duplicate"…). */
    reason?: { text: string; title: string } | null;
  } = $props();
  const rejected = $derived(marks?.flag === "reject");

  let loaded = $state(false);
  let measured = $state<number | null>(null);
  const ar = $derived(measured ?? (shot.aspect || 1.5));
  const badges = $derived(({ "raw+jpeg": ["RAW", "JPG"], raw: ["RAW"], jpeg: ["JPG"], video: ["VIDEO"] } as Record<string, string[]>)[shot.kind] ?? []);

  function onload(e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    if (img.naturalWidth && img.naturalHeight) measured = img.naturalWidth / img.naturalHeight;
    loaded = true;
  }
</script>

<button class="tile" class:dim class:unpicked={pick && !pick.on} class:rejected class:flag-pick={marks?.flag === "pick"} type="button" data-id={shot.id}
  title={`${shot.name} · ${shot.taken.replace("T", " ")}`} style:--ar={ar.toFixed(3)} onclick={onopen}>
  <img src={thumbUrl(shot.thumb, 400)} alt="" loading="lazy" decoding="async" draggable="false"
    class:loaded onload={onload} onerror={() => (loaded = true)} />
  {#if shot.kind === "video"}<span class="video-mark" aria-hidden="true"></span>{/if}
  <span class="badges">{#each badges as b (b)}<span class="badge">{b}</span>{/each}
    {#if marks?.label}<span class="badge label" style:--label={LABEL_COLORS[marks.label]} title={`${marks.label} label`}></span>{/if}
    {#if marks?.rating}<span class="badge stars" title={`${marks.rating} star${marks.rating === 1 ? "" : "s"}`}>{stars(marks.rating)}</span>{/if}</span>
  <span class="name">{shot.name}</span>
  {#if reason}<span class="cull"><span class="chip reason" title={reason.title}>{reason.text}</span></span>{/if}
  {#if marks || verdict}
    <span class="cull">
      {#if marks?.flag === "pick"}<span class="chip pick-flag" title="Your pick (P)">Pick</span>
      {:else if marks?.flag === "reject"}<span class="chip rej" title="You rejected this (X)">Rejected</span>{/if}
      {#if verdict && !marks?.flag}
        {#if verdict.misfire}<span class="chip soft" title={verdict.reasons.join("; ")}>Misfire</span>
        {:else if verdict.blurry}<span class="chip soft" title={verdict.reasons.join("; ")}>Soft</span>
        {:else if verdict.eyes_closed}<span class="chip soft" title={verdict.reasons.join("; ")}>Eyes closed</span>
        {:else if verdict.soft_face}<span class="chip soft" title={verdict.reasons.join("; ")}>Soft face</span>
        {:else if verdict.suggested}<span class="chip sug" title="Suggested pick">★</span>{/if}
      {/if}
      {#if marks && shot.exported}<span class="chip exp" title="You exported this shot">Exported</span>{/if}
    </span>
    {#if verdict && verdict.stack_size > 1 && verdict.best}
      <span class="stack" role="button" tabindex="-1" title={collapsed ? `Show all ${verdict.stack_size} frames of this burst (S)` : "Collapse this burst (S)"}
        onclick={(e) => { e.stopPropagation(); onexpand?.(); }} onkeydown={() => {}}>{collapsed ? `×${verdict.stack_size}` : "−"}</span>
    {/if}
  {/if}
  {#if pick}
    <span class="pick" role="checkbox" aria-checked={pick.on} aria-label={`Import ${shot.name}`} title="Include in import (X)" tabindex="-1"
      onclick={(e) => { e.stopPropagation(); pick.toggle(); }} onkeydown={() => {}}></span>
  {/if}
</button>

<style>
  .tile {
    position: relative; padding: 0; border: 0; border-radius: 3px;
    flex: var(--ar) 1 calc(var(--ar) * var(--tile));
    max-width: calc(var(--ar) * var(--tile) * 1.9);
    aspect-ratio: var(--ar);
    background: var(--well); overflow: hidden; cursor: default;
  }
  img { width: 100%; height: 100%; object-fit: cover; display: block; opacity: 0; transition: opacity 0.25s; }
  img.loaded { opacity: 1; }
  .tile:hover { box-shadow: 0 0 0 1px var(--line); }
  .tile:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .badges { position: absolute; left: 5px; bottom: 5px; display: flex; gap: 3px; }
  .badge {
    font: 600 0.625rem/1 var(--font-ui); letter-spacing: 0.04em; padding: 3px 5px; border-radius: 3px;
    background: oklch(0.15 0 0 / 0.72); color: oklch(0.95 0 0); backdrop-filter: blur(6px);
  }
  .badge.stars { color: oklch(0.9 0.14 90); letter-spacing: 0.08em; }
  .badge.label { width: 10px; padding: 3px 0; background: var(--label); }
  .tile.dim img { filter: grayscale(0.6) brightness(0.55); }
  .tile.unpicked img { opacity: 0.38; }
  .name {
    position: absolute; right: 5px; bottom: 5px; font: 500 0.625rem/1 var(--font-mono); color: oklch(0.95 0 0 / 0.85);
    background: oklch(0.15 0 0 / 0.6); padding: 3px 4px; border-radius: 3px; opacity: 0; transition: opacity 0.15s;
  }
  .tile:hover .name, .tile:focus-visible .name { opacity: 1; }
  .video-mark { position: absolute; inset: 0; margin: auto; width: 34px; height: 34px; border-radius: 50%; background: oklch(0.15 0 0 / 0.55); display: grid; place-items: center; }
  .video-mark::after { content: ""; border-left: 11px solid oklch(0.97 0 0); border-block: 7px solid transparent; margin-left: 3px; }
  .tile.rejected img { opacity: 0.35; filter: grayscale(0.7); }
  .tile.flag-pick { box-shadow: 0 0 0 2px var(--accent); }
  .cull { position: absolute; right: 5px; top: 5px; display: flex; gap: 4px; }
  .chip { font: 600 0.625rem/1 var(--font-ui); letter-spacing: 0.03em; padding: 4px 6px; border-radius: 4px; background: oklch(0.15 0 0 / 0.75); color: oklch(0.95 0 0); backdrop-filter: blur(6px); }
  .chip.pick-flag, .chip.sug { background: var(--accent); color: var(--accent-ink); }
  .chip.rej { background: oklch(0.55 0.17 28 / 0.9); }
  .chip.exp { background: oklch(0.45 0.09 240 / 0.9); }
  .chip.soft { background: oklch(0.15 0 0 / 0.75); color: oklch(0.85 0.1 60); }
  .stack { position: absolute; left: 5px; top: 5px; min-width: 26px; text-align: center; font: 700 0.6875rem/1 var(--font-ui); padding: 4px 6px; border-radius: 4px; background: oklch(0.15 0 0 / 0.75); color: oklch(0.97 0 0); cursor: default; }
  .stack:hover { background: var(--accent); color: var(--accent-ink); }
  .pick {
    position: absolute; left: 6px; top: 6px; width: 20px; height: 20px; border-radius: 5px;
    background: oklch(0.15 0 0 / 0.55); border: 1.5px solid oklch(1 0 0 / 0.85); display: grid; place-items: center; cursor: default;
  }
  .pick[aria-checked="true"] { background: var(--accent); border-color: var(--accent); }
  .pick[aria-checked="true"]::after { content: ""; width: 10px; height: 5px; border: 2px solid var(--accent-ink); border-top: 0; border-right: 0; transform: translateY(-1px) rotate(-45deg); }
</style>
