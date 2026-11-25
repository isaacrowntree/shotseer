<script lang="ts">
  // While tethered: where new shots go, and the segment controls (like Lightroom's tether bar).
  // Never modal: Space or Ctrl/⌘+Shift+T starts the next segment from anywhere but a text field.
  import { app } from "../lib/state.svelte";
  import { kbd, platform } from "../lib/format";
  import { keysOf, shortcut } from "../lib/keys";
  import SegmentName from "./SegmentName.svelte";

  const t = $derived(app.tether!);
  const day = $derived(t.segment_day?.split("/").pop() ?? "Today's folder");
  // Where shots come from: the cameras on USB, else the camera's FTP transfer.
  const source = $derived(t.usb?.cameras.length ? `${t.usb.cameras.map((c) => c.name).join(", ")} on USB` : "FTP");
</script>

<div class="tether-bar chrome" role="region" aria-label="Tethered shoot">
  <span class="live" title="Where shots come from"><i></i>Receiving <span class="src">· {source}</span></span>
  <span class="where" title="Where new shots go">
    {#if t.segment}{day} <span class="sep">›</span> <b>{t.segment.folder}</b>{:else}{day}{/if}
  </span>
  {#if t.segment}<SegmentName segment={t.segment} onsave={(n, p) => app.nameSegment(n, p)} compact />{/if}
  <span class="spacer"></span>
  <button class="btn primary" type="button" id="new-segment" onclick={() => app.newSegment()} title={`New segment (${keysOf(shortcut("new-segment")!, platform === "mac").join(" or ")})`}>
    New segment <kbd>{kbd("new-segment")}</kbd>
  </button>
  {#if t.segment}<button class="btn ghost" type="button" onclick={() => app.endSegments()} title="New shots go to the day folder itself">No segments</button>{/if}
</div>

<style>
  .tether-bar { position: absolute; left: 50%; bottom: 16px; transform: translateX(-50%); z-index: 20; display: flex; align-items: center; gap: 12px;
    max-width: calc(100% - 32px); padding: 8px 10px 8px 14px; border: 1px solid var(--line); border-radius: 12px;
    background: color-mix(in oklch, var(--panel) 88%, transparent); backdrop-filter: blur(14px); box-shadow: 0 16px 40px oklch(0 0 0 / 0.35); }
  .live { display: inline-flex; align-items: center; gap: 6px; color: var(--accent); font-weight: 600; white-space: nowrap; }
  .live i { width: 8px; height: 8px; border-radius: 50%; background: var(--accent); animation: pulse 1.6s ease-in-out infinite; }
  @keyframes pulse { 50% { opacity: .35; } }
  .src { color: var(--muted); font-weight: 400; }
  .where { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .where b { color: var(--fg); font-weight: 600; }
  .sep { color: var(--faint); }
  .spacer { flex: 1; }
  kbd { margin-left: 6px; }
  @media (prefers-reduced-motion: reduce) { .live i { animation: none; } }
</style>
