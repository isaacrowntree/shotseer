<script lang="ts">
  // One shot full screen: swipe for the next and previous, pinch or double-tap to zoom, a big Share
  // button. The picture to share is fetched as soon as the shot opens, so a tap shares at once.
  import type { Shot } from "./api";
  import * as api from "./api";
  import { type ShareOptions, BIG_CLIP, bytes, clampZoom, swipe } from "./logic";
  import { prepare, share } from "./share";
  import { announce } from "../lib/announce";

  let { shots, index = $bindable(0), options, onclose }: { shots: Shot[]; index: number; options: ShareOptions; onclose: () => void } = $props();

  const shot = $derived(shots[index]);
  let phase = $state<"preparing" | "ready" | "error" | "big">("preparing");
  let message = $state("");
  let zoom = $state(1);
  let pan = $state({ x: 0, y: 0 });
  let info = $state<Record<string, unknown> | null>(null);
  let shareButton: HTMLButtonElement | undefined = $state();

  // Fetch the shared file ahead of the tap (a big clip only when asked).
  $effect(() => {
    const s = shot;
    const o = { ...options };
    zoom = 1;
    pan = { x: 0, y: 0 };
    info = null;
    message = "";
    if (s.video && s.bytes > BIG_CLIP) {
      phase = "big";
      return;
    }
    phase = "preparing";
    prepare(s, o).then(
      () => { if (shot === s) phase = "ready"; },
      (e) => { if (shot === s) { phase = "error"; message = e.message; } },
    );
  });

  $effect(() => {
    announce(`${shot.name}, ${index + 1} of ${shots.length}`);
  });

  async function doShare() {
    if (phase === "big") {
      phase = "preparing";
      prepare(shot, options).then(() => (phase = "ready"), (e) => { phase = "error"; message = e.message; });
      return;
    }
    let file: File;
    try {
      file = await prepare(shot, options);
    } catch (e) {
      phase = "error";
      message = (e as Error).message;
      return;
    }
    const r = await share([file]);
    if (r === "unsupported") message = "This browser can't share files. Open the page in Safari on the phone.";
    else if (r === "again") { message = "Ready: tap Share again."; shareButton?.focus(); }
    else message = "";
    if (message) announce(message);
  }

  function step(d: 1 | -1) {
    const n = index + d;
    if (n >= 0 && n < shots.length) index = n;
  }

  // Touch: one finger swipes (or pans when zoomed), two fingers pinch.
  let start: { x: number; y: number; t: number; d: number; z: number; px: number; py: number } | null = null;
  function dist(t: TouchList) {
    return Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY);
  }
  function touchstart(e: TouchEvent) {
    const t = e.touches;
    start = { x: t[0].clientX, y: t[0].clientY, t: Date.now(), d: t.length > 1 ? dist(t) : 0, z: zoom, px: pan.x, py: pan.y };
  }
  function touchmove(e: TouchEvent) {
    if (!start) return;
    const t = e.touches;
    if (t.length > 1 && start.d) {
      e.preventDefault();
      zoom = clampZoom((start.z * dist(t)) / start.d);
    } else if (zoom > 1) {
      e.preventDefault();
      pan = { x: start.px + t[0].clientX - start.x, y: start.py + t[0].clientY - start.y };
    }
  }
  function touchend(e: TouchEvent) {
    if (!start) return;
    const c = e.changedTouches[0];
    if (zoom === 1 && !start.d) {
      const s = swipe(c.clientX - start.x, c.clientY - start.y, Date.now() - start.t);
      if (s) step(s === "next" ? 1 : -1);
    }
    if (zoom <= 1.02) {
      zoom = 1;
      pan = { x: 0, y: 0 };
    }
    start = null;
  }
  function dblclick() {
    zoom = zoom > 1 ? 1 : 2.5;
    pan = { x: 0, y: 0 };
  }
  function keydown(e: KeyboardEvent) {
    if (e.key === "ArrowRight") step(1);
    else if (e.key === "ArrowLeft") step(-1);
    else if (e.key === "Escape") onclose();
  }

  async function showInfo() {
    info = info ? null : await api.photo(shot.id).catch(() => ({}));
  }

  /** The share button's words in each phase. */
  const LABELS: Record<typeof phase, () => string> = {
    preparing: () => "Preparing…",
    big: () => `Get clip (${bytes(shot.bytes)})`,
    error: () => "Try again",
    ready: () => "Share",
  };
  const label = $derived(LABELS[phase]());
</script>

<svelte:window onkeydown={keydown} />

<div class="loupe" role="dialog" aria-modal="true" aria-label={shot.name}>
  <header>
    <button onclick={onclose} aria-label="Back to the grid">‹ Back</button>
    <span class="count">{index + 1} / {shots.length}</span>
    {#if !shot.video}<button onclick={showInfo} aria-pressed={!!info}>Info</button>{/if}
  </header>
  <div class="stage" ontouchstart={touchstart} ontouchmove={touchmove} ontouchend={touchend} ondblclick={dblclick} role="presentation">
    {#key shot.id}
      {#if shot.video}
        <!-- svelte-ignore a11y_media_has_caption (a camera's own clip has no captions to offer) -->
        <video src={shot.view} poster={shot.thumb.replace("w=400", "w=1280")} controls playsinline preload="metadata"></video>
      {:else}
        <img
          src={shot.view}
          alt={shot.name}
          style:transform={`translate(${pan.x}px, ${pan.y}px) scale(${zoom})`}
          style:background-image={`url("${shot.thumb.replace("w=400", "w=1280")}")`}
          draggable="false"
        />
      {/if}
    {/key}
  </div>
  {#if info}
    <dl class="info">
      {#each Object.entries(info).filter(([, v]) => v !== null && v !== "" && !(Array.isArray(v) && !v.length)) as [k, v] (k)}
        <dt>{k}</dt><dd>{Array.isArray(v) ? v.join(", ") : String(v)}</dd>
      {/each}
    </dl>
  {/if}
  <footer>
    {#if message}<p class="msg">{message}</p>{/if}
    <button bind:this={shareButton} class="primary share" onclick={doShare} disabled={phase === "preparing"}>{label}</button>
    <p class="opts">{shot.video ? "The clip as it is" : `${options.size === "full" ? "Full size" : "2048 px"}${options.watermark ? ", watermarked" : ""}`}</p>
  </footer>
</div>

<style>
  .loupe { position: fixed; inset: 0; background: var(--stage); display: grid; grid-template-rows: auto 1fr auto; z-index: 10; }
  header { display: flex; justify-content: space-between; align-items: center; gap: 8px; padding: calc(env(safe-area-inset-top) + 4px) calc(env(safe-area-inset-right) + 8px) 4px calc(env(safe-area-inset-left) + 8px); }
  header button { background: transparent; border-color: transparent; }
  .count { color: var(--stage-muted); font-size: var(--step-0); }
  .stage { overflow: hidden; display: grid; place-items: center; touch-action: none; min-height: 0; }
  img, video { max-width: 100%; max-height: 100%; object-fit: contain; transform-origin: center; background-size: contain; background-repeat: no-repeat; background-position: center; user-select: none; -webkit-user-select: none; }
  footer { padding: 8px calc(env(safe-area-inset-right) + 16px) calc(env(safe-area-inset-bottom) + 12px) calc(env(safe-area-inset-left) + 16px); display: grid; gap: 6px; }
  .share { min-height: 56px; font-size: var(--step-2); }
  .msg { margin: 0; color: var(--warn); text-align: center; }
  .opts { margin: 0; color: var(--stage-muted); font-size: var(--step--1); text-align: center; }
  .info { margin: 0; padding: 8px 16px; display: grid; grid-template-columns: auto 1fr; gap: 2px 12px; font-size: var(--step-0); background: var(--stage-raised); max-height: 30dvh; overflow: auto; }
  dt { color: var(--stage-muted); text-transform: capitalize; }
  dd { margin: 0; }
</style>
