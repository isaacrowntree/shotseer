<script lang="ts">
  import { app } from "../lib/state.svelte";
  import { clone, fmtBytes, platform } from "../lib/format";
  import StreamPreset from "./StreamPreset.svelte";
  import PeopleSetup from "./PeopleSetup.svelte"; // stream PEOPLE
  import TetherSetup from "./TetherSetup.svelte"; // stream C2
  import CullingProfile from "./CullingProfile.svelte"; // stream E (E-A5)
  import WatermarkSettings from "./WatermarkSettings.svelte"; // stream WATERMARK
  import PhoneLibrary from "./PhoneLibrary.svelte"; // stream PHONE
  import { people } from "../lib/people.svelte";
  import type { Settings, TetherInfo } from "../lib/types";
  import { commands } from "../lib/bindings";

  const first = $derived(app.settingsOpen === "first");
  let work = $state<Settings>(clone(app.settingsOpen === "first" ? app.info!.defaults : app.settings!));
  let autostart = $state(app.info!.autostart);
  let dlg: HTMLDialogElement;
  $effect(() => { dlg.showModal(); });
  // Opened from the tether bar: straight to the camera's values (J7-05).
  // Stream DESKUI: from the phone badge's popover, straight to Settings › Phone.
  $effect(() => { if (app.settingsOpen === "phone" || app.settingsOpen === "phone-pair") queueMicrotask(() => { const p = document.querySelector<HTMLElement>("#set-phone"); p?.scrollIntoView({ block: "start" }); if (app.settingsOpen === "phone") document.querySelector<HTMLElement>("#set-phone-on")?.focus(); }); });
  $effect(() => { if (app.settingsOpen === "tether") queueMicrotask(() => { const q = (a: string, b: string) => document.querySelector<HTMLElement>(a) ?? document.querySelector<HTMLElement>(b); q("#set-tether-section", "#set-tether")?.scrollIntoView({ block: "start" }); q("#set-tether-password", "#set-tether")?.focus(); }); });
  let tether = $state<TetherInfo | null>(null);
  const usb = $derived(app.tether?.usb ?? tether?.usb ?? null);
  const refreshTether = () => commands.tetherInfo().then((t) => (tether = t)).catch(() => {});
  $effect(() => { refreshTether(); });
  let lrCatalogs = $state<string[]>([]);
  let storage = $state<Awaited<ReturnType<typeof commands.storageReport>> | null>(null);
  let storageBusy = $state(false);
  async function checkStorage() { storageBusy = true; try { storage = await commands.storageReport(); } finally { storageBusy = false; } }
  async function clearCache(id: string) {
    try { const n = await commands.clearCache(id); app.showToast(`Cleared ${fmtBytes(n)}.`); storage = await commands.storageReport(); } catch (e) { app.showToast(String(e), true); }
  }
  $effect(() => { commands.lightroomCatalogs().then((c) => (lrCatalogs = c)).catch(() => {}); });
  async function save(e: SubmitEvent) {
    e.preventDefault();
    const v = (e.submitter as HTMLButtonElement | null)?.value;
    if (v === "save") {
      try { await app.saveSettings($state.snapshot(work) as Settings, autostart); } catch (err) { app.showToast(String(err), true); return; }
      if (work.tether.enabled) await refreshTether();
      people.refresh(); // stream PEOPLE
    }
    dlg.close();
    const wasFirst = first;
    app.settingsOpen = false;
    if (wasFirst && app.info?.needs_components) app.comp.show();
  }
</script>

<dialog id="settings" class="sheet" bind:this={dlg} oncancel={(e) => { if (first) e.preventDefault(); else app.settingsOpen = false; }}>
  <form method="dialog" onsubmit={save}>
    <header>
      <h1>{first ? "Set up Siftshot" : "Settings"}</h1>
      <p>{first ? "Siftshot waits in the tray for a camera card and files every shot by the day it was taken. These defaults are filled in. Change anything you like; you can also adjust them on each import." : "Your default preset. Each import starts from these, and you can change them there too."}</p>
    </header>
    <div class="body">
      <div class="cols">
        <StreamPreset stream="photos" preset={work.photos} changed={() => {}} idPrefix="set" />
        <StreamPreset stream="videos" preset={work.videos} changed={() => {}} idPrefix="set" />
      </div>
      <section class="general">
        <h2>General</h2>
        <div class="row"><label for="set-hour">A shooting day starts at</label>
          <select id="set-hour" bind:value={work.day_starts_at_hour}>
            {#each Array.from({ length: 9 }, (_, i) => i) as i (i)}<option value={i}>{i === 0 ? "Midnight" : `${i}:00 am`}</option>{/each}
          </select>
          <span class="hint">Shots before this time go in the previous day's folder, so a late night stays together.</span></div>
        <!-- stream H: thumbnail cache cap -->
        <div class="row"><label for="set-thumbs">Thumbnails may use up to</label>
          <select id="set-thumbs" bind:value={work.thumb_cache_mb}>
            {#each [512, 1024, 2048, 5120, 10240, 20480] as mb (mb)}<option value={mb}>{mb < 1024 ? `${mb} MB` : `${mb / 1024} GB`}</option>{/each}
          </select>
          <span class="hint">of disk space. The least recently viewed go first; they're made again when needed.</span></div>
        <!-- stream DUST2 (named hunk): where exports go when the Export sheet isn't given a folder. -->
        <div class="row"><label for="set-exports">Exports go to</label>
          <input type="text" id="set-exports" class="path" placeholder="Exports, beside the library" value={work.exports ?? ""}
            onchange={(e) => { const v = e.currentTarget.value.trim(); work.exports = v || null; }} />
          <button class="btn" type="button" id="set-exports-pick" onclick={async () => { const f = await commands.pickFolder("Exports go to…", work.exports ?? null); if (f) work.exports = f; }}>Choose…</button>
          {#if work.exports}<button class="btn" type="button" id="set-exports-default" onclick={() => (work.exports = null)}>Beside the library</button>{/if}
          <span class="hint">Each export goes in a folder by year and day here, unless you choose another folder in the Export sheet.</span></div>
        <!-- stream RAWDEV (ADR 0023): exports, Publish and Edit start from the raw's sensor data. -->
        <label class="check"><input type="checkbox" id="set-raw-develop" bind:checked={work.develop_from_raw} />Develop raw photos from their sensor data</label>
        <span class="hint">Exports, Publish and the Edit view start from the raw itself, matched to the camera's colours, without the camera's sharpening and JPEG compression (smoother skin when you brighten). Off: they start from the JPEG the camera put in the raw. Thumbnails always use the camera's picture.</span>
        <label class="check"><input type="checkbox" id="set-confirm" bind:checked={work.confirm} />Ask before importing</label>
        <label class="check"><input type="checkbox" id="set-verify" bind:checked={work.verify} />Verify every copy (re-read and compare checksums)</label>
        <label class="check"><input type="checkbox" id="set-eject" bind:checked={work.eject} />Eject the card after a clean import</label>
        <!-- Lightroom Classic (stream SAFE-DATA, named hunk: J6-06, J6-07, J10-02) -->
        <h2 id="set-lr">Lightroom Classic</h2>
        <div class="row"><label for="set-lr-cat">Catalog</label>
          <select id="set-lr-cat" value={work.lightroom_none ? "none" : (work.lightroom ?? "")} onchange={(e) => { const v = (e.currentTarget as HTMLSelectElement).value; work.lightroom_none = v === "none"; work.lightroom = v && v !== "none" ? v : null; }}>
            <option value="">{lrCatalogs.length === 1 ? `Found: ${lrCatalogs[0]}` : "The one on this computer, if there's only one"}</option>
            {#each lrCatalogs as c (c)}<option value={c}>{c}</option>{/each}
            {#if work.lightroom && !lrCatalogs.includes(work.lightroom)}<option value={work.lightroom}>{work.lightroom}</option>{/if}
            <option value="none">None: don't update Lightroom</option>
          </select>
          <button class="btn" type="button" id="set-lr-pick" onclick={async () => { const c = await commands.pickCatalog(); if (c) { work.lightroom = c; work.lightroom_none = false; } }}>Choose…</button>
          <span class="hint">When Siftshot renames a day or segment or tidies folders, this catalog is updated so Lightroom keeps finding every photo (quit Lightroom first; the catalog is backed up each time).</span></div>
        <label class="check"><input type="checkbox" id="set-xmp" bind:checked={work.xmp.sidecars} />Save picks, stars, labels, keywords, captions and edits beside each RAW (.xmp sidecar)</label>
        <span class="hint">Lightroom reads them when it imports. For photos it already has, first use Metadata › Save Metadata to Files in Lightroom, then Read Metadata from Files (Lightroom Classic 13.2+ for flags). JPEG and HEIC photos have no sidecar: their marks stay in Siftshot.</span>
        <div class="row"><label for="set-xmp-incat">Photos Lightroom already has</label>
          <select id="set-xmp-incat" bind:value={work.xmp.in_catalog} disabled={!work.xmp.sidecars}>
            <option value="ask">Ask before creating their sidecar</option>
            <option value="write">Create their sidecar too</option>
            <option value="new">Only new photos get a sidecar</option>
          </select></div>
        <label class="check"><input type="checkbox" id="set-xmp-tags" bind:checked={work.xmp.ai_tags} disabled={!work.xmp.sidecars} />Include AI tags as Lightroom keywords (under "siftshot")</label>
        <span class="hint">Suggestions from the local AI, kept under the keyword "siftshot" so you can filter or delete them in Lightroom in one go.</span>
        <label class="check"><input type="checkbox" id="set-tether" bind:checked={work.tether.enabled} />Receive shots as I take them (from the camera over FTP or USB, or a phone)</label>
        {#if work.tether.enabled}
          <!-- stream C2: the camera's values, applied on Save without a restart; stream SHUTTERDROP: the source choice and phones -->
          <TetherSetup value={work.tether} info={tether} saved={app.settings?.tether ?? work.tether} {usb} />
        {/if}
        <!-- stream A2 (named hunk): WCAG 2.1.4, single-key shortcuts can be switched off. -->
        <label class="check"><input type="checkbox" id="set-single-keys" bind:checked={work.single_key_shortcuts} />Single-key shortcuts (P, X, 0–5, G…; off: hold {platform === "mac" ? "⌥" : "Alt"} with them)</label>
        <!-- stream F (J13-04): text size for the whole window (every size is relative to it). -->
        <div class="row"><label for="set-text-size">Text size</label>
          <select id="set-text-size" bind:value={work.text_scale}>{#each [100, 125, 150, 175, 200] as n (n)}<option value={n}>{n}%</option>{/each}</select>
          <span class="hint">Every word and control in the window, as Lightroom's interface font size.</span></div>
        <!-- stream MAP (ADR 0022): the map's OpenStreetMap tiles, on by default; off, the offline outline only. -->
        <label class="check"><input type="checkbox" id="set-map-tiles" bind:checked={work.map.tiles} />Map tiles from OpenStreetMap</label>
        <span class="hint">Only the part of the map on screen is fetched (it says nothing about your photos) and kept on this computer. Off: the map draws plain outlines and asks no server.</span>
        <label class="check"><input type="checkbox" id="set-autostart" bind:checked={autostart} />{platform === "mac" ? "Open at login" : "Start with Windows (in the tray)"}</label>
        {#if app.info?.autostart_note}<span class="hint" id="autostart-note">{app.info.autostart_note}</span>{/if}
        <!-- stream E (named hunk, E-A5): the culling profile -->
        {#if !first}<CullingProfile />{/if}
        <!-- Storage (stream SAFE-DATA, named hunk: J9-13) -->
        <h2 id="set-storage">Storage</h2>
        {#if storage}
          <ul class="storage" id="storage-list">
            {#each storage[0] as l (l.path)}<li><span class="mono">{l.path}</span><span class="hint">{l.missing ? "Not plugged in" : `Photos ${fmtBytes(l.photos)} · clips ${fmtBytes(l.clips)} · other ${fmtBytes(l.other)} · Siftshot's records ${fmtBytes(l.records)}${l.free != null ? ` · ${fmtBytes(l.free)} free on the drive` : ""}`}</span></li>{/each}
            {#each storage[1] as c (c.id)}<li><span>{c.name} <b class="num">{fmtBytes(c.bytes)}</b></span>
              {#if c.clearable}<button class="btn small" type="button" disabled={!c.bytes} onclick={() => clearCache(c.id)}>Clear</button><span class="hint">Rebuilt as it's needed.</span>{:else}<span class="hint">Remove or reinstall them in Updates & components.</span>{/if}</li>{/each}
          </ul>
        {:else}
          <div class="row"><button class="btn" type="button" id="storage-check" disabled={storageBusy} onclick={checkStorage}>{storageBusy ? "Adding up…" : "Show what takes space"}</button>
            <span class="hint">Your libraries by photos and clips, with each drive's free space, and Siftshot's own caches.</span></div>
        {/if}
        <div class="row"><button class="btn" type="button" id="open-components" onclick={() => app.comp.show()}>Updates & components…</button>
          <span class="hint">Siftshot, ffmpeg and the AI runtime, kept at their latest versions.</span></div>
        <span class="hint mono">{app.info?.settings_path}</span>
        <!-- stream ONBOARD (J12-15, J12-04): moving to a new computer; logs and problem reports. -->
        <div class="row"><span class="hint">Moving to a new computer? Save your settings here, then choose "Use the settings you saved there" when Siftshot first opens on the new one. Your library comes with its folder.</span>
          <span class="acts"><button class="btn" type="button" id="export-settings" onclick={() => commands.exportSettings().then((p) => p && app.showToast(`Saved to ${p}`)).catch((e) => app.showToast(String(e), true))}>Save settings to a file…</button>
          <button class="btn" type="button" onclick={() => commands.showLogs().catch((e) => app.showToast(String(e), true))}>Show logs</button>
          <button class="btn" type="button" title="Siftshot's own data: downloads, caches, logs. Never your photos." onclick={() => commands.showDataFolder().catch((e) => app.showToast(String(e), true))}>Show data folder</button>
          <button class="btn" type="button" onclick={() => (app.reportOpen = true)}>Report a problem…</button></span></div>
        <!-- Acknowledgements (stream OSS): the licences the binaries owe; the full texts ship beside the app. -->
        <span class="hint" id="set-licences">Siftshot is open source (MIT) and built on open-source software. Licences: THIRD_PARTY_NOTICES.md beside the app, or isaacrowntree.com/siftshot/licenses.html.
          The map: © OpenStreetMap contributors (ODbL); place names from GeoNames (CC BY 4.0); outlines from Natural Earth.</span>
      </section>
      <WatermarkSettings list={work.watermarks} />
      {#if !first}<PhoneLibrary />{/if}
      <PeopleSetup value={work.people} />
    </div>
    <footer>
      {#if !first}<button class="btn" value="cancel" type="submit">Cancel</button>{/if}
      <button class="btn primary" value="save" type="submit">{first ? "Start using Siftshot" : "Save"}</button>
    </footer>
  </form>
</dialog>

<style>
  .sheet { width: min(640px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { animation: rise 0.22s cubic-bezier(0.2, 0.8, 0.2, 1); }
  @keyframes rise { from { opacity: 0; transform: translateY(10px) scale(0.985); } }
  form { display: grid; max-height: calc(100vh - 50px); grid-template-rows: auto minmax(0, 1fr) auto; }
  .sheet[open] { overflow: hidden; } /* stream F: one scroller, the body */
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  header p { margin: 0; color: var(--muted); max-width: 60ch; }
  .body { overflow: auto; padding: 14px 24px; display: grid; gap: 18px; }
  .cols { display: grid; grid-template-columns: 1fr 1fr; gap: 22px; }
  .cols :global(.group) { border-bottom: 0; padding-bottom: 0; }
  .general { display: grid; gap: 10px; }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .row { display: grid; gap: 5px; }
  .row label { color: var(--muted); font-size: var(--step--1); }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
  @media (max-width: 720px) { .cols { grid-template-columns: 1fr; } }
  .storage { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  .storage li { display: flex; flex-wrap: wrap; gap: 4px 10px; align-items: baseline; }
</style>
