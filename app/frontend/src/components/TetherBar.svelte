<script lang="ts">
  // While tethering is switched on: whether the camera is getting through (decision D6), where new
  // shots go, and the segment controls (like Lightroom's tether bar). Never modal: Space or
  // Ctrl/⌘+Shift+T starts the next segment from anywhere but a text field.
  import { app } from "../lib/state.svelte";
  import { onResize } from "../lib/observe";
  import { say } from "../lib/messages.svelte";
  import { commands, events } from "../lib/bindings";
  // Only this bar uses it: imported here rather than through lib/types.ts.
  import type { TetherStatus_Serialize as TetherStatus } from "../lib/bindings";
  import { kbd, platform } from "../lib/format";
  import { keysOf, shortcut } from "../lib/keys";
  import SegmentName from "./SegmentName.svelte";
  import LivePublish from "./LivePublish.svelte";
  import { announce } from "../lib/announce";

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
      case "login-refused": return s.user != null ? `Shotseer expects the user "${t.user}"` : "The camera's password doesn't match Settings";
      case "locked": return "Too many wrong passwords from this camera: it's turned away for 5 minutes, or let it try again now";
      case "gave-up": return "It connected and closed without logging in: on the camera, turn Secure Protocol (FTPS/SFTP) off";
      case "out-of-reach": return isPhone ? "A shot stopped mid-transfer. The phone keeps it and sends it again when back in range" : "A shot stopped mid-transfer. The camera sends it again when back in range: check its transfer list";
      case "usb-no-shot-yet": return "Sony, Canon and Fujifilm cameras may not send over USB to Shotseer: if no shot arrives, use FTP (Settings)";
      case "paused": return "Cameras are turned away until you resume";
      default: return "";
    }
  });
  // Shown on the bar, not only as a tooltip, wherever there's something to do or check: what's wrong and
  // what to do about it. Waiting with an address shows the address beside the status; the rest is the title.
  const why = $derived(st.state.state === "waiting" && !isPhone && t.host ? "" : hint);
  // Said once per change of state (never the bar as a live region): "Connected · Wi-Fi", "Wrong password…".
  let saidState = "";
  $effect(() => {
    const s = st.state;
    const key = `${s.state}|${"address" in s ? s.address : ""}`;
    if (key === saidState) return;
    const first = saidState === "";
    saidState = key;
    if (first && s.state === "waiting") return; // the bar appearing isn't news
    announce(why ? `Tethering: ${words}. ${why}` : `Tethering: ${words}`, failed);
  });
  const count = $derived(st.in_segment == null ? "" : ` (${st.in_segment} in ${t.segment ? "this segment" : "the day folder"})`);
  async function unlock() { try { await commands.tetherUnlock(); } catch (e) { say.fail("unlock the camera's login", e); } }
  async function pause(on: boolean) { try { await commands.tetherPause(on); } catch (e) { say.fail(on ? "pause receiving" : "resume receiving", e); } await app.refreshTether(); }
  // stream E (E-A1): each batch is scored on arrival (blinks, missed focus, misfires, against the rest of
  // its burst), shown here while a reshoot is still possible.
  type LiveCall = { name: string; path: string; calls: string[]; reasons: string[] };
  let calls = $state<LiveCall[] | null>(null);
  $effect(() => {
    const off = events.tetherBatch.listen(({ payload }) => {
      const paths = payload.paths ?? [];
      if (!paths.length) return;
      commands.cullLive(paths).then((c) => {
        if (!c.length) return;
        calls = c.slice(-4);
        const off = calls.filter((x) => x.calls.length);
        announce(off.length ? off.map((x) => `${x.name}: ${x.calls.join(", ").toLowerCase()}`).join(". ") : calls.length === 1 ? `${calls[0].name} looks good` : `Last ${calls.length} look good`);
      }).catch(() => {});
    });
    return () => { off.then((f) => f()); };
  });
  const bad = $derived((calls ?? []).filter((c) => c.calls.length));
  // A new segment flashes where shots now go (J7-17).
  let flash = $state(false);
  $effect(() => { void t.segment?.number; flash = true; const i = setTimeout(() => (flash = false), 1200); return () => clearTimeout(i); });
  // Over the loupe or Compare the bar takes the stage's dark tokens.
  const onStage = $derived(!!(app.viewer || app.compare));
  // The toast sits above the bar (Toast.svelte reads --tether-clear: the bar's top from the window's bottom),
  // and the grid scrolls clear of it (global.css reads --tether-h: the same, with a little air).
  let bar = $state<HTMLDivElement>();
  $effect(() => {
    const el = bar;
    if (!el) return;
    const root = document.documentElement;
    const put = () => {
      const clear = Math.max(0, Math.round(window.innerHeight - el.getBoundingClientRect().top));
      root.style.setProperty("--tether-clear", `${clear}px`);
      root.style.setProperty("--tether-h", `${clear + 8}px`);
    };
    put();
    const stopSize = onResize([el, document.body], put);
    return () => { stopSize(); root.style.removeProperty("--tether-clear"); root.style.removeProperty("--tether-h"); };
  });
</script>

<!-- Safelight: the controls keep their places whatever the state (status | where shots go | Publish live |
     New segment | Pause or Resume); only the status's words and colour change. What there is to read or fix
     (why, the last shot, the cull's calls, problems) sits on a line above them, so the controls never move. -->
<div class="tether-bar chrome" class:failed class:caution class:on-stage={onStage} role="region" aria-label="Tethered shoot" bind:this={bar}>
  {#if why || st.state.state === "locked" || failed || st.ftp_problem || st.last_shot_ms != null || calls || st.filing || st.left_out}
    <div class="details">
      {#if why}<span class="why" id="tether-why" title={why}>{why}</span>{/if}
      {#if st.state.state === "locked"}<button class="btn ghost" type="button" id="tether-unlock" onclick={unlock}>Let the camera try again</button>{/if}
      {#if failed}<button class="btn ghost" type="button" id="tether-settings" onclick={() => (app.settingsOpen = "tether")}>Open Settings</button>{/if}
      {#if st.ftp_problem}<span class="problem" id="tether-ftp-problem" title={st.ftp_problem}>FTP: {st.ftp_problem}</span>{/if}
      {#if st.last_shot_ms != null}<span class="last" id="tether-last">Last shot {ago(st.last_shot_ms)}{count}</span>{/if}
      {#if calls}<span class="calls" id="tether-calls" class:warn={bad.length > 0} title={bad.flatMap((c) => c.reasons.map((r) => `${c.name}: ${r}`)).join("\n")}>
        {#if bad.length}{#each bad as c (c.path)}<span class="call" data-name={c.name}><b>{c.name}</b> {c.calls.join(", ").toLowerCase()}</span>{/each}
        {:else}{calls.length === 1 ? `${calls[0].name} looks good` : `Last ${calls.length} look good`}{/if}</span>{/if}
      {#if st.filing}<span class="problem" id="tether-filing" title={st.filing.reason}>{st.filing.waiting} waiting to be filed: {st.filing.reason}</span>{/if}
      {#if st.left_out}<span class="last" id="tether-left-out" title="Already in the library, or left out by your import rules (JPEGs when RAW only). Kept in the library's .shotseer/tether/left-out folder.">{st.left_out} left out <span class="aside">(already in the library, or by your import rules)</span></span>{/if}
    </div>
  {/if}
  <div class="controls">
    <span class="live" id="tether-status" data-state={st.state.state} data-port={isPhone ? t.phone?.port : t.port} title={hint}>
      <i></i><span class="words">{words}{#if st.state.state === "waiting"} <span class="src mono">{t.host ?? ""}:{isPhone ? (t.phone?.port ?? "") : t.port}</span>{/if}</span>
    </span>
    <span class="folder">
      <span class="where" class:flash title="Where new shots go">
        {#if t.segment}{day} <span class="sep">›</span> <b>{t.segment.folder}</b>{:else}{day}{/if}
      </span>
      {#if t.segment}{#key t.segment.number}<SegmentName segment={t.segment} onsave={(n, p) => app.nameSegment(n, p)} compact />{/key}{/if}
      {#if t.segment && t.running && st.state.state !== "paused"}<button class="btn ghost" type="button" id="tether-day-folder" onclick={() => app.endSegments()} title="New shots go to the day folder itself">Back to day folder</button>{/if}
    </span>
    <LivePublish />
    <button class="btn" type="button" id="new-segment" disabled={!t.running || st.state.state === "paused"} onclick={() => app.newSegment()} title={`New segment (${keysOf(shortcut("new-segment")!, platform === "mac").join(" or ")})`}>
      New segment <kbd>{kbd("new-segment")}</kbd>
    </button>
    {#if st.state.state === "paused"}
      <button class="btn ghost pause" type="button" id="tether-resume" onclick={() => pause(false)}>Resume</button>
    {:else}
      <button class="btn ghost pause" type="button" id="tether-pause" disabled={!t.running} onclick={() => pause(true)} title="Turn cameras away for now; tethering stays on">Pause</button>
    {/if}
  </div>
</div>

<style>
  /* Floats over the view, clear of the loupe's filmstrip (92 px + its edge) and Compare's strip (72 px). One
     width whatever the state, so nothing in it moves when the status's words change. */
  .tether-bar { --strip-clear: 0px; position: absolute; left: 50%; bottom: calc(var(--strip-clear) + 16px); transform: translateX(-50%); z-index: 20;
    display: grid; gap: 6px; width: min(calc(100% - 32px), 64rem);
    padding: 8px 10px 8px 14px; border: 1px solid var(--line); border-radius: var(--r3);
    background: color-mix(in oklch, var(--panel) 88%, transparent); color: var(--fg); backdrop-filter: blur(14px); box-shadow: var(--e-float);
    transition: border-color var(--t-glide) var(--ease-out); }
  :global(.center:has(#filmstrip:not([hidden]))) > .tether-bar { --strip-clear: 93px; }
  :global(.center:has(#compare .strip)) > .tether-bar { --strip-clear: 72px; }
  .tether-bar.failed { border-color: var(--danger); }
  /* Fixed slots: status | where shots go | Publish live | New segment | Pause. */
  .controls { display: grid; grid-template-columns: minmax(0, 17rem) minmax(0, 1fr) minmax(0, 16rem) auto 5.5rem; align-items: center; gap: 12px; }
  .controls > * { min-width: 0; }
  .details { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 14px; padding-bottom: 6px; border-bottom: 1px solid var(--line); font-size: var(--step--1); }
  .details > * { min-width: 0; max-width: 100%; }
  /* Connected is good news, a caution is something to check on the camera, a failure is broken: three
     colours, never shared, and the dot's shape stays. */
  .live { display: inline-flex; align-items: center; gap: 6px; color: var(--fg); font-weight: 600; white-space: nowrap; transition: color var(--t-glide) var(--ease-out); }
  .live .words { overflow: hidden; text-overflow: ellipsis; }
  .live i { flex: none; width: 8px; height: 8px; border-radius: 50%; background: currentColor; }
  .live[data-state="connected"] { color: var(--ok); }
  .live[data-state="connected"] i { animation: pulse var(--t-pulse) var(--ease-inout) 3; }
  .live[data-state="waiting"], .live[data-state="paused"], .live[data-state="off"] { color: var(--muted); }
  .caution .live { color: var(--warn); }
  .failed .live { color: var(--danger); }
  .folder { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .why { color: var(--muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1 1 24ch; max-width: 60ch; }
  .problem { color: var(--danger); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 36ch; }
  .where.flash b { animation: flash var(--t-dissolve) var(--ease-out); }
  @keyframes flash { 0%, 40% { background: color-mix(in oklch, var(--fg) 22%, transparent); } 100% { background: transparent; } }
  @keyframes pulse { 50% { opacity: .35; } }
  .src { color: var(--muted); font-weight: 400; }
  .last { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .calls { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; max-width: 46ch; display: inline-flex; gap: 10px; }
  .calls.warn { color: var(--danger); }
  .call b { font-weight: 600; }
  .where { color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; padding: 1px 3px; border-radius: var(--r1); }
  .where b { color: var(--fg); font-weight: 600; }
  .sep { color: var(--faint); }
  .pause { justify-self: end; }
  kbd { margin-left: 6px; }
  @media (prefers-reduced-motion: reduce) { .live i, .where.flash b { animation: none; } }
</style>
