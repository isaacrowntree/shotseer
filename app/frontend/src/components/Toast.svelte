<script lang="ts">
  // The toast (stream F): what just happened, with at most one action. Screen readers hear it through
  // the two live regions below (lib/announce.ts), which are always in the page; the toast itself isn't
  // a live region, so nothing is spoken twice. An action toast without a key stays until used or
  // dismissed; the others wait while the pointer moves on them (a toast that appears under a still
  // pointer isn't held) or focus is in them.
  import { app } from "../lib/state.svelte";
  import { kbd } from "../lib/format";
  const t = $derived(app.toast);
</script>
<div id="sr-polite" class="sr-only" role="status" aria-live="polite" aria-atomic="true"></div>
<div id="sr-alert" class="sr-only" role="alert" aria-live="assertive" aria-atomic="true"></div>
<!-- svelte-ignore a11y_no_static_element_interactions (hover only holds the toast; the buttons are its controls) -->
<div id="toast" class="toast" class:err={t?.err} class:above-bar={app.tether?.enabled} hidden={!t}
  onpointermove={() => { if (!app.toastHeld) app.holdToast(true); }} onpointerleave={() => app.holdToast(false)}
  onfocusin={() => app.holdToast(true)} onfocusout={() => app.holdToast(false)}>{#if t}{#if t.err}<span class="mark" aria-hidden="true">!</span>{/if}<span class="msg">{t.msg}</span>{#if t.action}<button class="btn" type="button" onclick={() => { const run = t.action![1]; app.hideToast(); run(); }}>{t.action[0]}{#if t.action[2]}<kbd>{kbd(t.action[2])}</kbd>{/if}</button>{/if}{#if t.action || t.err}<button class="btn ghost icon close" type="button" aria-label="Dismiss" title="Dismiss" onclick={() => app.hideToast()}>×</button>{/if}{/if}</div>
<style>
  .toast { position: fixed; left: 50%; bottom: 22px; translate: -50% 0; z-index: 60; display: flex; align-items: center; gap: 12px; max-width: min(720px, calc(100vw - 48px)); padding: 8px 8px 8px 16px; border-radius: var(--r3); background: var(--raised); color: var(--fg); border: 1px solid var(--control-border); box-shadow: 0 12px 40px oklch(0 0 0 / 0.35); }
  .toast.err { border: 2px solid var(--danger); }
  .mark { display: grid; place-items: center; flex: none; width: 20px; height: 20px; border-radius: 50%; background: var(--danger); color: var(--bg); font-weight: 700; }
  .msg { min-width: 0; }
  .close { color: var(--muted); }
  /* Above the tether bar, never over it (stream C2: position only). */
  .toast.above-bar { bottom: 84px; }
  @media (forced-colors: active) { .toast { border: 2px solid CanvasText; } }
</style>
