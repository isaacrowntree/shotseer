<script lang="ts">
  // Settings › Phone (stream PHONE, ADR 0025 and its tunnel addendum): the library on a phone, to
  // browse and share. One switch, how the phone reaches it (this network, anywhere through
  // Cloudflare, or Automatic), a QR code to pair, the paired phones with Revoke. Applies at once.
  // Forget this computer… (behind a confirm) takes everything away, here and at Cloudflare.
  import { app } from "../lib/state.svelte";
  import { commands, events } from "../lib/bindings";
  import type { MobileStatus, MobilePairingShown, MobileForgotten, Reach } from "../lib/bindings";
  import { announce } from "../lib/announce";
  import { say } from "../lib/messages.svelte";

  let st = $state<MobileStatus | null>(null);
  let pairing = $state<MobilePairingShown | null>(null);
  let busy = $state(false);
  let now = $state(Date.now());

  const load = () => commands.mobileStatus().then((s) => { st = s; pairing = s.pairing; }).catch(() => {});
  $effect(() => {
    load();
    const off = events.mobileStatus.listen(({ payload }) => { st = payload; });
    const t = setInterval(() => { now = Date.now(); if (pairing && pairing.until_ms < now) pairing = null; }, 1000);
    return () => { off.then((f) => f()); clearInterval(t); };
  });

  async function setOn(on: boolean) {
    busy = true;
    try {
      st = await commands.mobileSetOn(on);
      announce(on ? "Phone library on" : "Phone library off");
    } catch (e) {
      say.fail(on ? "switch the phone library on" : "switch the phone library off", e);
    } finally {
      busy = false;
    }
  }

  const MODES: { value: Reach; label: string; hint: string }[] = [
    { value: "auto", label: "Automatic (recommended)", hint: "Works anywhere, also with WARP or on hotel Wi-Fi, through Cloudflare; this network when Cloudflare can't be reached." },
    { value: "tunnel", label: "Anywhere (Cloudflare Tunnel)", hint: "Only through Cloudflare: the phone needs the internet, the computer too." },
    { value: "lan", label: "On this network", hint: "Only on the same Wi-Fi; pictures never leave it. Not with WARP on, nor where the Wi-Fi keeps devices apart." },
  ];

  async function setReach(reach: Reach) {
    busy = true;
    try {
      st = await commands.mobileSetReach(reach);
      announce(`Phone library: ${MODES.find((m) => m.value === reach)?.label ?? reach}`);
    } catch (e) {
      say.fail("change how phones connect", e);
    } finally {
      busy = false;
    }
  }

  async function pair() {
    try {
      pairing = await commands.mobilePair();
      announce(`Pairing code ${pairing.code}`);
    } catch (e) {
      say.fail("show a pairing code", e);
    }
  }

  async function stopPairing() {
    await commands.mobileStopPairing().catch(() => {});
    pairing = null;
  }

  async function revoke(id: string, name: string) {
    try {
      st = await commands.mobileRevoke(id);
      announce(`${name} revoked`);
    } catch (e) {
      say.fail(`revoke ${name}`, e);
    }
  }

  let forgetting = $state(false);
  let forgotten = $state<MobileForgotten | null>(null);

  function askForget() {
    const phones = st?.devices.length ?? 0;
    app.confirm = {
      title: "Forget this computer?",
      body: "Siftshot removes everything it set up for the phone library, here and at Cloudflare. Use it before you sell or wipe this computer, or to start again from scratch.",
      items: [
        { k: "Switched off", v: ["the server and Cloudflare's connector stop"] },
        { k: "Removed at Cloudflare", v: [st?.tunnel_url ?? "this computer's tunnel", st?.lan_url ?? "its name on this network"] },
        { k: phones === 1 ? "1 phone revoked" : `${phones} phones revoked`, v: phones ? st!.devices.map((d) => d.name) : ["none paired"] },
        { k: "Deleted here", v: ["the tunnel token and signing key (keychain)", "the certificate and Let's Encrypt account"] },
      ],
      note: "Next time you switch it on, it gets a new address and every phone pairs again. If Cloudflare can't be reached now, Siftshot finishes that part later by itself.",
      go: "Forget", focusGo: false,
      onGo: forget,
    };
  }

  async function forget() {
    forgetting = true;
    pairing = null;
    try {
      forgotten = await commands.mobileForget();
      await load();
      announce(forgotten.cloudflare === "pending" ? "Computer forgotten; the Cloudflare part finishes later" : "Computer forgotten");
    } catch (e) {
      say.fail("forget this computer", e);
    } finally {
      forgetting = false;
    }
  }

  const rt = $derived(st?.runtime ?? null);
  // Stream DESKUI: "Pair a phone…" in the window's phone badge opens Settings here and shows a code
  // as soon as the address is ready.
  let pairAsked = false;
  $effect(() => {
    if (app.settingsOpen === "phone-pair" && !pairAsked && st?.on && rt?.step === "ready" && !pairing) { pairAsked = true; pair(); }
  });
  const left = $derived(pairing ? Math.max(0, Math.round((pairing.until_ms - now) / 1000)) : 0);
  const when = (ms?: number | null) => (ms ? new Date(ms).toLocaleString() : "never");
</script>

<div class="phone">
  <div class="sgroup">
  <div class="srow">
    <div class="stext"><label for="set-phone-on">Browse and share this library from a phone</label>
      <span class="hint">Open it on the phone, then share pictures and clips straight to Instagram Stories, Posts and Reels, WhatsApp, AirDrop or Photos. Only phones you pair can see it.</span></div>
    <span class="switch"><input type="checkbox" id="set-phone-on" checked={st?.on ?? false} disabled={busy || !st} onchange={(e) => setOn((e.target as HTMLInputElement).checked)} /></span>
  </div>
  {#if st}
    <div class="srow stack modes" role="radiogroup" aria-labelledby="set-phone-reach-label">
      <span class="legend" id="set-phone-reach-label">How the phone reaches it</span>
      {#each MODES as m (m.value)}
        <label class="mode"><input type="radio" name="phone-reach" id={`set-phone-reach-${m.value}`} value={m.value} checked={st.reach === m.value} disabled={busy} onchange={() => setReach(m.value)} />
          <span>{m.label}<span class="hint block">{m.hint}</span></span></label>
      {/each}
    </div>
  {/if}
  </div>
  {#if st?.on}
  <div class="sgroup pad live">
    <p class="state" class:bad={rt?.step === "problem" || rt?.step === "name-taken" || rt?.dns_ok === false} id="phone-state">
      {rt?.message ?? "Starting…"}
    </p>
    {#if st.url}<span class="hint mono" id="phone-url">{st.url}</span>{/if}
    {#if rt?.tunnel && rt.tunnel.message && st.reach === "auto"}<span class="hint" class:warn={!rt.tunnel.up}>Anywhere: {rt.tunnel.up ? "connected through Cloudflare" : rt.tunnel.message}</span>{/if}
    {#if st.staging}<span class="hint">Using Let's Encrypt's staging server: phones won't trust this certificate.</span>{/if}
    {#if pairing}
      <div class="pair">
        <figure role="img" aria-label="QR code to pair a phone">{@html pairing.qr_svg}</figure>
        <div>
          <p>Scan with the phone's camera and open the link. Or open <span class="mono">{pairing.url.split("#")[0]}</span> and type:</p>
          <p class="code mono" id="phone-code">{pairing.code}</p>
          <p class="hint">Works once, for {Math.floor(left / 60)}:{String(left % 60).padStart(2, "0")} more.</p>
          <p class="hint">Then, in Safari, Share › Add to Home Screen. If the app on the home screen asks again, pair it with a new code.</p>
          <button class="btn" type="button" onclick={stopPairing}>Done</button>
        </div>
      </div>
    {:else}
      <div class="row"><button class="btn" type="button" id="phone-pair" onclick={pair} disabled={rt?.step !== "ready"}>Pair a phone…</button>
        {#if rt?.step !== "ready"}<span class="hint">Ready once the address is set up.</span>{/if}</div>
    {/if}
  </div>
  {/if}
  {#if st?.devices.length}
    <h3 class="gtitle">Paired phones</h3>
    <ul class="sgroup" aria-label="Paired phones">
      {#each st.devices as d (d.id)}
        <li class="srow"><span class="stext"><span class="label">{d.name}</span><span class="hint">paired {when(d.paired_ms)}, last seen {when(d.last_ms)}</span></span>
          <button class="btn small" type="button" onclick={() => revoke(d.id, d.name)} aria-label={`Revoke ${d.name}`}>Revoke</button></li>
      {/each}
    </ul>
  {/if}
  {#if st}
    <div class="sgroup forget">
      {#if forgotten}
        <div class="srow stack done" id="phone-forgotten">
          <p>Forgot this computer{forgotten.old_id ? ` (${forgotten.old_id})` : ""}.</p>
          <ul>
            {#if forgotten.was_on}<li>Switched the phone library off.</li>{/if}
            <li class:warn={forgotten.cloudflare === "pending"}>{forgotten.cloudflare_message}</li>
            {#if forgotten.phones_revoked.length}<li>Revoked {forgotten.phones_revoked.map((d) => d.name).join(", ")}.</li>{/if}
            {#if forgotten.keychain_removed.length || forgotten.files_removed.length}<li>Deleted the keychain entries, certificate and Let's Encrypt account.</li>{/if}
            <li>Next time it's switched on, it gets a new address.</li>
          </ul>
        </div>
      {/if}
      {#each st.forget_pending as p (p.id)}
        <p class="srow hint warn">Forgot {p.id} here; removing its tunnel and names at Cloudflare is still to do (tried {p.tries} {p.tries === 1 ? "time" : "times"}: {p.last_error}). Siftshot tries again by itself.</p>
      {/each}
      <div class="srow">
        <div class="stext"><span class="label">Forget this computer</span>
          <span class="hint">Removes this computer's address, tunnel and paired phones, here and at Cloudflare. Switching off keeps them, so it comes back at once at the same address; after 30 days off, Cloudflare's part is removed by itself.</span></div>
        <button class="btn" type="button" id="phone-forget" onclick={askForget} disabled={busy || forgetting}>{forgetting ? "Forgetting…" : "Forget this computer…"}</button>
      </div>
    </div>
  {/if}
</div>

<style>
  .phone { display: grid; gap: 14px; }
  .live { gap: 8px; }
  .gtitle { margin: 4px 0 -4px; padding: 0 4px; font: 600 var(--step-0) var(--font-display); color: var(--muted); }
  .state { margin: 0; color: var(--ok); }
  .state.bad { color: var(--warn); }
  .pair { display: grid; grid-template-columns: auto 1fr; gap: 16px; align-items: start; padding: 12px; background: var(--panel); border-radius: var(--r2); }
  figure { margin: 0; width: 180px; height: 180px; background: oklch(1 0 0); border-radius: var(--r2); padding: 6px; }
  figure :global(svg) { width: 100%; height: 100%; display: block; }
  .pair p { margin: 0 0 6px; }
  .code { font-size: var(--step-3); letter-spacing: 0.06em; }
  .row { display: grid; gap: 5px; justify-items: start; }
  .modes { gap: 8px; }
  .modes .legend { color: var(--fg); }
  .mode { display: flex; gap: 8px; align-items: start; }
  .mode input { margin-top: 3px; }
  .hint.block { display: block; }
  .hint.warn { color: var(--warn); }
  .done p { margin: 0 0 4px; font-weight: 600; }
  .done ul { margin: 0; padding-left: 18px; display: grid; gap: 2px; }
  .done .warn { color: var(--warn); }
  @media (max-width: 560px) { .pair { grid-template-columns: 1fr; } }
</style>
