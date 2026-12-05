<script lang="ts">
  // Settings › tethering (stream C2): where shots come from (FTP, USB or a phone running Shutterdrop),
  // the camera's values, editable and applied to the running receiver on Save (no restart), every
  // address this computer can be reached on, short steps per brand (D9), and the camera's connection
  // test answered live from the receiver's status; for phones, the pairing code and the paired phones.
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { commands, events } from "../lib/bindings";
  import type { TetherStatus_Serialize as TetherStatus, PhoneInfo, UsbStatus } from "../lib/bindings";
  import type { Settings, TetherInfo } from "../lib/types";
  type TetherSettings = Settings["tether"];

  let { value, info, saved, usb }: { value: TetherSettings; info: TetherInfo | null; saved: TetherSettings; usb: UsbStatus | null } = $props();

  // The status as the receiver reports it, live while the sheet is open.
  let live = $state<TetherStatus | null>(null);
  // `info` is fetched as the sheet opens, so it is newer than the last `tetherInfo` the app holds.
  const st = $derived(live ?? info?.status ?? app.tether?.status ?? null);
  // Phones: paired phones and the code, refreshed as the receiver reports (a phone pairs, pings, sends).
  let phoneLive = $state<PhoneInfo | null>(null);
  const phone = $derived(phoneLive ?? info?.phone ?? null);
  const refreshPhone = () => commands.tetherInfo().then((t) => { if (t.phone) phoneLive = t.phone; }).catch(() => {});
  $effect(() => {
    const off = events.tetherStatus.listen(({ payload }) => {
      live = payload;
      if (payload.source === "phone") refreshPhone();
    });
    return () => { off.then((f) => f()); };
  });
  let now = $state(Date.now());
  $effect(() => { const i = setInterval(() => (now = Date.now()), 1000); return () => clearInterval(i); });

  // Ticked for the first time: make the password now, so it can be typed into the camera before Save.
  $effect(() => {
    if (value.enabled && !value.password) commands.tetherNewPassword().then((p) => { if (!value.password) value.password = p; }).catch(() => {});
  });
  const dirty = $derived(value.port !== saved.port || value.user !== saved.user || value.password !== saved.password || value.enabled !== saved.enabled
    || value.source !== saved.source || value.phone_port !== saved.phone_port);
  const phoneOn = $derived(saved.enabled && saved.source === "phone");
  // The port the camera should use: what's listened on now, unless a new one was typed.
  const port = $derived(value.port !== saved.port || !info ? value.port : info.port);

  type Brand = "sony" | "nikon" | "canon" | "fujifilm" | "other";
  let brand = $state<Brand>("sony");
  const BRANDS: Record<Brand, { name: string; join: string; where: string; secure: string; send: string }> = {
    sony: { name: "Sony", join: "MENU → Network → Wi-Fi → Access Point Set. (or plug in a LAN cable)",
      where: "MENU → Network → Transfer/Remote → FTP Transfer Func. → Server Setting", secure: "Secure Protocol Off, Passive Mode On",
      send: "FTP Function On, then Auto FTP Transfer On" },
    nikon: { name: "Nikon (Z9, Z8, Z6III, Zf, Z5II)", join: "Network menu → Connect to FTP server → Network settings → Create profile: the wizard joins Wi-Fi or Ethernet",
      where: "the same profile's FTP server settings", secure: "Server type FTP (not SFTP or FTPS), PASV mode On",
      send: "Auto send On" },
    canon: { name: "Canon (R1, R3, R5, R5 II, R6 II)", join: "MENU → Network → Network settings → Connection settings: add a Wi-Fi or wired LAN connection",
      where: "Connection settings → FTP transfer (the wizard asks for the server)", secure: "FTP mode (not FTPS or SFTP), Passive mode Enable",
      send: "FTP transfer settings → Auto transfer Enable" },
    fujifilm: { name: "Fujifilm (X-H2/X-H2S with FT-XH)", join: "Network/USB setting → Network setting: join Wi-Fi or plug in a LAN cable",
      where: "Network/USB setting → FTP transfer setting → Server setting", secure: "Passive mode On (FTPS off)",
      send: "Auto image transfer order On" },
    other: { name: "Another camera", join: "the camera's network or Wi-Fi settings",
      where: "its FTP (server) transfer settings", secure: "plain FTP (secure protocol, FTPS and SFTP off), passive mode on",
      send: "automatic transfer on" },
  };
  const b = $derived(BRANDS[brand]);

  const KIND = { network: "", sharing: "Internet Sharing (or a virtual machine)", "direct-cable": "direct cable: give the camera a fixed address like 169.254.1.10" } as const;

  async function newPassword() { value.password = await commands.tetherNewPassword(); }
  async function copy() {
    try { await navigator.clipboard.writeText(value.password); say.note("Password copied"); } catch (e) { say.fail("copy the password", e); }
  }
  async function unlock() { try { await commands.tetherUnlock(); } catch (e) { say.fail("unlock the camera's login", e); } }

  // Phones.
  async function pair() { try { await commands.tetherPhonePair(); await refreshPhone(); } catch (e) { say.fail("show a pairing code", e); } }
  async function stopPairing() { try { await commands.tetherPhoneStopPairing(); await refreshPhone(); } catch (e) { say.fail("stop pairing", e); } }
  async function forget(id: string, name: string) {
    try { await commands.tetherPhoneForget(id); say.note(`Forgot ${name}: it pairs again with a new code`); await refreshPhone(); } catch (e) { say.fail(`forget ${name}`, e); }
  }
  const pairing = $derived(phone?.pairing && phone.pairing.until_ms > now ? phone.pairing : null);
  const spaced = (c: string) => (c.length === 6 ? `${c.slice(0, 3)} ${c.slice(3)}` : c);
  function ago(ms: number | null | undefined): string {
    if (ms == null) return "no shot yet";
    const s = Math.max(0, Math.round((now - ms) / 1000));
    return `last shot ${s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : `${Math.floor(s / 86400)} days`} ago`;
  }

  // The camera's connection test, answered by the receiver (J7-03, J7-08).
  const test = $derived.by((): [string, string] => {
    if (!st || !saved.enabled) return ["off", "Save, then run the camera's connection test: the answer shows here."];
    const s = st.state;
    switch (s.state) {
      case "off": return ["off", "Save, then run the camera's connection test: the answer shows here."];
      case "paused": return ["paused", "Paused from the tether bar: cameras are turned away until you resume."];
      case "waiting": return ["waiting", "Waiting for the camera to log in… Run its connection test now."];
      case "trying": return ["trying", `The camera at ${s.address} is logging in…`];
      case "connected": return ["connected", `The camera logged in (${s.via.join(", ")}). Take a test shot.`];
      case "usb-no-shot-yet": return ["usb-no-shot-yet", `${s.cameras.join(", ")} on USB: take a test shot. If nothing arrives, use FTP.`];
      case "login-refused": return ["login-refused", s.user != null ? `Unknown user "${s.user}" from ${s.address}: Shotseer expects "${saved.user}".` : `Wrong password from ${s.address}.`];
      case "locked": return ["locked", `Too many wrong passwords from ${s.address}: turned away for a few minutes.`];
      case "gave-up": return ["gave-up", `The camera at ${s.address} connected but gave up before logging in: turn its secure protocol (FTPS, SFTP) off.`];
      case "out-of-reach": return ["out-of-reach", `A shot from ${s.address} stopped mid-transfer: the camera sends it again when back in range.`];
      case "failed": return ["failed", `Not receiving: ${s.reason}`];
      case "pairing": return ["pairing", `Pairing code ${s.code} shown: enter it in Shutterdrop.`];
      case "unpaired": return ["unpaired", `A phone at ${s.address} isn't paired here.`];
      case "code-burned": return ["code-burned", `Too many wrong codes from ${s.address}: show a new one.`];
    }
  });
</script>

<fieldset class="sources" id="set-tether-source">
  <legend>From</legend>
  <label><input type="radio" name="tether-source" id="set-tether-source-ftp" value="ftp" bind:group={value.source} />Camera over FTP (Wi-Fi or LAN)</label>
  <label><input type="radio" name="tether-source" id="set-tether-source-usb" value="usb" bind:group={value.source} />Camera on USB</label>
  <label><input type="radio" name="tether-source" id="set-tether-source-phone" value="phone" bind:group={value.source} />Phone (Shutterdrop)</label>
</fieldset>
{#if value.source === "ftp"}
<div class="tether" id="set-tether-section">
  <div class="row"><label for="set-tether-brand">Camera</label>
    <select id="set-tether-brand" bind:value={brand}>
      {#each Object.entries(BRANDS) as [k, v] (k)}<option value={k}>{v.name}</option>{/each}
    </select></div>
  <ol class="steps">
    <li>Put the camera on the same network as this computer: {b.join}.</li>
    <li>On the camera, {b.where}:
      <dl class="values">
        <dt>Host</dt>
        <dd><ul class="addrs" id="set-tether-addresses">
          {#each info?.addresses ?? [] as a, i (a.ip + a.adapter)}
            <li class:best={i === 0} data-ip={a.ip}><b class="mono">{a.ip}</b> <span class="hint">{a.adapter}{KIND[a.kind] ? ` · ${KIND[a.kind]}` : ""}</span>{#if info?.camera_used === a.ip} <span class="used" title="The camera last connected to this address">the camera's last</span>{/if}</li>
          {:else}<li class="hint">No network: join Wi-Fi or plug in Ethernet.</li>{/each}
        </ul></dd>
        <dt><label for="set-tether-port">Port</label></dt>
        <dd><input id="set-tether-port" class="mono" type="number" min="1" max="65535" bind:value={value.port} />{#if port !== value.port}<span class="hint"> listening on <b class="mono">{port}</b></span>{/if}</dd>
        <dt><label for="set-tether-user">User</label></dt>
        <dd><input id="set-tether-user" class="mono" autocomplete="off" spellcheck="false" bind:value={value.user} /></dd>
        <dt><label for="set-tether-password">Password</label></dt>
        <dd><input id="set-tether-password" class="mono big" autocomplete="off" spellcheck="false" bind:value={value.password} />
          <button class="btn small" type="button" id="set-tether-new" onclick={newPassword}>New</button>
          <button class="btn small" type="button" onclick={copy} title="For tools like Nikon's Wireless Transmitter Utility">Copy</button></dd>
      </dl>
      {b.secure}. Then {b.send}.</li>
    <li>{dirty ? "Save, then run" : "Run"} the camera's connection test:
      <span class="test" id="tether-test" data-state={test[0]} role="status">{test[1]}</span>
      {#if test[0] === "locked"}<button class="btn small" type="button" id="set-tether-unlock" onclick={unlock}>Let the camera try again</button>{/if}</li>
  </ol>
  <span class="hint">Changes to the port, user or password apply when you Save; no restart. In Lightroom Classic, new shots appear after Library › Synchronize Folder on the day.</span>
</div>
{:else if value.source === "usb"}
<div class="tether" id="set-usb-section">
  <span class="hint">Shotseer keeps each camera plugged in open (never an iPhone or iPad), so Lightroom's or Capture One's tethering and Photos can't use it while USB is chosen.</span>
  <span class="hint" id="set-usb-status">
    {#if usb?.cameras.length}<b>{usb.cameras.map((c) => c.name).join(", ")} connected over USB</b>{#each usb.cameras as c, i (i)}{#if c.error}<br />{c.name}: {c.error}{/if}{/each}
    {:else if usb && !usb.available}<b>Not receiving over USB: {usb.error}</b>
    {:else}No camera on USB yet.{#if usb?.error} ({usb.error}){/if}{/if}</span>
  <span class="hint">Nikon Z: Network menu → USB data connection → MTP/PTP; plug in and shoot (the first shots can take up to a minute on a Mac).
    Sony, Canon and Fujifilm bodies may send new shots over USB only to their own tethering software (Sony PC Remote, Canon EOS Utility, Fujifilm USB tether shooting):
    if nothing arrives, choose FTP.</span>
</div>
{:else}
<div class="tether" id="set-phone-section">
  <ol class="steps">
    <li>Install Shutterdrop on the phone (iPhone or Android) and join the same Wi-Fi as this computer.</li>
    <li>{phoneOn ? "" : "Save, then: "}in Shutterdrop, tap <b>{phone?.name ?? "this computer"}</b> and type the code:
      {#if pairing}
        <span class="pairing" role="status"><b class="code mono" id="set-phone-code" data-code={pairing.code}>{spaced(pairing.code)}</b>
          <span class="hint">works once, for {Math.max(1, Math.ceil((pairing.until_ms - now) / 60000))} min{pairing.wrong ? ` · ${pairing.wrong} wrong ${pairing.wrong === 1 ? "try" : "tries"}` : ""}</span></span>
        <button class="btn small" type="button" id="set-phone-stop" onclick={stopPairing}>Stop pairing</button>
      {:else}
        <button class="btn small" type="button" id="set-phone-pair" onclick={pair}>Show a pairing code</button>
      {/if}</li>
    <li>Tap the preview to shoot: each shot is filed here a moment later, and called on arrival.</li>
  </ol>
  <div class="row"><span class="label" id="set-phone-list-label">Paired phones</span>
    <ul class="phones" id="set-phone-list" aria-labelledby="set-phone-list-label">
      {#each phone?.phones ?? [] as p (p.id)}
        <li data-id={p.id}><b>{p.name}</b> <span class="hint">{phone?.online.includes(p.name) ? "connected · " : ""}{ago(p.last_ms)}</span>
          <button class="btn small ghost" type="button" onclick={() => forget(p.id, p.name)} aria-label={`Forget ${p.name}`}>Forget</button></li>
      {:else}<li class="hint">None yet.</li>{/each}
    </ul></div>
  <dl class="values">
    <dt><label for="set-phone-port">Port</label></dt>
    <dd><input id="set-phone-port" class="mono" type="number" min="0" max="65535" bind:value={value.phone_port} />
      {#if phone && phone.port !== value.phone_port}<span class="hint"> listening on <b class="mono">{phone.port}</b></span>{/if}</dd>
  </dl>
  <span class="hint">Phones find this computer over Bonjour; each phone gets its own key when it pairs, and Forget stops it at once. Shots travel unencrypted on your Wi-Fi, as with a camera's FTP transfer.</span>
</div>
{/if}

<style>
  .tether { display: grid; gap: 10px; padding: 12px 14px; background: var(--panel); border-radius: var(--r2); }
  .sources { display: flex; flex-wrap: wrap; gap: 6px 16px; margin: 0; padding: 0; border: 0; }
  .sources legend { color: var(--muted); font-size: var(--step--1); padding: 0; margin-bottom: 4px; }
  .sources label { display: inline-flex; align-items: center; gap: 6px; }
  .pairing { display: inline-flex; align-items: baseline; gap: 8px; }
  .code { font-size: var(--step-2); letter-spacing: 0.08em; color: var(--fg); }
  .phones { list-style: none; margin: 0; padding: 0; display: grid; gap: 4px; }
  .phones li { display: flex; align-items: baseline; gap: 8px; flex-wrap: wrap; }
  .label { color: var(--muted); font-size: var(--step--1); }
  .row { display: grid; gap: 5px; }
  .row label { color: var(--muted); font-size: var(--step--1); }
  .steps { margin: 0; padding-left: 20px; display: grid; gap: 8px; }
  .values { display: grid; grid-template-columns: auto 1fr; gap: 6px 12px; align-items: baseline; margin: 6px 0; }
  .values dt { color: var(--muted); font-size: var(--step--1); }
  .values dd { margin: 0; display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px; }
  .values input { max-width: 16ch; min-height: var(--target); padding: 4px 8px; border: 1px solid var(--control-border); border-radius: var(--r2); background: var(--well); color: var(--fg); }
  .values input.big { font-size: var(--step-1); letter-spacing: 0.04em; }
  .addrs { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
  .addrs .best b { font-size: var(--step-1); }
  .used { color: var(--accent-text); font-size: var(--step--1); }
  .test { display: block; margin-top: 4px; font-weight: 600; color: var(--muted); }
  .test[data-state="connected"] { color: var(--accent-text); }
  .test[data-state="login-refused"], .test[data-state="locked"], .test[data-state="gave-up"], .test[data-state="failed"] { color: var(--danger); }
</style>
