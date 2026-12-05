<script lang="ts">
  // stream LIVEPUB: publish while tethering (ADR 0021 addendum). On the tether bar: a switch with the
  // gallery (only the frames you pick go: no other choice, the owner's decision), what each frame
  // sends (the Publish sheet's choices: People's names only if ticked there), and each new frame's
  // state: waiting for a pick, held (rejected), queued, sending, sent, failed with the reason. Pause
  // on the bar pauses it; switching tethering off finishes the queue.
  import { onMount } from "svelte";
  import { commands, events } from "../lib/bindings";
  import type { Destination, LiveInfo_Serialize as LiveInfo, LivePublishStatus_Serialize as LiveStatus, LiveFrame_Serialize as Frame } from "../lib/bindings";
  import { announce } from "../lib/announce";
  import { say, problemText } from "../lib/messages.svelte";

  let info = $state<LiveInfo | null>(null);
  let live = $state<LiveStatus | null>(null);
  const st = $derived(live ?? info?.status ?? null);
  let open = $state(false);
  let signedIn = $state<boolean | null>(null);
  let dests = $state<Destination[]>([]);
  let dest = $state("");
  let busy = $state(false);
  let problem = $state<string | null>(null);

  const on = $derived(!!info?.settings.on);
  async function load() {
    try { info = await commands.publishLiveStatus(); live = null; } catch (e) { problem = problemText(e, "check live publishing"); }
  }
  onMount(() => {
    load();
    const off = events.publishLive.listen(({ payload: s }) => {
      const before = live ?? info?.status;
      live = s;
      if (s.problem && s.problem !== before?.problem) announce(`Live publishing stopped: ${s.problem}`, true);
      else if (s.failed > (before?.failed ?? 0)) announce(`A frame didn't reach Nexxara: it's tried again`);
    });
    return () => { off.then((f) => f()); };
  });

  async function toggle() {
    open = !open;
    if (!open) return;
    problem = null;
    try {
      const s = await commands.publishStatus();
      signedIn = !!s.account;
      if (signedIn) {
        dests = await commands.publishDestinations();
        dest = dests.find((d) => d.id === info?.settings.destination?.id)?.id ?? dests.find((d) => d.id === s.last_destination)?.id ?? dests[0]?.id ?? "";
      }
    } catch (e) { problem = problemText(e, "connect to Nexxara"); }
  }
  async function set(turnOn: boolean) {
    busy = true; problem = null;
    try {
      const d = dests.find((x) => x.id === dest) ?? info?.settings.destination ?? null;
      // The choice from the answer; the state from the session's own reports, which are newer (its
      // last one can arrive before this answer does).
      const next = await commands.publishLiveSet({ on: turnOn, destination: d });
      info = { ...next, status: live ?? next.status };
      say.note(turnOn ? `Publishing live to ${d?.name ?? "the gallery"}: each frame you pick` : "Live publishing off: what's queued still goes");
      if (turnOn) open = false;
    } catch (e) { problem = problemText(e, turnOn ? "start live publishing" : "stop live publishing"); } finally { busy = false; }
  }

  const shares = $derived.by(() => {
    if (!info) return "";
    const s = info.share;
    const parts = [s.capture_time && "time taken", s.keywords && "keywords", s.captions && "captions", s.quality && "quality", s.faces && "faces"].filter(Boolean);
    const as = { original: "the original (a RAW as its JPEG)", full: "a full-size JPEG with your edits", web: "a 2560 px JPEG with your edits" }[info.send];
    return `Sends ${as}${parts.length ? ` with ${parts.join(", ")}` : ""}. People's names: ${s.names ? "sent" : "not sent"}. (The Publish sheet's choices.)`;
  });
  function words(f: Frame): string {
    switch (f.state) {
      case "waiting": return f.why ?? "waiting";
      case "held": return f.why ?? "held";
      case "queued": return "queued";
      case "sending": return "sending…";
      case "sent": return f.duplicate ? "already there" : "sent";
      case "failed": return `failed: ${f.why ?? "unknown"}`;
    }
  }
  const label = $derived.by(() => {
    if (!on || !st) return "Publish live…";
    if (st.problem) return "Live: stopped";
    const bits = [st.sent && `${st.sent} sent`, st.queued && `${st.queued} queued`, st.failed && `${st.failed} failed`].filter(Boolean);
    return `Live${st.paused ? " (paused)" : ""}: ${bits.length ? bits.join(" · ") : `${st.waiting} waiting for a pick`}`;
  });
  const warn = $derived(!!st && on && (!!st.problem || st.failed > 0));
</script>

<span class="live-pub">
  <button class="btn ghost" class:warn class:on type="button" id="live-publish" aria-expanded={open} data-session={st?.running ? "running" : st?.finishing ? "finishing" : "ended"} onclick={toggle}
    title={st?.problem ?? "Send new frames to a Nexxara gallery as you shoot"}>{#if on && st && !st.problem && !st.paused}<i class="dot" aria-hidden="true"></i>{/if}<span class="num">{label}</span></button>
  {#if open}
    <div class="pop" id="live-panel" role="group" aria-label="Publish live to Nexxara">
      {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
      {#if signedIn === false}
        <p class="meta" id="live-signin">Sign in to Nexxara first: Publish… in a day's toolbar.</p>
      {:else if signedIn}
        <label for="live-dest">Gallery</label>
        <select id="live-dest" bind:value={dest} disabled={on}>
          {#each dests as d (d.id)}<option value={d.id}>{d.subgroup} › {d.name}</option>{/each}
        </select>
        <p class="meta" id="live-which">Only the frames you pick go (P), as you pick them. A reject never goes, and nothing sent is taken back.</p>
        <p class="meta" id="live-shares">{shares}</p>
        <span class="row">
          {#if on}<button class="btn" type="button" id="live-toggle" disabled={busy} onclick={() => set(false)}>Stop publishing live</button>
          {:else}<button class="btn primary" type="button" id="live-toggle" disabled={busy || !dest} onclick={() => set(true)}>Publish live</button>{/if}
          {#if st && st.failed > 0}<button class="btn ghost" type="button" id="live-retry" onclick={() => commands.publishLiveRetry()}>Try failed again</button>{/if}
        </span>
      {:else}
        <p class="meta">Checking your Nexxara sign-in…</p>
      {/if}
      {#if st?.problem}<p class="problem" id="live-problem">{st.problem}</p>{/if}
      {#if st && st.frames.length}
        <ul id="live-frames">
          {#each st.frames as f (f.photo)}<li data-state={f.state} data-name={f.name}><b>{f.name}</b> <span>{words(f)}</span></li>{/each}
        </ul>
      {/if}
    </div>
  {/if}
</span>

<style>
  .live-pub { position: relative; flex: none; justify-self: end; max-width: 100%; }
  .live-pub > .btn { max-width: 100%; }
  .live-pub > .btn .num { overflow: hidden; text-overflow: ellipsis; }
  /* Safelight: live and sent are good news, in --ok (violet is only for the primary action and picks, D7). */
  .btn.on { color: var(--ok); }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--ok); flex: none; animation: live-pulse var(--t-pulse) var(--ease-out) 3; }
  @keyframes live-pulse { 0% { box-shadow: 0 0 0 0 color-mix(in oklch, var(--ok) 55%, transparent); } 70%, 100% { box-shadow: 0 0 0 6px transparent; } }
  .btn.warn { color: var(--danger); }
  .pop { position: absolute; animation: pop-in var(--t-glide) var(--ease-out); bottom: calc(100% + 12px); right: 0; width: min(420px, calc(100vw - 48px)); display: grid; gap: 8px; padding: 12px 14px; border-radius: var(--r3); background: var(--panel); border: 1px solid var(--line); box-shadow: var(--e-float); }
  @keyframes pop-in { from { opacity: 0; transform: translateY(4px); } }
  label { display: block; }
  select { padding: 4px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
  .row { display: flex; gap: 8px; align-items: center; }
  .meta { margin: 0; color: var(--muted); font-size: var(--step--1); }
  .problem { margin: 0; color: var(--danger); }
  ul { margin: 0; padding: 0; list-style: none; max-height: 30vh; overflow: auto; display: grid; gap: 2px; font-size: var(--step--1); }
  li { display: flex; gap: 8px; color: var(--muted); }
  li b { color: var(--fg); font-weight: 600; }
  li[data-state="failed"] span { color: var(--danger); }
  li[data-state="sent"] span { color: var(--ok); }
</style>
