<script lang="ts">
  // Stream DESKUI: the phone library's badge in the window's chrome (the title bar; the sidebar's top
  // on Linux, which keeps its own frame). Off: a quiet phone icon; on this network: a plain badge;
  // reachable from anywhere: "Online", in green, impossible to miss; a problem: in orange. Clicking it
  // (or the shortcut) opens a popover: the mode, the address, the paired phones, one big switch, Pair a
  // phone…, Settings › Phone, and what else talks to the internet in the background right now.
  import { onMount, tick } from "svelte";
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { kbd, plural } from "../lib/format";
  import { commands, events } from "../lib/bindings";
  import type { LivePublishStatus_Serialize as LiveStatus } from "../lib/bindings";
  import { BADGE, MODE, reach } from "../lib/reach.svelte";
  import { announce } from "../lib/announce";
  import Icon from "./Icon.svelte";

  let btn = $state<HTMLButtonElement>();
  let pop = $state<HTMLDivElement>();
  let live = $state<LiveStatus | null>(null);
  const r = $derived(reach.now);
  const st = $derived(r?.state ?? "off");

  onMount(() => {
    reach.start();
    const off = events.publishLive.listen(({ payload }) => { live = payload; });
    const unbind = bind({ "phone-reach": () => { toggle(); } });
    return () => { off.then((f) => f()); unbind(); };
  });

  async function toggle() {
    reach.open = !reach.open;
    if (!reach.open) return;
    reach.refresh();
    commands.publishLiveStatus().then((i) => { live = i.status; }).catch(() => {});
    await tick();
    pop?.querySelector<HTMLElement>("#reach-switch")?.focus();
  }
  function close(focusBack = true) {
    if (!reach.open) return;
    reach.open = false;
    if (focusBack) btn?.focus();
  }
  async function flip() {
    const on = !r?.on;
    const e = await reach.set(on);
    if (e) say.problem(e);
    else announce(on ? "Phone library on" : "Phone library off: nothing is served; paired phones stay paired");
  }
  function settings(pair: boolean) {
    close(false);
    app.settingsOpen = pair ? "phone-pair" : "phone";
  }
  /** Everything else reaching the internet in the background now. */
  const active = $derived.by(() => {
    const out: { id: string; text: string }[] = [];
    if (live?.running) {
      const n = live.queued;
      out.push({ id: "live", text: `Nexxara live publishing${live.destination ? ` to ${live.destination.name}` : ""}: ${live.paused ? "paused" : n ? `${plural(n, "frame")} to send` : "waiting for picks"}${live.problem ? ` (${live.problem})` : ""}` });
    }
    if (app.comp.installing) out.push({ id: "components", text: `Downloading ${app.comp.overall.what || "components"} (${app.comp.overall.pct}%)` });
    return out;
  });
</script>

<svelte:window onkeydowncapture={(e) => { if (e.key === "Escape" && reach.open) { e.preventDefault(); e.stopPropagation(); close(); } }}
  onpointerdown={(e) => { if (reach.open && !(e.target as HTMLElement).closest?.(".reach")) close(false); }} />

<div class="reach" data-state={st}>
  <button type="button" id="reach-badge" class="badge {st}" bind:this={btn} onclick={toggle} aria-expanded={reach.open} aria-haspopup="dialog"
    aria-label={`${BADGE[st].text ? `${BADGE[st].text}: ` : ""}${BADGE[st].long}. Show the phone library (${kbd("phone-reach")})`} title={`${r?.message ?? BADGE[st].long} (${kbd("phone-reach")})`}>
    {#if st === "online"}<Icon name="globe" size={14} />{:else}<Icon name="phone" size={14} />{/if}
    {#if BADGE[st].text}<span>{BADGE[st].text}</span>{/if}
  </button>
  {#if reach.open}
    <div class="pop" id="reach-pop" role="dialog" aria-label="Phone library" bind:this={pop}>
      <header>
        <h2>Phone library</h2>
        <span class="now {st}" id="reach-state">{BADGE[st].long}</span>
      </header>
      <!-- A plain button: its words say what it does ("Turn off"), the knob only shows the state. -->
      <button type="button" id="reach-switch" class="switch" data-on={r?.on ? "true" : "false"} disabled={reach.busy || !r} onclick={flip}>
        <span class="knob" aria-hidden="true"></span>
        <span>{r?.on ? "Turn off" : "Turn on"}</span>
      </button>
      <p class="hint">{r?.on ? "Off stops serving at once, the tunnel included. Paired phones stay paired." : "Paired phones can open the library again once it's on."}</p>
      {#if r}
        <dl>
          <dt>Mode</dt><dd id="reach-mode">{MODE[r.reach]}</dd>
          {#if r.url}<dt>Address</dt><dd class="mono" id="reach-url">{r.url}</dd>{/if}
          <dt>Paired phones</dt><dd id="reach-phones">{r.phones}</dd>
          {#if r.on}<dt>Now</dt><dd id="reach-message" class:bad={st === "problem"}>{r.message}</dd>{/if}
        </dl>
      {/if}
      <div class="row">
        <button type="button" class="btn" id="reach-pair" disabled={!r?.on} onclick={() => settings(true)}>Pair a phone…</button>
        <button type="button" class="btn ghost" id="reach-settings" onclick={() => settings(false)}>Settings › Phone</button>
      </div>
      <section aria-labelledby="reach-active-h">
        <h3 id="reach-active-h">Using the internet now</h3>
        <ul id="reach-active">
          <li>{r?.on ? (st === "online" ? "Phone library: reachable from anywhere" : st === "lan" ? "Phone library: this network only" : `Phone library: ${BADGE[st].text.toLowerCase() || "on"}`) : "Phone library: off"}</li>
          {#each active as a (a.id)}<li data-active={a.id}>{a.text}</li>{/each}
        </ul>
      </section>
    </div>
  {/if}
</div>

<style>
  .reach { position: relative; display: flex; align-items: center; }
  .badge {
    display: inline-flex; align-items: center; gap: 5px; min-height: var(--target); padding: 2px 8px; border-radius: 99px;
    border: 1px solid transparent; background: none; color: var(--muted); font: 600 var(--step--1) var(--font-ui); cursor: default; white-space: nowrap;
  }
  .badge:hover { background: var(--raised); color: var(--fg); }
  .badge.lan, .badge.starting { border-color: var(--control-border); color: var(--fg); }
  .badge.online { border-color: var(--ok); color: var(--ok); background: color-mix(in oklch, var(--ok) 14%, transparent); }
  .badge.online::before { content: ""; width: 7px; height: 7px; border-radius: 50%; background: var(--ok); }
  .badge.problem { border-color: var(--warn); color: var(--warn); }
  .pop {
    position: absolute; top: calc(100% + 6px); right: 0; z-index: 120; width: 320px; padding: 14px; display: grid; gap: 10px;
    background: var(--raised); color: var(--fg); border: 1px solid var(--line); border-radius: var(--r3); box-shadow: 0 12px 32px oklch(0 0 0 / 0.35);
  }
  :global(.sidebar) .pop { left: 0; right: auto; }
  header { display: grid; gap: 2px; }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  h3 { margin: 0 0 4px; font: 600 var(--step--1) var(--font-ui); color: var(--muted); }
  .now { font-size: var(--step--1); color: var(--muted); }
  .now.online { color: var(--ok); }
  .now.problem { color: var(--warn); }
  .switch {
    display: flex; align-items: center; gap: 10px; width: 100%; padding: 10px 12px; border-radius: var(--r2);
    border: 1px solid var(--control-border); background: var(--well); color: var(--fg); font: 600 var(--step-1) var(--font-ui); cursor: default;
  }
  .switch .knob { position: relative; width: 34px; height: 20px; border-radius: 99px; border: 1px solid var(--control-border); background: var(--panel); flex: none; }
  .switch .knob::after { content: ""; position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--muted); transition: transform var(--t-quick) var(--ease-out), background var(--t-quick) var(--ease-out); }
  .switch[data-on="true"] .knob { background: var(--ok); border-color: var(--ok); }
  .switch[data-on="true"] .knob::after { transform: translateX(14px); background: var(--raised); }
  .switch:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .hint { margin: 0; color: var(--muted); font-size: var(--step--1); }
  dl { margin: 0; display: grid; grid-template-columns: auto 1fr; gap: 4px 10px; font-size: var(--step--1); }
  dt { color: var(--muted); }
  dd { margin: 0; overflow-wrap: anywhere; }
  dd.bad { color: var(--warn); }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  ul { margin: 0; padding-left: 16px; font-size: var(--step--1); display: grid; gap: 2px; }
  @media (prefers-reduced-motion: reduce) { .switch .knob::after { transition: none; } }
</style>
