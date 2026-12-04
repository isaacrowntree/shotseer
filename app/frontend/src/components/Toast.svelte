<script lang="ts">
  // The one message on screen (ADR 0030): lib/messages.svelte.ts decides what it is and how long it stays;
  // this draws it. Screen readers hear it through the two live regions below (lib/announce.ts), which are
  // always in the page; the message itself isn't a live region, so nothing is spoken twice. Pointer or
  // focus on it holds it. A problem shows what to do, Try again when the caller can, and its raw detail
  // behind Details.
  import { app } from "../lib/state.svelte";
  import { say, type Message } from "../lib/messages.svelte";
  import { kbd } from "../lib/format";
  import { untrack } from "svelte";
  const t = $derived(say.current);
  // Safelight: a message leaves as it came (a fade and a 4 px drop over --t-quick), so the last one is kept on
  // screen for that long; it takes no input while it goes. Reduced motion: gone at once.
  let shown = $state<Message | null>(null);
  let leaving = $state(false);
  let details = $state(false);
  $effect(() => {
    const cur = t;
    if (cur) { if (untrack(() => shown)?.id !== cur.id) details = false; shown = cur; leaving = false; return; }
    if (!untrack(() => shown)) return;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) { shown = null; return; }
    leaving = true;
    const ms = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--t-quick")) || 120;
    const id = setTimeout(() => { shown = null; leaving = false; }, ms);
    return () => clearTimeout(id);
  });
  // Over the loupe or Compare the message takes the stage's dark tokens, never the light theme's.
  const onStage = $derived(!!(app.viewer || app.compare));
  const problem = $derived(shown?.tone === "problem");
  function act(m: Message) { const run = m.action!.run; say.clear(); void run(); }
</script>
<div id="sr-polite" class="sr-only" role="status" aria-live="polite" aria-atomic="true"></div>
<div id="sr-alert" class="sr-only" role="alert" aria-live="assertive" aria-atomic="true"></div>
<!-- svelte-ignore a11y_no_static_element_interactions (hover only holds the message; the buttons are its controls) -->
<div id="toast" class="toast {shown?.tone ?? ''}" class:err={problem} class:leaving class:on-stage={onStage} hidden={!shown} inert={leaving}
  onpointermove={() => { if (!say.held) say.hold(true); }} onpointerleave={() => say.hold(false)}
  onfocusin={() => say.hold(true)} onfocusout={() => say.hold(false)}>{#if shown}{@const m = shown}<!-- no space between the parts: the message's text is the toast's text
  -->{#if problem}<span class="mark" aria-hidden="true">!</span>{/if}{#key m.id}<div class="msg"><span class="text">{m.text}</span>{#if m.todo}<span class="todo">{m.todo}</span>{/if}{#if details && m.detail}<pre class="detail" id="toast-detail">{m.detail}</pre>{/if}</div>{/key}<!--
  -->{#if m.action}<button class="btn" type="button" onclick={() => act(m)}>{m.action.label}{#if m.action.key}<kbd>{kbd(m.action.key)}</kbd>{/if}</button>{/if}<!--
  -->{#if problem && m.detail && m.detail !== m.text}<button class="btn ghost" type="button" aria-expanded={details} aria-controls="toast-detail" onclick={() => (details = !details)}>{details ? "Hide details" : "Details"}</button>{/if}<!--
  -->{#if m.action || problem}<button class="btn ghost icon close" type="button" aria-label="Dismiss" title="Dismiss" onclick={() => say.clear()}>×</button>{/if}{/if}</div>
<style>
  /* Lifted clear of whatever is pinned to the bottom: the loupe's filmstrip (92 px + its edge), Compare's
     strip (72 px), and the tether bar (TetherBar sets --tether-clear: its top's distance from the window's
     bottom). */
  .toast { --film-clear: 0px; position: fixed; left: 50%; bottom: max(22px, calc(var(--film-clear) + 16px), calc(var(--tether-clear, 0px) + 12px)); translate: -50% 0; z-index: 60;
    display: flex; align-items: center; gap: 12px; max-width: min(720px, calc(100vw - 48px)); padding: 8px 8px 8px 16px; border-radius: var(--r3);
    background: var(--raised); color: var(--fg); border: 1px solid var(--control-border); box-shadow: var(--e-float);
    animation: toast-in var(--t-glide) var(--ease-out); }
  :global(html:has(#filmstrip:not([hidden]))) .toast { --film-clear: 93px; }
  :global(html:has(#compare .strip)) .toast { --film-clear: 72px; }
  @keyframes toast-in { from { opacity: 0; translate: -50% 8px; } }
  .toast.leaving { animation: toast-out var(--t-quick) var(--ease-in) forwards; pointer-events: none; }
  @keyframes toast-out { to { opacity: 0; translate: -50% 4px; } }
  /* A new message in a toast already showing fades in over the old one's place. */
  .msg { animation: msg-in var(--t-quick) var(--ease-out); }
  @keyframes msg-in { from { opacity: 0; } }
  .toast.err { border: 2px solid var(--danger); }
  .mark { display: grid; place-items: center; flex: none; width: 20px; height: 20px; border-radius: 50%; background: var(--danger); color: var(--bg); font-weight: 700; }
  .msg { min-width: 0; display: grid; gap: 2px; }
  .todo { color: var(--muted); }
  .detail { margin: 6px 0 0; max-height: 8lh; overflow: auto; white-space: pre-wrap; font: var(--step--1)/1.4 var(--font-mono); color: var(--muted); user-select: text; }
  .close { color: var(--muted); }
  @media (prefers-reduced-motion: reduce) { .toast, .msg { animation: none; } }
  @media (forced-colors: active) { .toast { border: 2px solid CanvasText; } }
</style>
