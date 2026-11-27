<script lang="ts">
  // While tethering is switched on: whether the camera is getting through (decision D6), where new
  // shots go, and the segment controls (like Lightroom's tether bar). Never modal: Space or
  // Ctrl/⌘+Shift+T starts the next segment from anywhere but a text field.
  import { app } from "../lib/state.svelte";
  import { events } from "../lib/bindings";
  // Only this bar uses it: imported here rather than through lib/types.ts.
  import type { TetherStatus_Serialize as TetherStatus } from "../lib/bindings";
  import { kbd, platform } from "../lib/format";
  import { keysOf, shortcut } from "../lib/keys";
  import SegmentName from "./SegmentName.svelte";

  const t = $derived(app.tether!);
  const day = $derived(t.segment_day?.split("/").pop() ?? "Today's folder");
  // The status as the receiver reports it, kept live between `tetherInfo` refreshes.
  let live = $state<TetherStatus | null>(null);
  const st = $derived(live ?? t.status);
  $effect(() => {
    const off = events.tetherStatus.listen(({ payload }) => (live = payload));
    return () => { off.then((f) => f()); };
  });
  // A fresh `tetherInfo` (settings saved, a batch) is newer than the last event.
  $effect(() => { void t; live = null; });
  let now = $state(Date.now());
  $effect(() => { const i = setInterval(() => (now = Date.now()), 1000); return () => clearInterval(i); });

  const failed = $derived(st.state.state === "failed" || st.state.state === "login-refused" || st.state.state === "locked");
  function ago(ms: number): string {
    const s = Math.max(0, Math.round((now - ms) / 1000));
    return s < 60 ? `${s} s ago` : s < 3600 ? `${Math.floor(s / 60)} min ago` : `${Math.floor(s / 3600)} h ago`;
  }
  const words = $derived.by(() => {
    const s = st.state;
    switch (s.state) {
      case "off": return "Off";
      case "waiting": return "Waiting for camera";
      case "connected": return `Connected · ${s.via.join(", ")}`;
      case "login-refused": return `Login refused · ${s.address}`;
      case "locked": return `Locked (${Math.max(1, Math.ceil((s.until_ms - now) / 60000))} min) · ${s.address}`;
      case "failed": return `Failed: ${s.reason}`;
    }
  });
  const hint = $derived.by(() => {
    switch (st.state.state) {
      case "waiting": return `On the camera: Host Name ${t.host ?? "this computer's address"}, Port ${t.port}`;
      case "login-refused": return "The camera's user name or password doesn't match Settings";
      case "locked": return "Too many wrong passwords from this camera: it's turned away for 5 minutes";
      default: return "";
    }
  });
  const count = $derived(st.in_segment == null ? "" : ` (${st.in_segment} in ${t.segment ? "this segment" : "the day folder"})`);
</script>

<div class="tether-bar chrome" class:failed role="region" aria-label="Tethered shoot">
  <span class="live" id="tether-status" data-state={st.state.state} title={hint} role="status">
    <i></i>{words}{#if st.state.state === "waiting"} <span class="src mono">{t.host ?? ""}:{t.port}</span>{/if}
  </span>
  {#if failed}<button class="btn ghost" type="button" id="tether-settings" onclick={() => (app.settingsOpen = "normal")}>Open Settings</button>{/if}
  {#if st.last_shot_ms != null}<span class="last" id="tether-last">Last shot {ago(st.last_shot_ms)}{count}</span>{/if}
  <span class="where" title="Where new shots go">
    {#if t.segment}{day} <span class="sep">›</span> <b>{t.segment.folder}</b>{:else}{day}{/if}
  </span>
  {#if t.segment}{#key t.segment.number}<SegmentName segment={t.segment} onsave={(n, p) => app.nameSegment(n, p)} compact />{/key}{/if}
  <span class="spacer"></span>
  {#if t.running}
    <button class="btn primary" type="button" id="new-segment" onclick={() => app.newSegment()} title={`New segment (${keysOf(shortcut("new-segment")!, platform === "mac").join(" or ")})`}>
      New segment <kbd>{kbd("new-segment")}</kbd>
    </button>
    {#if t.segment}<button class="btn ghost" type="button" onclick={() => app.endSegments()} title="New shots go to the day folder itself">No segments</button>{/if}
  {/if}
</div>

<style>
  .tether-bar { position: absolute; left: 50%; bottom: 16px; transform: translateX(-50%); z-index: 20; display: flex; align-items: center; gap: 12px;
    max-width: calc(100% - 32px); padding: 8px 10px 8px 14px; border: 1px solid var(--line); border-radius: 12px;
    background: color-mix(in oklch, var(--panel) 88%, transparent); backdrop-filter: blur(14px); box-shadow: 0 16px 40px oklch(0 0 0 / 0.35); }
  .tether-bar.failed { border-color: var(--danger); }
  .live { display: inline-flex; align-items: center; gap: 6px; color: var(--accent); font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; max-width: 46ch; }
  .live i { flex: none; width: 8px; height: 8px; border-radius: 50%; background: currentColor; }
  .live[data-state="connected"] i { animation: pulse 1.6s ease-in-out infinite; }
  .live[data-state="waiting"] { color: var(--muted); }
  .failed .live { color: var(--danger); }
  @keyframes pulse { 50% { opacity: .35; } }
  .src { color: var(--muted); font-weight: 400; }
  .last { color: var(--muted); white-space: nowrap; }
  .where { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .where b { color: var(--fg); font-weight: 600; }
  .sep { color: var(--faint); }
  .spacer { flex: 1; }
  kbd { margin-left: 6px; }
  @media (prefers-reduced-motion: reduce) { .live i { animation: none; } }
</style>
