<script lang="ts">
  // Settings › tethering (stream C2): the camera's values, editable and applied to the running
  // receiver on Save (no restart), every address this computer can be reached on, short steps per
  // brand (D9), and the camera's connection test answered live from the receiver's status.
  import { app } from "../lib/state.svelte";
  import { commands, events } from "../lib/bindings";
  import type { TetherStatus_Serialize as TetherStatus } from "../lib/bindings";
  import type { Settings, TetherInfo } from "../lib/types";
  type TetherSettings = Settings["tether"];

  let { value, info, saved }: { value: TetherSettings; info: TetherInfo | null; saved: TetherSettings } = $props();

  // The status as the receiver reports it, live while the sheet is open.
  let live = $state<TetherStatus | null>(null);
  // `info` is fetched as the sheet opens, so it is newer than the last `tetherInfo` the app holds.
  const st = $derived(live ?? info?.status ?? app.tether?.status ?? null);
  $effect(() => {
    const off = events.tetherStatus.listen(({ payload }) => (live = payload));
    return () => { off.then((f) => f()); };
  });

  // Ticked for the first time: make the password now, so it can be typed into the camera before Save.
  $effect(() => {
    if (value.enabled && !value.password) commands.tetherNewPassword().then((p) => { if (!value.password) value.password = p; }).catch(() => {});
  });
  const dirty = $derived(value.port !== saved.port || value.user !== saved.user || value.password !== saved.password || value.enabled !== saved.enabled);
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
    try { await navigator.clipboard.writeText(value.password); app.showToast("Password copied"); } catch (e) { app.showToast(String(e), true); }
  }
  async function unlock() { try { await commands.tetherUnlock(); } catch (e) { app.showToast(String(e), true); } }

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
      case "login-refused": return ["login-refused", s.user != null ? `Unknown user "${s.user}" from ${s.address}: Siftshot expects "${saved.user}".` : `Wrong password from ${s.address}.`];
      case "locked": return ["locked", `Too many wrong passwords from ${s.address}: turned away for a few minutes.`];
      case "gave-up": return ["gave-up", `The camera at ${s.address} connected but gave up before logging in: turn its secure protocol (FTPS, SFTP) off.`];
      case "out-of-reach": return ["out-of-reach", `A shot from ${s.address} stopped mid-transfer: the camera sends it again when back in range.`];
      case "failed": return ["failed", `Not receiving: ${s.reason}`];
    }
  });
</script>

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

<style>
  .tether { display: grid; gap: 8px; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--r3); }
  .row { display: grid; gap: 5px; }
  .row label { color: var(--muted); font-size: var(--step--1); }
  .steps { margin: 0; padding-left: 20px; display: grid; gap: 8px; }
  .values { display: grid; grid-template-columns: auto 1fr; gap: 6px 12px; align-items: baseline; margin: 6px 0; }
  .values dt { color: var(--muted); font-size: var(--step--1); }
  .values dd { margin: 0; display: flex; flex-wrap: wrap; align-items: baseline; gap: 6px; }
  .values input { max-width: 16ch; }
  .values input.big { font-size: var(--step-1); letter-spacing: 0.04em; }
  .addrs { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
  .addrs .best b { font-size: var(--step-1); }
  .used { color: var(--accent-text); font-size: var(--step--1); }
  .test { display: block; margin-top: 4px; font-weight: 600; color: var(--muted); }
  .test[data-state="connected"] { color: var(--accent-text); }
  .test[data-state="login-refused"], .test[data-state="locked"], .test[data-state="gave-up"], .test[data-state="failed"] { color: var(--danger); }
</style>
