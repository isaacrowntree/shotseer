<script lang="ts">
  import { thumbUrl } from "../lib/api";
  import type { Shot } from "../lib/types";

  let { shot, onopen, dim = false, pick = null }: {
    shot: Shot;
    onopen: () => void;
    dim?: boolean;
    pick?: { on: boolean; toggle: () => void } | null;
  } = $props();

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

<button class="tile" class:dim class:unpicked={pick && !pick.on} type="button" data-id={shot.id}
  title={`${shot.name} · ${shot.taken.replace("T", " ")}`} style:--ar={ar.toFixed(3)} onclick={onopen}>
  <img src={thumbUrl(shot.thumb, 400)} alt="" loading="lazy" decoding="async" draggable="false"
    class:loaded onload={onload} onerror={() => (loaded = true)} />
  {#if shot.kind === "video"}<span class="video-mark" aria-hidden="true"></span>{/if}
  <span class="badges">{#each badges as b (b)}<span class="badge">{b}</span>{/each}</span>
  <span class="name">{shot.name}</span>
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
  .tile.dim img { filter: grayscale(0.6) brightness(0.55); }
  .tile.unpicked img { opacity: 0.38; }
  .name {
    position: absolute; right: 5px; bottom: 5px; font: 500 0.625rem/1 var(--font-mono); color: oklch(0.95 0 0 / 0.85);
    background: oklch(0.15 0 0 / 0.6); padding: 3px 4px; border-radius: 3px; opacity: 0; transition: opacity 0.15s;
  }
  .tile:hover .name, .tile:focus-visible .name { opacity: 1; }
  .video-mark { position: absolute; inset: 0; margin: auto; width: 34px; height: 34px; border-radius: 50%; background: oklch(0.15 0 0 / 0.55); display: grid; place-items: center; }
  .video-mark::after { content: ""; border-left: 11px solid oklch(0.97 0 0); border-block: 7px solid transparent; margin-left: 3px; }
  .pick {
    position: absolute; left: 6px; top: 6px; width: 20px; height: 20px; border-radius: 5px;
    background: oklch(0.15 0 0 / 0.55); border: 1.5px solid oklch(1 0 0 / 0.85); display: grid; place-items: center; cursor: default;
  }
  .pick[aria-checked="true"] { background: var(--accent); border-color: var(--accent); }
  .pick[aria-checked="true"]::after { content: ""; width: 10px; height: 5px; border: 2px solid var(--accent-ink); border-top: 0; border-right: 0; transform: translateY(-1px) rotate(-45deg); }
</style>
