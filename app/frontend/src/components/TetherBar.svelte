<script lang="ts">
  // While tethering is switched on: whether the camera is getting through (decision D6), where new
  // shots go, and the segment controls (like Lightroom's tether bar). Never modal: Space or
  // Ctrl/⌘+Shift+T starts the next segment from anywhere but a text field.
  import { app } from "../lib/state.svelte";
  import { commands, events } from "../lib/bindings";
  // Only this bar uses it: imported here rather than through lib/types.ts.
  import type { TetherStatus_Serialize as TetherStatus } from "../lib/bindings";
  import { kbd, platform } from "../lib/format";
  import { keysOf, shortcut } from "../lib/keys";
  import SegmentName from "./SegmentName.svelte";
  import LivePublish from "./LivePublish.svelte";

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

  const failed = $derived(["failed", "login-refused", "locked", "gave-up", "unpaired", "code-burned"].includes(st.state.state));
  // A phone (Shutterdrop) or a camera: the bar's words say which.
  const isPhone = $derived(st.source === "phone");
  const spaced = (c: string) => (c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : c);
  // Something to check on the camera, not a broken receiver (J7-04, J7-10).
  const caution = $derived(["out-of-reach", "usb-no-shot-yet", "trying", "pairing"].includes(st.state.state));
  function ago(ms: number): string {
    const s = Math.max(0, Math.round((now - ms) / 1000));
    return s < 60 ? `${s} s ago` : s < 3600 ? `${Math.floor(s / 60)} min ago` : `${Math.floor(s / 3600)} h ago`;
  }
  const words = $derived.by(() => {
    const s = st.state;
    switch (s.state) {
      case "off": return "Off";
      case "paused": return "Paused";
      case "waiting": return isPhone ? "Waiting for phone" : "Waiting for camera";
      case "trying": return `Camera at ${s.address} logging in…`;
      case "connected": return `Connected · ${s.via.join(", ")}`;
      case "usb-no-shot-yet": return `${s.cameras.join(", ")} on USB: take a test shot`;
      case "login-refused": return s.user != null ? `Unknown user "${s.user}" · ${s.address}` : `Wrong password · ${s.address}`;
      case "locked": return `Locked (${Math.max(1, Math.ceil((s.until_ms - now) / 60000))} min) · ${s.address}`;
      case "gave-up": return `Camera gave up before logging in · ${s.address}`;
      case "out-of-reach": return `${isPhone ? "Phone" : "Camera"} out of reach? · ${s.address}`;
      case "failed": return `Failed: ${s.reason}`;
      case "pairing": return `Pairing code ${spaced(s.code)}`;
      case "unpaired": return `Phone not paired here · ${s.address}`;
      case "code-burned": return `Too many wrong codes · ${s.address}`;
    }
  });
  const paired = $derived((t.phone?.phones ?? []).map((p) => p.name));
  const hint = $derived.by(() => {
    const s = st.state;
    switch (s.state) {
      case "waiting":
        if (isPhone) return paired.length ? `Open Shutterdrop on ${paired.join(" or ")}` : "Pair a phone in Settings › Tethering";
        return t.host ? `On the camera: Host ${t.host}, Port ${t.port}, User ${t.user}` : "No network: join Wi-Fi or plug in Ethernet";
      case "pairing": return `In Shutterdrop, tap ${t.phone?.name ?? "this computer"} and type ${spaced(s.code)}${s.wrong ? ` (${s.wrong} wrong ${s.wrong === 1 ? "try" : "tries"} so far)` : ""}`;
      case "unpaired": return "A phone sent a shot without a key from this computer: pair it again in Settings › Tethering";
      case "code-burned": return "The code no longer works: show a new one in Settings › Tethering";
      case "login-refused": return s.user != null ? `Siftshot expects the user "${t.user}"` : "The camera's password doesn't match Settings";
      case "locked": return "Too many wrong passwords from this camera: it's turned away for 5 minutes, or let it try again now";
      case "gave-up": return "It connected and closed without logging in: on the camera, turn Secure Protocol (FTPS/SFTP) off";
      case "out-of-reach": return isPhone ? "A shot stopped mid-transfer. The phone keeps it and sends it again when back in range" : "A shot stopped mid-transfer. The camera sends it again when back in range: check its transfer list";
      case "usb-no-shot-yet": return "Sony, Canon and Fujifilm cameras may not send over USB to Siftshot: if no shot arrives, use FTP (Settings)";
      case "paused": return "Cameras are turned away until you resume";
      default: return "";
    }
  });
  // Shown on the bar, not only as a tooltip, where the photographer has something to do.
  const why = $derived(["gave-up", "out-of-reach", "usb-no-shot-yet", "unpaired"].includes(st.state.state) ? hint : "");
  const count = $derived(st.in_segment == null ? "" : ` (${st.in_segment} in ${t.segment ? "this segment" : "the day folder"})`);
  async function unlock() { try { await commands.tetherUnlock(); } catch (e) { app.showToast(String(e), true); } }
  async function pause(on: boolean) { try { await commands.tetherPause(on); } catch (e) { app.showToast(String(e), true); } await app.refreshTether(); }
  // stream E (E-A1): each batch is scored on arrival (blinks, missed focus, misfires, against the rest of
  // its burst), shown here while a reshoot is still possible.
  type LiveCall = { name: string; path: string; calls: string[]; reasons: string[] };
  let calls = $state<LiveCall[] | null>(null);
  $effect(() => {
    const off = events.tetherBatch.listen(({ payload }) => {
      const paths = payload.paths ?? [];
      if (!paths.length) return;
      commands.cullLive(paths).then((c) => { if (c.length) calls = c.slice(-4); }).catch(() => {});
    });
    return () => { off.then((f) => f()); };
  });
  const bad = $derived((calls ?? []).filter((c) => c.calls.length));
  // A new segment flashes where shots now go (J7-17).
  let flash = $state(false);
  $effect(() => { void t.segment?.number; flash = true; const i = setTimeout(() => (flash = false), 1200); return () => clearTimeout(i); });
</script>

<div class="tether-bar chrome" class:failed class:caution role="region" aria-label="Tethered shoot">
  <span class="live" id="tether-status" data-state={st.state.state} data-port={isPhone ? t.phone?.port : t.port} title={hint} role="status">
    <i></i>{words}{#if st.state.state === "waiting"} <span class="src mono">{t.host ?? ""}:{isPhone ? (t.phone?.port ?? "") : t.port}</span>{/if}
  </span>
  {#if why}<span class="why" id="tether-why">{why}</span>{/if}
  {#if st.state.state === "locked"}<button class="btn ghost" type="button" id="tether-unlock" onclick={unlock}>Let the camera try again</button>{/if}
  {#if failed}<button class="btn ghost" type="button" id="tether-settings" onclick={() => (app.settingsOpen = "tether")}>Open Settings</button>{/if}
  {#if st.ftp_problem}<span class="problem" id="tether-ftp-problem" title={st.ftp_problem}>FTP: {st.ftp_problem}</span>{/if}
  {#if st.last_shot_ms != null}<span class="last" id="tether-last">Last shot {ago(st.last_shot_ms)}{count}</span>{/if}
  {#if calls}<span class="calls" id="tether-calls" class:warn={bad.length > 0} role="status" title={bad.flatMap((c) => c.reasons.map((r) => `${c.name}: ${r}`)).join("\n")}>
    {#if bad.length}{#each bad as c (c.path)}<span class="call" data-name={c.name}><b>{c.name}</b> {c.calls.join(", ").toLowerCase()}</span>{/each}
    {:else}{calls.length === 1 ? `${calls[0].name} looks good` : `Last ${calls.length} look good`}{/if}</span>{/if}
  {#if st.filing}<span class="problem" id="tether-filing" title={st.filing.reason}>{st.filing.waiting} waiting to be filed: {st.filing.reason}</span>{/if}
  {#if st.left_out}<span class="last" id="tether-left-out" title="Already in the library, or left out by your import rules (JPEGs when RAW only). Kept in the library's .siftshot/tether/left-out folder.">{st.left_out} left out</span>{/if}
  <span class="where" class:flash title="Where new shots go">
    {#if t.segment}{day} <span class="sep">›</span> <b>{t.segment.folder}</b>{:else}{day}{/if}
  </span>
  {#if t.segment}{#key t.segment.number}<SegmentName segment={t.segment} onsave={(n, p) => app.nameSegment(n, p)} compact />{/key}{/if}
  <span class="spacer"></span>
  <LivePublish />
  {#if st.state.state === "paused"}
    <button class="btn primary" type="button" id="tether-resume" onclick={() => pause(false)}>Resume</button>
  {:else if t.running}
    <button class="btn primary" type="button" id="new-segment" onclick={() => app.newSegment()} title={`New segment (${keysOf(shortcut("new-segment")!, platform === "mac").join(" or ")})`}>
      New segment <kbd>{kbd("new-segment")}</kbd>
    </button>
    {#if t.segment}<button class="btn ghost" type="button" id="tether-day-folder" onclick={() => app.endSegments()} title="New shots go to the day folder itself">Back to day folder</button>{/if}
    <button class="btn ghost" type="button" id="tether-pause" onclick={() => pause(true)} title="Turn cameras away for now; tethering stays on">Pause</button>
  {/if}
</div>

<style>
  .tether-bar { position: absolute; left: 50%; bottom: 16px; transform: translateX(-50%); z-index: 20; display: flex; align-items: center; gap: 12px;
    max-width: calc(100% - 32px); padding: 8px 10px 8px 14px; border: 1px solid var(--line); border-radius: var(--r3);
    background: color-mix(in oklch, var(--panel) 88%, transparent); backdrop-filter: blur(14px); box-shadow: 0 16px 40px oklch(0 0 0 / 0.35); }
  .tether-bar.failed { border-color: var(--danger); }
  /* The status never gives way to the notes beside it (its own width is capped). */
  .live { flex: none; display: inline-flex; align-items: center; gap: 6px; color: var(--accent-text); font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; max-width: 46ch; }
  .live i { flex: none; width: 8px; height: 8px; border-radius: 50%; background: currentColor; }
  .live[data-state="connected"] i { animation: pulse 1.6s ease-in-out infinite; }
  .live[data-state="waiting"] { color: var(--muted); }
  .failed .live { color: var(--danger); }
  .caution .live { color: var(--accent-text); }
  .why { color: var(--muted); font-size: var(--step--1); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; max-width: 52ch; }
  .problem { color: var(--danger); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; max-width: 36ch; }
  .where.flash b { animation: flash 1.2s ease-out; }
  @keyframes flash { 0%, 40% { background: color-mix(in oklch, var(--accent) 35%, transparent); } 100% { background: transparent; } }
  @keyframes pulse { 50% { opacity: .35; } }
  .src { color: var(--muted); font-weight: 400; }
  .last { color: var(--muted); white-space: nowrap; }
  .calls { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; max-width: 46ch; display: inline-flex; gap: 10px; }
  .calls.warn { color: var(--danger); }
  .call b { font-weight: 600; }
  .where { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .where b { color: var(--fg); font-weight: 600; }
  .sep { color: var(--faint); }
  .spacer { flex: 1; }
  kbd { margin-left: 6px; }
  @media (prefers-reduced-motion: reduce) { .live i, .where.flash b { animation: none; } }
</style>
