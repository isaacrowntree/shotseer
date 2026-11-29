<script lang="ts">
  import { thumbUrl } from "../lib/api";
  import { preload, stampOf } from "../lib/editstamps.svelte"; // stream D2: tiles show the edit
  import { LABEL_COLORS, stars } from "../lib/format";
  import type { Marks } from "../lib/marks.svelte";
  import type { Selection } from "../lib/selection.svelte";
  import type { Cull, Shot } from "../lib/types";
  import { kindName, verdictChips } from "../lib/stacks";
  import { shotWords } from "../lib/announce"; // stream F
  import { getContext } from "svelte";
  import { dragOut } from "../lib/dragout"; // stream G2: drag out to Finder, Explorer, other apps

  let { shot, onopen = null, sel = null, dim = false, reason = null, pick = null, marks = null, verdict = null, stack = null, instack = false, onexpand = null, oncontextmenu = null }: {
    shot: Shot;
    /** Double-click or Enter (without a selection: a click too). */
    onopen?: (() => void) | null;
    /** The grid's selection (D1): a click selects, Ctrl/⌘-click adds, Shift-click a range, double-click opens. */
    sel?: Selection | null;
    dim?: boolean;
    /** Why a dimmed tile is dimmed ("Already in your library"), shown on it (Stream B2). */
    /** Why a dimmed import tile isn't new ("In library", "Duplicate"…). */
    reason?: { text: string; title: string } | null;
    pick?: { on: boolean; toggle: () => void } | null;
    /** Your flag, stars and label (library shots; lib/marks.svelte.ts). */
    marks?: Marks | null;
    /** The automatic verdict (library days, once analysed): chips only, never a reject (D3). */
    verdict?: Cull | null;
    /** stream E: this tile stands for a stack (closed), or is an open stack's first frame: its badge. */
    stack?: { open: boolean; text: string; size: number; hidden: boolean } | null;
    /** Part of an open stack (a bracket under the frames). */
    instack?: boolean;
    onexpand?: (() => void) | null;
    /** Right-click (Control-click on the Mac): the tile joins the selection first (Stream G's menu). */
    oncontextmenu?: ((e: MouseEvent) => void) | null;
  } = $props();
  const selected = $derived(!!sel?.has(shot));
  const focus = $derived(!!sel?.isFocus(shot));
  const tabindex = $derived(sel ? (sel.tabStop(shot) ? 0 : -1) : 0);
  // A click's mousedown focuses the tile (Windows, Linux): the click decides, not the focus. Marked on
  // `mousedown`, the event that moves focus: `pointerdown` doesn't fire while another button counts as
  // held (WebKitGTK still holds the secondary one after a context menu). The focus would then select the tile alone before a Ctrl/⌘-click toggles it back out.
  let pressing = false;
  function click(e: MouseEvent) {
    pressing = false;
    if (!sel) { onopen?.(); return; }
    if (e.detail > 1) return; // the second click of a double-click: `dblclick` opens
    sel.click(shot, e);
  }
  function dblclick(e: MouseEvent) {
    if (!sel || e.shiftKey || e.ctrlKey || e.metaKey) return;
    if (onopen) onopen(); else sel.open(shot);
  }
  const rejected = $derived(marks?.flag === "reject");
  /** Every verdict with its reason (J3-07, E-A4); kept, muted, once you've flagged the photo. */
  const chips = $derived(verdictChips(verdict));
  /** Stream F (J13-10): the tile's name carries every state it shows (a screen reader hears it on focus). */
  const words = $derived(shotWords(shot, {
    marks, verdicts: chips, suggested: !!verdict?.suggested && !marks?.flag && !chips.some((c) => c.bad),
    ticked: pick ? pick.on : null, reason: reason?.text ?? null,
    stack: stack ? `${kindName(shot)} of ${stack.size}${stack.open ? ", open" : stack.text.includes("·") ? `, ${stack.text.split(" · ").slice(1).join(", ")}` : ""}` : null,
  }));

  let loaded = $state(false);
  // stream H: the thumbnail server cancels tiles scrolled past; the lazy image asks again when it's back in view.
  let retry = $state(0);
  let measured = $state<number | null>(null);
  const ar = $derived(measured ?? (shot.aspect || 1.5));
  // Stream F: format badges only where the shot isn't the view's usual kind (a JPEG among RAW+JPEGs).
  const usual = getContext<(() => string | null) | undefined>("usual-kind");
  const badges = $derived(usual?.() === shot.kind ? [] : ({ "raw+jpeg": ["RAW", "JPG"], raw: ["RAW"], jpeg: ["JPG"], video: ["VIDEO"] } as Record<string, string[]>)[shot.kind] ?? []);

  // Stream D2 (PIPE): the tile shows its edit. The camera's picture paints first; the edited one is
  // drawn in the server's lowest lane and swapped in once it has loaded.
  // The picture's pixels match the tile on screen (its width × the screen's density), from the server's
  // ladder: 400 px for small tiles, 1280 for large ones or a Retina screen (a fixed 400 looked soft when big).
  let tileW = $state(0);
  const rung = $derived(tileW * (typeof devicePixelRatio === "number" ? devicePixelRatio : 1) > 520 ? 1280 : 400);
  const stamp = $derived(stampOf(shot));
  let editedSrc = $state<string | null>(null);
  $effect(() => {
    const s = stamp, path = shot.thumb;
    if (!s) { editedSrc = null; return; }
    if (!loaded) return;
    const url = thumbUrl(path, rung, "edit", 0, s);
    let live = true;
    preload(url).then((ok) => { if (live && ok) editedSrc = url; });
    return () => { live = false; };
  });

  function onload(e: Event) {
    const img = e.currentTarget as HTMLImageElement;
    if (img.naturalWidth && img.naturalHeight) measured = img.naturalWidth / img.naturalHeight;
    loaded = true;
  }
</script>

<button class="tile" class:instack class:dim class:unpicked={pick && !pick.on} class:rejected class:flag-pick={marks?.flag === "pick"} class:selected class:focus type="button"
  data-id={shot.id} data-key={shot.thumb} role={sel ? "option" : undefined} aria-selected={sel ? selected : undefined}
  {tabindex}
  title={`${shot.name} · ${shot.taken.replace("T", " ")}`} style:--ar={ar.toFixed(3)} bind:clientWidth={tileW}
  onmousedown={() => (pressing = true)} onclick={click} ondblclick={dblclick}
  draggable="true" ondragstart={(e) => { pressing = false; dragOut(e, shot); }}
  onfocus={() => { if (!pressing) sel?.focused(shot); }}
  oncontextmenu={(e) => { pressing = false; sel?.context(shot); oncontextmenu?.(e); }}>
  <span class="sr-only words">{words}</span>
  <img src={editedSrc ?? thumbUrl(shot.thumb, rung, undefined, retry)} data-edited={editedSrc ? "" : undefined} alt="" loading="lazy" decoding="async" draggable="false"
    class:loaded onload={onload} onerror={() => { if (retry < 3) retry++; else loaded = true; }} />
  {#if shot.kind === "video"}<span class="video-mark" aria-hidden="true"></span>{/if}
  <!-- Stream F: the tile's name is its words (every state it shows, J13-10), as text a screen reader reads;
       what's drawn is hidden from it (it would be read twice). Stars bottom left, apart from the format; the colour label is a strip along the bottom
       edge; the format only when it isn't the view's usual kind; the name on hover or focus. -->
  {#if marks?.rating}<span class="badge stars" aria-hidden="true" title={`${marks.rating} star${marks.rating === 1 ? "" : "s"}`}>{stars(marks.rating)}</span>{/if}
  {#if marks?.label}<span class="badge label" aria-hidden="true" style:--label={LABEL_COLORS[marks.label]} title={`${marks.label} label`}></span>{/if}
  {#if badges.length}<span class="badges" aria-hidden="true">{#each badges as b (b)}<span class="badge">{b}</span>{/each}</span>{/if}
  <span class="name" aria-hidden="true">{shot.name}</span>
  {#if reason}<span class="cull" aria-hidden="true"><span class="chip reason" title={reason.title}>{reason.text}</span></span>{/if}
  {#if marks || verdict || stack}
    <span class="cull" aria-hidden="true">
      {#if marks?.flag === "pick"}<span class="chip pick-flag" title="Your pick (P)">Pick</span>
      {:else if marks?.flag === "reject"}<span class="chip rej" title="You rejected this (X)">Rejected</span>{/if}
      {#each chips.filter((c) => c.bad).slice(0, 2) as c (c.text)}<span class="chip soft" class:muted={!!marks?.flag} data-verdict={c.text} title={c.why}>{c.text}</span>{/each}
      {#if verdict?.suggested && !marks?.flag && !chips.some((c) => c.bad)}<span class="chip sug" title={`Suggested: ${chips.find((c) => c.text === "Suggested")?.why ?? ""}`} aria-label="Suggested"></span>{/if}
      {#if marks && shot.edited}<span class="chip exp edited" title="You edited this shot">Edited</span>{/if}<!-- stream D (named hunk, J5-09) -->
      {#if marks && shot.suggestion}<span class="chip exp suggested" data-suggestion={shot.suggestion} title={shot.suggestion === "stale" ? "A suggested edit waits, made before the crop changed: ask for a new one" : "A suggested edit waits: open it in Edit to see, apply or dismiss it"}>{shot.suggestion === "stale" ? "Suggestion (stale)" : "Suggested edit"}</span>{/if}<!-- stream AIEDIT -->
      {#if marks && shot.exported}<span class="chip exp" title="You exported this shot">Exported</span>{/if}
      {#if shot.made_by}<span class="chip tool" data-tool={shot.made_by} title={`Made by ${shot.made_by} from the photo before it`}>{shot.made_by}</span>{/if}
    </span>
    {#if stack}
      <span class="stack" class:hidden-best={stack.hidden} aria-hidden="true" data-stack-kind={shot.stack?.kind}
        title={stack.open ? `Close this ${kindName(shot).toLowerCase()} (S)` : `${kindName(shot)}: ${stack.text}. Show all ${stack.size} frames (S)${stack.hidden ? "; the suggested frame is inside" : ""}`}
        onclick={(e) => { e.stopPropagation(); onexpand?.(); }}>{stack.open ? "−" : `${shot.stack?.kind === "burst" ? "" : kindName(shot) + " "}${stack.text}`}</span>
    {/if}
  {/if}
  {#if pick}
    <span class="pick" aria-hidden="true" data-on={pick.on} title="Include in import (X)"
      onclick={(e) => { e.stopPropagation(); pick.toggle(); }}></span>
  {/if}
</button>

<style>
  .tile {
    position: relative; padding: 0; border: 0; border-radius: var(--r1);
    flex: var(--ar) 1 calc(var(--ar) * var(--tile));
    max-width: calc(var(--ar) * var(--tile) * 1.9);
    aspect-ratio: var(--ar);
    background: var(--well); overflow: hidden; cursor: default;
  }
  img { width: 100%; height: 100%; object-fit: cover; display: block; opacity: 0; transition: opacity 0.25s; }
  img.loaded { opacity: 1; }
  /* Three rings, never confused (D1): your pick (amber, tight), the selection (a light frame around the
     tile, brighter on the focus shot) and keyboard focus (the outline, outside both). */
  .tile { box-shadow: var(--pick-ring, 0 0 0 0 transparent), var(--sel-ring, 0 0 0 0 transparent); }
  .tile:hover { --sel-ring: 0 0 0 1px var(--line); }
  .tile.selected { --sel-ring: 0 0 0 4px var(--bg), 0 0 0 6px color-mix(in oklch, var(--fg) 55%, transparent); }
  .tile.selected.focus { --sel-ring: 0 0 0 4px var(--bg), 0 0 0 6px var(--fg); }
  .tile:focus-visible { outline: 2px solid var(--focus); outline-offset: 8px; }
  .badges { position: absolute; right: 5px; bottom: 9px; display: flex; gap: 3px; }
  .badge {
    font: 600 var(--step--2)/1 var(--font-ui); letter-spacing: 0.04em; padding: 3px 5px; border-radius: var(--r1);
    background: var(--scrim); color: var(--scrim-fg); backdrop-filter: blur(6px);
  }
  .badge.stars { position: absolute; left: 5px; bottom: 9px; color: oklch(0.9 0.14 90); letter-spacing: 0.08em; }
  .badge.label { position: absolute; left: 0; right: 0; bottom: 0; height: 5px; padding: 0; border-radius: 0; background: var(--label); backdrop-filter: none; }
  .tile:hover .badges, .tile:focus-visible .badges { opacity: 0; }
  .tile.dim img { filter: grayscale(0.6) brightness(0.55); }
  .tile.unpicked img { opacity: 0.38; }
  .name {
    position: absolute; right: 5px; bottom: 9px; font: 500 var(--step--2)/1 var(--font-mono); color: var(--scrim-fg);
    background: var(--scrim); padding: 3px 4px; border-radius: var(--r1); opacity: 0; transition: opacity 0.15s;
  }
  .tile:hover .name, .tile:focus-visible .name { opacity: 1; }
  .video-mark { position: absolute; inset: 0; margin: auto; width: 34px; height: 34px; border-radius: 50%; background: oklch(0.15 0 0 / 0.55); display: grid; place-items: center; }
  .video-mark::after { content: ""; border-left: 11px solid oklch(0.97 0 0); border-block: 7px solid transparent; margin-left: 3px; }
  .tile.rejected img { opacity: 0.35; filter: grayscale(0.7); }
  .tile.flag-pick { --pick-ring: inset 0 0 0 2px var(--accent); }
  .cull { position: absolute; right: 5px; top: 5px; display: flex; gap: 4px; }
  .chip { font: 600 var(--step--2)/1 var(--font-ui); letter-spacing: 0.03em; padding: 4px 6px; border-radius: var(--r1); background: var(--scrim); color: var(--scrim-fg); backdrop-filter: blur(6px); }
  .chip.pick-flag { background: var(--accent); color: var(--accent-ink); }
  .chip.rej { background: oklch(0.55 0.17 28 / 0.9); }
  .chip.exp { background: oklch(0.45 0.09 240 / 0.9); }
  .chip.tool { background: oklch(0.42 0.1 300 / 0.9); }
  .chip.soft { background: oklch(0.15 0 0 / 0.75); color: oklch(0.85 0.1 60); }
  .chip.soft.muted { opacity: 0.6; }
  /* stream E: a suggestion is a hollow dot, never a star (it isn't a rating or a pick). */
  .chip.sug { width: 12px; height: 12px; padding: 0; border-radius: 50%; background: oklch(0.15 0 0 / 0.5); border: 2px solid var(--accent); box-sizing: border-box; align-self: center; }
  .tile.instack { box-shadow: var(--pick-ring, 0 0 0 0 transparent), var(--sel-ring, 0 0 0 0 transparent), 0 4px 0 -1px var(--accent-soft, oklch(0.7 0.1 80 / 0.5)); }
  .stack.hidden-best::after { content: ""; display: inline-block; width: 7px; height: 7px; margin-left: 5px; border-radius: 50%; border: 1.5px solid var(--accent); vertical-align: 0; }
  .stack { position: absolute; left: 5px; top: 5px; min-width: 26px; text-align: center; font: 700 var(--step--2)/1 var(--font-ui); padding: 4px 6px; border-radius: var(--r1); background: oklch(0.15 0 0 / 0.75); color: oklch(0.97 0 0); cursor: default; }
  .stack:hover { background: var(--accent); color: var(--accent-ink); }
  .pick {
    position: absolute; left: 6px; top: 6px; width: 20px; height: 20px; border-radius: var(--r2);
    background: oklch(0.15 0 0 / 0.55); border: 1.5px solid oklch(1 0 0 / 0.85); display: grid; place-items: center; cursor: default;
  }
  .pick[data-on="true"] { background: var(--accent); border-color: var(--accent); }
  .pick[data-on="true"]::after { content: ""; width: 10px; height: 5px; border: 2px solid var(--accent-ink); border-top: 0; border-right: 0; transform: translateY(-1px) rotate(-45deg); }
  /* Windows Contrast themes (J13-03): shadows and backgrounds are dropped, so the rings become outlines
     and the label keeps its own colour. */
  @media (forced-colors: active) {
    .tile.selected { outline: 3px solid Highlight; outline-offset: 2px; }
    .tile.flag-pick { border: 3px solid Highlight; }
    .tile:focus-visible { outline: 3px dashed CanvasText; outline-offset: 6px; }
    .badge.label { forced-color-adjust: none; border-top: 1px solid CanvasText; }
    .chip, .badge, .stack, .name { border: 1px solid CanvasText; }
  }
</style>
