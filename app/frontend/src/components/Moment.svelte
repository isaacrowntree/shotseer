<script lang="ts" module>
  /** One number on a Moment card: "38.4" + "GB" over "copied". `tone` colours the number only. */
  export type MomentStat = { value: string; unit?: string; label: string; tone?: "accent" | "ok" | "warn" | "danger" | "muted" };
</script>

<script lang="ts">
  // Safelight: "moments get a card, not a toast". When something is finished (an import, a day culled,
  // a gallery sent), Shotseer stops, says so in the serif, shows what happened in big tabular numbers and
  // offers the next step. The card rises once, its check draws itself, the numbers follow; with reduced
  // motion everything is simply there (the global rule stops the animations; their end state is the
  // resting style). The headline is said through lib/announce.ts (D11: no new live region).
  //
  // `pinned`: a layer over the current view (the centre pane: sidebar and inspector stay usable), on a
  // dimmed scrim, never scrolled away under a sticky toolbar. It takes the focus on its primary button
  // when it appears (at once: keys never wait on the rise), Tab stays inside, Enter runs the focused
  // button (natively), Esc or a click on the scrim closes it. Keys with Ctrl/⌘ still reach the app
  // (Undo); plain keys stay in the card, so a letter never flags the photos underneath.
  // Not pinned: the card in place (inside a sheet, which is already a dialog).
  import { onMount, type Snippet } from "svelte";
  import { onResize } from "../lib/observe";
  import { announce } from "../lib/announce";

  let { icon = "done", headline, body = "", stats = [], id, say = true, pinned = false, onclose, media, note, children }: {
    /** safe: a shield with a check (a card safe to format); done: a check in a ring; live: a pulsing dot;
     *  none: no mark (a quiet ending: nothing kept, an import that stopped). */
    icon?: "safe" | "done" | "live" | "none";
    headline: string;
    body?: string;
    stats?: MomentStat[];
    id?: string;
    /** Say the headline to a screen reader when the card appears (on by default). */
    say?: boolean;
    /** A layer pinned over the centre pane (see above). */
    pinned?: boolean;
    /** Esc or the scrim (pinned only). */
    onclose?: () => void;
    /** A picture beside the words (the day's pick, say). */
    media?: Snippet;
    /** A calm secondary line under the numbers (what stayed behind, a caveat). */
    note?: Snippet;
    /** The actions: `.btn primary big` first, then `.btn big`. */
    children?: Snippet;
  } = $props();

  const hid = $props.id();
  let card = $state<HTMLElement>();
  let layer = $state<HTMLDivElement>();
  /** The centre pane's box, for the pinned layer (fixed, so the pane's scrolling never moves it). */
  let box = $state<{ top: number; left: number; width: number; height: number } | null>(null);

  // The check's real lengths (pathLength="1" drew a stray dash in WebKit): measured once drawn; the
  // numbers are the shapes' lengths, for the first frame.
  let ringLen = $state(123); // the ring; the shield is ~112 (measured at mount either way)
  let tickLen = $state(24);
  let ringEl = $state<SVGGeometryElement>();
  let tickEl = $state<SVGGeometryElement>();

  const FOCUSABLE = "button:not(:disabled), a[href], input:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex='-1'])";
  const focusables = () => [...(card?.querySelectorAll<HTMLElement>(FOCUSABLE) ?? [])];

  onMount(() => {
    if (say) announce(headline);
    try {
      if (ringEl) ringLen = Math.ceil(ringEl.getTotalLength());
      if (tickEl) tickLen = Math.ceil(tickEl.getTotalLength());
    } catch { /* keeps the drawn-in numbers */ }
    const before = document.activeElement as HTMLElement | null;
    const first = (card?.querySelector<HTMLElement>(".actions .btn.primary:not(:disabled)") ?? focusables()[0]);
    first?.focus({ preventScroll: true });
    if (!pinned) return;
    const own = layer;
    const pane = own?.parentElement?.closest<HTMLElement>(".center") ?? null;
    const measure = () => {
      if (!pane) { box = null; return; }
      const r = pane.getBoundingClientRect();
      box = { top: r.top, left: r.left, width: r.width, height: r.height };
    };
    measure();
    const stopSize = onResize([pane], measure);
    addEventListener("resize", measure);
    return () => {
      stopSize();
      removeEventListener("resize", measure);
      // The focus goes back where it was (the grid, a tile), unless it has moved on since.
      const a = document.activeElement;
      if (!a || a === document.body || !a.isConnected || own?.contains(a)) {
        if (before?.isConnected && !before.closest(".moment-layer")) before.focus({ preventScroll: true });
        else document.getElementById("main")?.focus({ preventScroll: true });
      }
    };
  });

  function keydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      if (!onclose) return;
      e.preventDefault(); e.stopPropagation(); onclose();
      return;
    }
    if (e.key === "Tab") {
      const list = focusables();
      if (!list.length) { e.preventDefault(); return; }
      const i = list.indexOf(document.activeElement as HTMLElement);
      const next = e.shiftKey ? (i <= 0 ? list.length - 1 : i - 1) : (i < 0 || i === list.length - 1 ? 0 : i + 1);
      e.preventDefault(); e.stopPropagation();
      list[next].focus();
      return;
    }
    // Enter and Space act on the focused button natively; Ctrl/⌘ keys (Undo) are the app's.
    if (!e.ctrlKey && !e.metaKey) e.stopPropagation();
  }
</script>

{#snippet content()}
  {#if media}<div class="media">{@render media()}</div>{/if}
  <div class="words">
    {#if icon === "live"}
      <span class="live-dot"><i aria-hidden="true"></i>Live</span>
    {:else if icon !== "none"}
      <svg class="mark" viewBox="0 0 48 48" width="40" height="40" aria-hidden="true" focusable="false">
        {#if icon === "safe"}
          <path class="ring" bind:this={ringEl} style:--len={ringLen} d="M24 4.5 39.5 10v12.5c0 10-6.6 17.6-15.5 21-8.9-3.4-15.5-11-15.5-21V10Z" />
        {:else}
          <circle class="ring" bind:this={ringEl} style:--len={ringLen} cx="24" cy="24" r="19.5" />
        {/if}
        <path class="tick" bind:this={tickEl} style:--len={tickLen} d="M16 24.5l5.5 5.5L32.5 18.5" />
      </svg>
    {/if}
    <h2 class="headline" id={`${hid}-h`}>{headline}</h2>
    {#if body}<p class="body">{body}</p>{/if}
    {#if stats.length}
      <dl class="stats">
        {#each stats as s, i (s.label)}
          <div class="stat {s.tone ?? ''}" style:--i={Math.min(i, 5)}>
            <dt>{s.label}</dt>
            <dd class="num"><span class="v">{s.value}</span>{#if s.unit}<span class="u">{s.unit}</span>{/if}</dd>
          </div>
        {/each}
      </dl>
    {/if}
    {#if note}<div class="note">{@render note()}</div>{/if}
    {#if children}<div class="actions">{@render children()}</div>{/if}
  </div>
{/snippet}

{#if pinned}
  <div class="moment-layer" bind:this={layer} style:top={box ? `${box.top}px` : null} style:left={box ? `${box.left}px` : null}
    style:width={box ? `${box.width}px` : null} style:height={box ? `${box.height}px` : null}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (the scrim is a pointer shortcut for Close; Esc and the Close button are the keyboard's) -->
    <div class="scrim" aria-hidden="true" onclick={() => onclose?.()}></div>
    <div class="moment pinned" class:has-media={!!media} {id} role="dialog" aria-modal="true" aria-labelledby={`${hid}-h`}
      tabindex="-1" bind:this={card} onkeydown={keydown}>
      {@render content()}
    </div>
  </div>
{:else}
  <section class="moment" class:has-media={!!media} {id} aria-labelledby={`${hid}-h`} bind:this={card}>
    {@render content()}
  </section>
{/if}

<style>
  /* Pinned: over the centre pane (measured), above its sticky toolbars, below the loupe and Compare. */
  .moment-layer { position: fixed; inset: 0; z-index: 15; display: grid; place-items: center; padding: 24px; overflow: auto; }
  .scrim { position: absolute; inset: 0; background: color-mix(in oklch, var(--bg) 55%, oklch(0 0 0 / 0.5)); backdrop-filter: blur(2px); animation: moment-fade var(--t-glide) var(--ease-out) both; }
  .moment.pinned { position: relative; width: min(560px, 100%); max-height: 100%; overflow: auto; }
  .moment.pinned.has-media { width: min(760px, 100%); }
  .moment.pinned:focus { outline: none; box-shadow: var(--e-overlay), 0 0 0 2px var(--accent-text); } /* the card itself is focused only when it has no button */

  .moment {
    display: grid; gap: 24px; align-items: center;
    padding: 28px; border-radius: var(--r3);
    background: var(--raised); box-shadow: var(--e-overlay);
    animation: moment-rise var(--t-zoom) var(--ease-out) both;
  }
  .moment.has-media { grid-template-columns: minmax(0, 15rem) minmax(0, 1fr); }
  @media (max-width: 720px) { .moment.has-media { grid-template-columns: minmax(0, 1fr); } }
  .media { min-width: 0; }
  .media :global(img) { display: block; width: 100%; height: auto; max-height: 15rem; object-fit: cover; border-radius: var(--r2); }
  .words { display: grid; gap: 10px; justify-items: start; min-width: 0; }

  /* The check draws with its real length (dash = the path's length, offset from all of it to none). */
  .mark { color: var(--ok); fill: none; stroke: currentColor; stroke-width: 2.5; stroke-linecap: round; stroke-linejoin: round; }
  .mark .ring, .mark .tick { stroke-dasharray: var(--len) var(--len); stroke-dashoffset: 0; }
  .mark .ring { animation: moment-draw var(--t-dissolve) var(--ease-out) both; }
  .mark .tick { stroke-width: 3; animation: moment-draw var(--t-glide) var(--ease-out) calc(var(--t-dissolve) * 0.6) both; }

  .live-dot { display: inline-flex; align-items: center; gap: 8px; padding: 3px 10px 3px 8px; border-radius: 99px; background: color-mix(in oklch, var(--ok) 16%, transparent); color: var(--ok); font-weight: 600; font-size: var(--step--1); }
  .live-dot i { width: 10px; height: 10px; border-radius: 50%; background: var(--ok); animation: moment-pulse calc(var(--t-dissolve) * 3) var(--ease-out) 3; }

  .headline { margin: 0; font: italic 500 var(--step-3)/1.15 var(--font-moment); color: var(--fg); text-wrap: balance; }
  .body { margin: 0; color: var(--muted); max-width: 52ch; text-wrap: pretty; }

  /* The numbers rise in right behind the card (at most --t-quick late), and rest visible. */
  .stats { display: flex; flex-wrap: wrap; gap: 12px 32px; margin: 8px 0 4px; }
  .stat { display: flex; flex-direction: column-reverse; gap: 2px; animation: moment-number var(--t-zoom) var(--ease-out) both; animation-delay: calc(var(--i) * var(--t-quick) / 4); }
  .stat dt { color: var(--muted); font-size: var(--step--1); }
  .stat dd { margin: 0; font: 700 var(--step-3)/1 var(--font-display); letter-spacing: -0.02em; font-variant-numeric: tabular-nums; color: var(--fg); }
  .stat .u { margin-left: 0.2em; font-size: var(--step-1); font-weight: 600; color: var(--muted); letter-spacing: 0; }
  .stat.accent dd .v { color: var(--accent-text); }
  .stat.ok dd .v { color: var(--ok); }
  .stat.warn dd .v { color: var(--warn); }
  .stat.danger dd .v { color: var(--danger); }
  .stat.muted dd .v { color: var(--muted); }

  .note { color: var(--muted); font-size: var(--step--1); max-width: 60ch; }
  .note :global(p) { margin: 0; }
  .actions { display: flex; flex-wrap: wrap; gap: 10px; margin-top: 8px; }
  /* A primary that can't act reads as neutral, never as washed-out violet. */
  .actions :global(.btn.primary:disabled) { background: var(--well); color: var(--muted); border-color: var(--control-border); opacity: 1; }

  @keyframes moment-rise { from { opacity: 0; transform: translateY(18px) scale(0.98); } }
  @keyframes moment-fade { from { opacity: 0; } }
  @keyframes moment-draw { from { stroke-dashoffset: var(--len); } }
  @keyframes moment-number { from { opacity: 0; transform: translateY(6px); } }
  @keyframes moment-pulse { 0% { box-shadow: 0 0 0 0 color-mix(in oklch, var(--ok) 55%, transparent); } 70%, 100% { box-shadow: 0 0 0 8px transparent; } }
</style>
