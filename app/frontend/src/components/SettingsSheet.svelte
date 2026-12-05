<script lang="ts">
  // Settings, as a native preferences window (macOS System Settings, Lightroom Classic's Preferences): a
  // sidebar of categories with icons (top tabs when the window is narrow), one category at a time in grouped
  // rows (label and a short help line, the control at the end). A search box filters the categories by
  // every word they show and marks the words found. The category last shown opens again; other parts of the
  // app open Settings at one (`app.settingsOpen = "tether"`) and land on its row. Every category stays
  // mounted while the sheet is open (hidden when not shown), so their live parts keep working and Save sends
  // everything at once.
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { clone, fmtBytes, os, store } from "../lib/format";
  import { onResize } from "../lib/observe";
  import { SETTINGS_TABS, isSettingsTab, type SettingsTab } from "../lib/settingsTabs";
  import Icon from "./Icon.svelte";
  import StreamPreset from "./StreamPreset.svelte";
  import PeopleSetup from "./PeopleSetup.svelte"; // stream PEOPLE
  import TetherSetup from "./TetherSetup.svelte"; // stream C2
  import CullingProfile from "./CullingProfile.svelte"; // stream E (E-A5)
  import WatermarkSettings from "./WatermarkSettings.svelte"; // stream WATERMARK
  import PhoneLibrary from "./PhoneLibrary.svelte"; // stream PHONE
  import { people } from "../lib/people.svelte";
  import type { Settings, TetherInfo } from "../lib/types";
  import { commands } from "../lib/bindings";

  let work = $state<Settings>(clone(app.settings!));
  let autostart = $state(app.info!.autostart);
  let dlg: HTMLDialogElement;
  let body: HTMLDivElement;
  const panels: Partial<Record<SettingsTab, HTMLElement>> = {};

  // ---- which category: the one asked for, else the one last shown ----
  const LAST = "settings-tab";
  const opened = app.settingsOpen;
  const asked: SettingsTab | null = opened === "phone-pair" ? "phone" : isSettingsTab(opened) ? opened : null;
  const last = store.get<string>(LAST, "general");
  let tab = $state<SettingsTab>(asked ?? (isSettingsTab(last) ? last : "general"));
  $effect(() => { store.set(LAST, tab); });
  function show(t: SettingsTab) {
    if (t === tab) return;
    tab = t;
    body?.scrollTo({ top: 0 });
  }
  // Opened at a category: straight to its row (the tether bar: the camera's password, J7-05; the phone badge: the switch).
  const LAND: Partial<Record<SettingsTab, string[]>> = {
    tether: ["#set-tether-password", "#set-tether"], phone: ["#set-phone-on"], people: ["#set-people-on"], library: ["#set-photos-on"],
  };
  $effect(() => {
    dlg.showModal();
    queueMicrotask(() => {
      const el = (asked ? LAND[asked] : undefined)?.map((q) => dlg.querySelector<HTMLElement>(q)).find(Boolean) ?? dlg.querySelector<HTMLElement>(`#settings-tab-${tab}`);
      el?.scrollIntoView({ block: "nearest" });
      el?.focus();
    });
  });

  // ---- narrow windows (or large text): the categories as tabs along the top ----
  let narrow = $state(false);
  $effect(() => onResize([dlg], () => { narrow = dlg.clientWidth < 40 * parseFloat(getComputedStyle(dlg).fontSize); }));

  // ---- search: the categories whose words match, and those words marked ----
  let query = $state("");
  const q = $derived(query.trim().toLowerCase());
  const shown = $derived.by(() => {
    if (!q) return SETTINGS_TABS;
    return SETTINGS_TABS.filter((t) => `${t.label} ${panels[t.id]?.textContent ?? ""}`.toLowerCase().includes(q));
  });
  $effect(() => { if (q && shown.length && !shown.some((t) => t.id === tab)) show(shown[0].id); });
  const HL = "settings-found";
  $effect(() => {
    const reg = (globalThis.CSS as { highlights?: Map<string, unknown> } | undefined)?.highlights;
    const panel = panels[tab];
    if (!reg || typeof Highlight === "undefined") return;
    reg.delete(HL);
    if (!q || !panel) return;
    const ranges: Range[] = [];
    const walk = document.createTreeWalker(panel, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n && ranges.length < 200; n = walk.nextNode()) {
      const text = n.textContent?.toLowerCase() ?? "";
      for (let i = text.indexOf(q); i >= 0; i = text.indexOf(q, i + q.length)) {
        const r = new Range(); r.setStart(n, i); r.setEnd(n, i + q.length); ranges.push(r);
      }
    }
    reg.set(HL, new Highlight(...ranges));
    return () => reg.delete(HL);
  });
  function searchKey(e: KeyboardEvent) {
    // Esc empties the search first; with nothing in it, Esc closes the sheet as anywhere else.
    // (WebKit's search field keeps Esc to itself even when empty, so the sheet is closed here.)
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); if (query) query = ""; else { dlg.close(); app.settingsOpen = false; } }
    else if (e.key === "Enter") { e.preventDefault(); dlg.querySelector<HTMLElement>(`#settings-tab-${tab}`)?.focus(); }
  }

  // ---- the tab list: arrows move and show (WAI-ARIA tabs, automatic activation) ----
  function tabKey(e: KeyboardEvent) {
    const i = shown.findIndex((t) => t.id === tab);
    const n = shown.length;
    const next = e.key === "ArrowDown" || e.key === "ArrowRight" ? (i + 1) % n : e.key === "ArrowUp" || e.key === "ArrowLeft" ? (i - 1 + n) % n
      : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : -1;
    if (next < 0 || !n) return;
    e.preventDefault();
    show(shown[next].id);
    dlg.querySelector<HTMLElement>(`#settings-tab-${shown[next].id}`)?.focus();
  }
  const pane = (id: SettingsTab) => ({ id: `settings-panel-${id}`, role: "tabpanel", "aria-labelledby": `settings-tab-${id}`, hidden: tab !== id });

  // ---- what the categories need ----
  let tether = $state<TetherInfo | null>(null);
  const usb = $derived(app.tether?.usb ?? tether?.usb ?? null);
  const refreshTether = () => commands.tetherInfo().then((t) => (tether = t)).catch(() => {});
  $effect(() => { refreshTether(); });
  let lrCatalogs = $state<string[]>([]);
  $effect(() => { commands.lightroomCatalogs().then((c) => (lrCatalogs = c)).catch(() => {}); });
  let storage = $state<Awaited<ReturnType<typeof commands.storageReport>> | null>(null);
  let storageBusy = $state(false);
  async function checkStorage() { storageBusy = true; try { storage = await commands.storageReport(); } finally { storageBusy = false; } }
  async function clearCache(id: string) {
    try { const n = await commands.clearCache(id); say.note(`Cleared ${fmtBytes(n)}.`); storage = await commands.storageReport(); } catch (e) { say.fail("clear the cache", e); }
  }
  const role = $derived(app.sync.status?.role ?? "standalone");
  $effect(() => { if (!app.sync.status) app.sync.refresh(); });
  const dirty = $derived(JSON.stringify($state.snapshot(work)) !== JSON.stringify(app.settings) || autostart !== app.info?.autostart);

  async function save(e: SubmitEvent) {
    e.preventDefault();
    const v = (e.submitter as HTMLButtonElement | null)?.value;
    if (v === "save") {
      try { await app.saveSettings($state.snapshot(work) as Settings, autostart); } catch (err) { say.fail("save the settings", err); return; }
      if (work.tether.enabled) await refreshTether();
      people.refresh(); // stream PEOPLE
    }
    dlg.close();
    app.settingsOpen = false;
  }
  function openSync() {
    dlg.close();
    app.settingsOpen = false;
    app.sync.show();
  }
</script>

<dialog id="settings" class="sheet" aria-labelledby="settings-title" bind:this={dlg} oncancel={() => (app.settingsOpen = false)}>
  <form method="dialog" onsubmit={save} class:narrow>
    <div class="side">
      <h1 id="settings-title">Settings</h1>
      <div class="search">
        <Icon name="search" size={14} />
        <input type="search" id="settings-search" placeholder="Search" aria-label="Search settings" autocomplete="off" spellcheck="false"
          aria-controls="settings-tabs" bind:value={query} onkeydown={searchKey} />
      </div>
      <div class="tabs" id="settings-tabs" role="tablist" aria-orientation={narrow ? "horizontal" : "vertical"} aria-labelledby="settings-title" tabindex="-1" onkeydown={tabKey}>
        {#each shown as t, i (t.id)}
          <button type="button" role="tab" id={`settings-tab-${t.id}`} class:gap={i > 0 && shown[i - 1].group !== t.group}
            aria-selected={tab === t.id} aria-controls={`settings-panel-${t.id}`} tabindex={tab === t.id ? 0 : -1} onclick={() => show(t.id)}>
            <span class="ic"><Icon name={t.icon} /></span><span class="name">{t.label}</span>
          </button>
        {/each}
      </div>
      {#if !shown.length}<p class="hint none" id="settings-none">No setting has “{query.trim()}”.</p>{/if}
    </div>

    <div class="body" bind:this={body}>
      <!-- General -->
      <section {...pane("general")} bind:this={panels.general}>
        <header class="head"><h2>General</h2></header>
        <div class="sgroup">
          <!-- stream F (J13-04): text size for the whole window (every size is relative to it). -->
          <div class="srow">
            <div class="stext"><label for="set-text-size">Text size</label><span class="hint" id="set-text-size-help">Every word and control in the window, as Lightroom's interface font size.</span></div>
            <select id="set-text-size" class="narrow-ctl" aria-describedby="set-text-size-help" bind:value={work.text_scale}>{#each [100, 125, 150, 175, 200] as n (n)}<option value={n}>{n}%</option>{/each}</select>
          </div>
          <!-- stream A2 (named hunk): WCAG 2.1.4, single-key shortcuts can be switched off. -->
          <div class="srow">
            <div class="stext"><label for="set-single-keys">Single-key shortcuts</label><span class="hint" id="set-single-keys-help">P, X, 0–5, G and the other one-letter keys. Off: hold {os.alt} with them, so typing never marks a photo.</span></div>
            <span class="switch"><input type="checkbox" id="set-single-keys" aria-describedby="set-single-keys-help" bind:checked={work.single_key_shortcuts} /></span>
          </div>
          <div class="srow">
            <div class="stext"><label for="set-autostart">{os.openAtLoginLong}</label>
              {#if app.info?.autostart_note}<span class="hint" id="autostart-note">{app.info.autostart_note}</span>{:else}<span class="hint">So a card is noticed even when the window is closed.</span>{/if}</div>
            <span class="switch"><input type="checkbox" id="set-autostart" bind:checked={autostart} /></span>
          </div>
        </div>
      </section>

      <!-- Library & import -->
      <section {...pane("library")} bind:this={panels.library}>
        <header class="head"><h2>Library & import</h2><p class="lede">Your default preset. Each import starts from these, and you can change them there too.</p></header>
        <div class="presets">
          <div class="sgroup pad"><StreamPreset stream="photos" preset={work.photos} changed={() => {}} idPrefix="set" /></div>
          <div class="sgroup pad"><StreamPreset stream="videos" preset={work.videos} changed={() => {}} idPrefix="set" /></div>
        </div>
        <h3 class="gtitle">Importing</h3>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><label for="set-hour">A shooting day starts at</label><span class="hint" id="set-hour-help">Shots before this time go in the previous day's folder, so a late night stays together.</span></div>
            <select id="set-hour" class="narrow-ctl" aria-describedby="set-hour-help" bind:value={work.day_starts_at_hour}>
              {#each Array.from({ length: 9 }, (_, i) => i) as i (i)}<option value={i}>{i === 0 ? "Midnight" : `${i}:00 am`}</option>{/each}
            </select>
          </div>
          <div class="srow">
            <div class="stext"><label for="set-confirm">Ask before importing</label><span class="hint">Off: a card is copied as soon as it's put in.</span></div>
            <span class="switch"><input type="checkbox" id="set-confirm" bind:checked={work.confirm} /></span>
          </div>
          <div class="srow">
            <div class="stext"><label for="set-verify">Verify every copy</label><span class="hint">Re-read each copied file and compare checksums.</span></div>
            <span class="switch"><input type="checkbox" id="set-verify" bind:checked={work.verify} /></span>
          </div>
          <div class="srow">
            <div class="stext"><label for="set-eject">Eject the card after a clean import</label></div>
            <span class="switch"><input type="checkbox" id="set-eject" bind:checked={work.eject} /></span>
          </div>
        </div>
      </section>

      <!-- Lightroom Classic (stream SAFE-DATA, named hunk: J6-06, J6-07, J10-02) -->
      <section {...pane("lightroom")} bind:this={panels.lightroom}>
        <header class="head"><h2 id="set-lr">Lightroom Classic</h2><p class="lede">Shotseer keeps Lightroom in step: its catalog when folders move, and your marks in sidecars it reads.</p></header>
        <div class="sgroup">
          <div class="srow stack">
            <div class="stext"><label for="set-lr-cat">Catalog</label><span class="hint" id="set-lr-help">When Shotseer renames a day or segment or tidies folders, this catalog is updated so Lightroom keeps finding every photo (quit Lightroom first; the catalog is backed up each time).</span></div>
            <div class="ctl-line">
              <select id="set-lr-cat" aria-describedby="set-lr-help" value={work.lightroom_none ? "none" : (work.lightroom ?? "")} onchange={(e) => { const v = (e.currentTarget as HTMLSelectElement).value; work.lightroom_none = v === "none"; work.lightroom = v && v !== "none" ? v : null; }}>
                <option value="">{lrCatalogs.length === 1 ? `Found: ${lrCatalogs[0]}` : "The one on this computer, if there's only one"}</option>
                {#each lrCatalogs as c (c)}<option value={c}>{c}</option>{/each}
                {#if work.lightroom && !lrCatalogs.includes(work.lightroom)}<option value={work.lightroom}>{work.lightroom}</option>{/if}
                <option value="none">None: don't update Lightroom</option>
              </select>
              <button class="btn" type="button" id="set-lr-pick" onclick={async () => { const c = await commands.pickCatalog(); if (c) { work.lightroom = c; work.lightroom_none = false; } }}>Choose…</button>
            </div>
          </div>
        </div>
        <h3 class="gtitle">Sidecars</h3>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><label for="set-xmp">Save marks and edits beside each RAW (.xmp)</label>
              <span class="hint">Picks, stars, labels, keywords, captions and edits. Lightroom reads them when it imports. For photos it already has, first use Metadata › Save Metadata to Files in Lightroom, then Read Metadata from Files (Lightroom Classic 13.2+ for flags). JPEG and HEIC photos have no sidecar: their marks stay in Shotseer.</span></div>
            <span class="switch"><input type="checkbox" id="set-xmp" bind:checked={work.xmp.sidecars} /></span>
          </div>
          <div class="srow">
            <div class="stext"><label for="set-xmp-incat">Photos Lightroom already has</label></div>
            <select id="set-xmp-incat" class="wide-ctl" bind:value={work.xmp.in_catalog} disabled={!work.xmp.sidecars}>
              <option value="ask">Ask before creating their sidecar</option>
              <option value="write">Create their sidecar too</option>
              <option value="new">Only new photos get a sidecar</option>
            </select>
          </div>
          <div class="srow">
            <div class="stext"><label for="set-xmp-tags">Include AI tags as keywords</label><span class="hint">Suggestions from the local AI, kept under the keyword "shotseer" so you can filter or delete them in Lightroom in one go.</span></div>
            <span class="switch"><input type="checkbox" id="set-xmp-tags" bind:checked={work.xmp.ai_tags} disabled={!work.xmp.sidecars} /></span>
          </div>
        </div>
      </section>

      <!-- Develop & export -->
      <section {...pane("develop")} bind:this={panels.develop}>
        <header class="head"><h2>Develop & export</h2></header>
        <div class="sgroup">
          <!-- stream RAWDEV (ADR 0023): exports, Publish and Edit start from the raw's sensor data. -->
          <div class="srow">
            <div class="stext"><label for="set-raw-develop">Develop raw photos from their sensor data</label>
              <span class="hint">Exports, Publish and the Edit view start from the raw itself, matched to the camera's colours, without the camera's sharpening and JPEG compression (smoother skin when you brighten). Off: they start from the JPEG the camera put in the raw. Thumbnails always use the camera's picture.</span></div>
            <span class="switch"><input type="checkbox" id="set-raw-develop" bind:checked={work.develop_from_raw} /></span>
          </div>
          <!-- stream DUST2 (named hunk): where exports go when the Export sheet isn't given a folder. -->
          <div class="srow stack">
            <div class="stext"><label for="set-exports">Exports go to</label><span class="hint" id="set-exports-help">Each export goes in a folder by year and day here, unless you choose another folder in the Export sheet.</span></div>
            <div class="ctl-line">
              <input type="text" id="set-exports" class="path-in" placeholder="Exports, beside the library" aria-describedby="set-exports-help" value={work.exports ?? ""}
                onchange={(e) => { const v = e.currentTarget.value.trim(); work.exports = v || null; }} />
              <button class="btn" type="button" id="set-exports-pick" onclick={async () => { const f = await commands.pickFolder("Exports go to…", work.exports ?? null); if (f) work.exports = f; }}>Choose…</button>
              {#if work.exports}<button class="btn" type="button" id="set-exports-default" onclick={() => (work.exports = null)}>Beside the library</button>{/if}
            </div>
          </div>
        </div>
      </section>

      <!-- Watermarks (stream WATERMARK) -->
      <section {...pane("watermarks")} bind:this={panels.watermarks}>
        <header class="head"><h2 id="set-marks">Watermarks</h2><p class="lede">Set them once: those that are on go on every export, and on what you publish when you tick Watermarks there. Several can share a photo, each in its corner.</p></header>
        <WatermarkSettings list={work.watermarks} />
      </section>

      <!-- Culling (stream E, E-A5) -->
      <section {...pane("culling")} bind:this={panels.culling}>
        <header class="head"><h2 id="set-profile">Culling</h2><p class="lede">Suggested picks keep about the share of a day you usually keep, ranked by a profile learned from your own picks.</p></header>
        <CullingProfile />
      </section>

      <!-- People (ADR 0018) -->
      <section {...pane("people")} bind:this={panels.people}>
        <header class="head"><h2>People</h2><p class="lede">Finds faces and groups them by person, so you can show only the shots with someone in them. Everything stays on this computer.</p></header>
        <PeopleSetup value={work.people} />
      </section>

      <!-- Tethering (stream C2, SHUTTERDROP) -->
      <section {...pane("tether")} bind:this={panels.tether}>
        <header class="head"><h2>Tethering</h2><p class="lede">Shots arrive as you take them and are filed into the day, as an import would.</p></header>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><label for="set-tether">Receive shots as I take them</label><span class="hint">From the camera over FTP or USB, or from a phone.</span></div>
            <span class="switch"><input type="checkbox" id="set-tether" bind:checked={work.tether.enabled} /></span>
          </div>
          {#if work.tether.enabled}
            <!-- stream C2: the camera's values, applied on Save without a restart; stream SHUTTERDROP: the source choice and phones -->
            <div class="srow stack"><TetherSetup value={work.tether} info={tether} saved={app.settings?.tether ?? work.tether} {usb} /></div>
          {/if}
        </div>
      </section>

      <!-- Phone library (stream PHONE) -->
      <section {...pane("phone")} bind:this={panels.phone}>
        <header class="head"><h2 id="set-phone">Phone</h2><p class="lede">Browse and share this library from a phone. Changes here apply at once.</p></header>
        <PhoneLibrary />
      </section>

      <!-- Sync -->
      <section {...pane("sync")} bind:this={panels.sync}>
        <header class="head"><h2>Sync</h2><p class="lede">A laptop on the road sends what it imports to your main library at home, over your network.</p></header>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><span class="label">This computer</span>
              <span class="hint" id="set-sync-role">{role === "main" ? "The main library: travel computers send it what they import." : role === "travel" ? `A travel computer: it sends to ${app.sync.status?.peers[0]?.name ?? "the main library"}.` : "Not syncing."}</span></div>
            <button class="btn" type="button" id="set-sync-open" disabled={dirty} onclick={openSync}>Open Sync…</button>
          </div>
          {#if dirty}<p class="srow hint">Save or cancel your changes first: Sync opens in the window.</p>{/if}
        </div>
      </section>

      <!-- Map (stream MAP, ADR 0022) -->
      <section {...pane("map")} bind:this={panels.map}>
        <header class="head"><h2>Map</h2></header>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><label for="set-map-tiles">Map tiles from OpenStreetMap</label>
              <span class="hint">Only the part of the map on screen is fetched (it says nothing about your photos) and kept on this computer. Off: the map draws plain outlines and asks no server.</span></div>
            <span class="switch"><input type="checkbox" id="set-map-tiles" bind:checked={work.map.tiles} /></span>
          </div>
        </div>
        <p class="hint foot">The map: © OpenStreetMap contributors (ODbL); place names from GeoNames (CC BY 4.0); outlines from Natural Earth.</p>
      </section>

      <!-- Storage (stream SAFE-DATA, named hunk: J9-13; stream H: the thumbnail cache's cap) -->
      <section {...pane("storage")} bind:this={panels.storage}>
        <header class="head"><h2 id="set-storage">Storage</h2></header>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><label for="set-thumbs">Thumbnails may use up to</label><span class="hint" id="set-thumbs-help">The least recently viewed go first; they're made again when needed.</span></div>
            <select id="set-thumbs" class="narrow-ctl" aria-describedby="set-thumbs-help" bind:value={work.thumb_cache_mb}>
              {#each [512, 1024, 2048, 5120, 10240, 20480] as mb (mb)}<option value={mb}>{mb < 1024 ? `${mb} MB` : `${mb / 1024} GB`}</option>{/each}
            </select>
          </div>
        </div>
        <h3 class="gtitle">What takes space</h3>
        {#if storage}
          <ul class="sgroup storage" id="storage-list">
            {#each storage[0] as l (l.path)}<li class="srow"><div class="stext"><span class="mono">{l.path}</span><span class="hint">{l.missing ? "Not plugged in" : `Photos ${fmtBytes(l.photos)} · clips ${fmtBytes(l.clips)} · other ${fmtBytes(l.other)} · Shotseer's records ${fmtBytes(l.records)}${l.free != null ? ` · ${fmtBytes(l.free)} free on the drive` : ""}`}</span></div></li>{/each}
            {#each storage[1] as c (c.id)}<li class="srow"><div class="stext"><span>{c.name}</span><span class="hint">{c.clearable ? "Rebuilt as it's needed." : "Remove or reinstall them in Updates & components."}</span></div>
              <span class="ctl-line"><b class="num">{fmtBytes(c.bytes)}</b>{#if c.clearable}<button class="btn small" type="button" disabled={!c.bytes} onclick={() => clearCache(c.id)} aria-label={`Clear ${c.name}`}>Clear</button>{/if}</span></li>{/each}
          </ul>
        {:else}
          <div class="sgroup">
            <div class="srow">
              <div class="stext"><span class="label">Libraries and caches</span><span class="hint">Your libraries by photos and clips, with each drive's free space, and Shotseer's own caches.</span></div>
              <button class="btn" type="button" id="storage-check" disabled={storageBusy} onclick={checkStorage}>{storageBusy ? "Adding up…" : "Show what takes space"}</button>
            </div>
          </div>
        {/if}
      </section>

      <!-- Updates & components (stream ONBOARD) -->
      <section {...pane("updates")} bind:this={panels.updates}>
        <header class="head"><h2>Updates & components</h2></header>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><span class="label">Shotseer <span class="num">{app.info?.version}</span></span><span class="hint">Shotseer, ffmpeg and the AI runtime, kept at their latest versions.</span></div>
            <button class="btn" type="button" id="open-components" onclick={() => app.comp.show()}>Updates & components…</button>
          </div>
        </div>
        <!-- Acknowledgements (stream OSS): the licences the binaries owe; the full texts ship beside the app. -->
        <p class="hint foot" id="set-licences">Shotseer is open source (MIT) and built on open-source software. Licences: THIRD_PARTY_NOTICES.md beside the app, or isaacrowntree.com/shotseer/licenses.html.</p>
      </section>

      <!-- Advanced (stream ONBOARD, J12-15, J12-04): moving to a new computer; logs and problem reports. -->
      <section {...pane("advanced")} bind:this={panels.advanced}>
        <header class="head"><h2>Advanced</h2></header>
        <div class="sgroup">
          <div class="srow">
            <div class="stext"><span class="label">Moving to a new computer?</span>
              <span class="hint">Save your settings here, then choose "Use the settings you saved there" when Shotseer first opens on the new one. Your library comes with its folder.</span>
              <span class="hint mono path-text">{app.info?.settings_path}</span></div>
            <button class="btn" type="button" id="export-settings" onclick={() => commands.exportSettings().then((p) => p && say.note(`Saved to ${p}`)).catch((e) => say.fail("save the settings to a file", e))}>Save settings to a file…</button>
          </div>
          <div class="srow">
            <div class="stext"><span class="label">Logs</span><span class="hint">What Shotseer did, for a problem report.</span></div>
            <button class="btn" type="button" onclick={() => commands.showLogs().catch((e) => say.fail("show the logs", e))}>Show logs</button>
          </div>
          <div class="srow">
            <div class="stext"><span class="label">Data folder</span><span class="hint">Shotseer's own data: downloads, caches, logs. Never your photos.</span></div>
            <button class="btn" type="button" onclick={() => commands.showDataFolder().catch((e) => say.fail("show the data folder", e))}>Show data folder</button>
          </div>
          <div class="srow">
            <div class="stext"><span class="label">Something wrong?</span><span class="hint">A prefilled report you read before it opens in the browser; Shotseer sends nothing itself.</span></div>
            <button class="btn" type="button" onclick={() => (app.reportOpen = true)}>Report a problem…</button>
          </div>
        </div>
      </section>
    </div>

    <footer>
      {#if dirty}<span class="hint unsaved" id="settings-unsaved">Unsaved changes</span>{/if}
      <button class="btn" value="cancel" type="submit">Cancel</button>
      <button class="btn primary" value="save" type="submit">Save</button>
    </footer>
  </form>
</dialog>

<style>
  .sheet { width: min(58rem, calc(100vw - 32px)); height: min(42rem, calc(100vh - 48px)); max-height: none; max-width: none; padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: var(--e-overlay); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { overflow: hidden; } /* stream F: one scroller, the body */
  form { display: grid; height: 100%; grid-template-columns: 15.5rem minmax(0, 1fr); grid-template-rows: minmax(0, 1fr) auto; }

  /* ---- the sidebar ---- */
  .side { grid-row: 1 / -1; display: grid; grid-template-rows: auto auto minmax(0, 1fr) auto; gap: 10px; padding: 18px 10px 12px; background: var(--bg); border-right: 1px solid var(--line); min-height: 0; }
  h1 { margin: 0; padding: 0 8px; font: 600 var(--step-2)/1.2 var(--font-display); }
  .search { position: relative; display: flex; align-items: center; color: var(--muted); }
  .search :global(.icon) { position: absolute; left: 9px; pointer-events: none; }
  .search input { width: 100%; min-height: var(--target); padding: 5px 8px 5px 28px; border: 1px solid var(--control-border); border-radius: var(--r2); background: var(--panel); color: var(--fg); }
  .tabs { display: flex; flex-direction: column; gap: 1px; overflow: auto; min-height: 0; padding: 2px; }
  .tabs:focus { outline: none; box-shadow: inset 0 0 0 2px var(--focus); }
  [role="tab"] { display: flex; align-items: center; gap: 9px; width: 100%; min-height: var(--target); padding: 6px 8px; border: 0; border-radius: var(--r2); background: none; color: var(--fg); text-align: left; cursor: default; }
  [role="tab"].gap { margin-top: 10px; }
  [role="tab"]:hover { background: var(--raised); }
  [role="tab"][aria-selected="true"] { background: var(--raised); box-shadow: inset 2px 0 0 var(--accent-text), 0 0 0 1px var(--line); font-weight: 600; }
  [role="tab"] .ic { display: inline-grid; place-items: center; width: 24px; height: 24px; border-radius: var(--r1); background: var(--panel); color: var(--muted); flex: none; }
  [role="tab"][aria-selected="true"] .ic { color: var(--fg); }
  [role="tab"] .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .none { margin: 6px 8px; grid-column: 1 / -1; }

  /* ---- the category shown: one scroller ---- */
  .body { overflow: auto; min-height: 0; padding: 22px 28px 28px; }
  section { display: grid; gap: 10px; max-width: 44rem; }
  .head { display: grid; gap: 4px; margin-bottom: 6px; }
  h2 { margin: 0; font: 600 var(--step-2)/1.2 var(--font-display); }
  .lede { margin: 0; color: var(--muted); max-width: 62ch; }
  .gtitle { margin: 12px 0 0; padding: 0 4px; font: 600 var(--step-0) var(--font-display); color: var(--muted); }
  .foot { margin: 2px 4px 0; }
  .presets { display: grid; grid-template-columns: repeat(auto-fit, minmax(17rem, 1fr)); gap: 10px; }
  .presets :global(.group) { border-bottom: 0; padding-bottom: 0; }

  /* Grouped rows (shared with the categories' own components through :global). */
  #settings :global(.sgroup) { display: grid; margin: 0; padding: 0; list-style: none; background: var(--raised); border: 1px solid var(--line); border-radius: var(--r3); min-width: 0; }
  #settings :global(.sgroup.pad) { padding: 14px 16px; }
  #settings :global(.srow) { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; gap: 8px 20px; margin: 0; padding: 11px 16px; min-height: 2.75rem; }
  #settings :global(.srow + .srow) { box-shadow: inset 0 1px 0 var(--line); } /* not a border: a fieldset draws its legend into that */
  #settings :global(.srow.stack) { grid-template-columns: minmax(0, 1fr); align-items: start; }
  #settings :global(.stext) { display: grid; gap: 3px; min-width: 0; }
  #settings :global(.stext > label), #settings :global(.stext > .label) { color: var(--fg); font-size: var(--step-0); }
  #settings :global(.stext .hint) { max-width: 62ch; line-height: 1.4; }
  #settings :global(.ctl-line) { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; min-width: 0; }
  #settings :global(.ctl-line > select), #settings :global(.ctl-line > input) { flex: 1 1 16rem; width: auto; min-width: 0; }
  #settings :global(.srow > .switch) { justify-self: end; }
  .narrow-ctl { width: auto; min-width: 9rem; }
  .wide-ctl { width: auto; min-width: 14rem; max-width: 20rem; }
  .path-in { min-height: var(--target); padding: 8px 10px; border: 1px solid var(--control-border); border-radius: var(--r2); background: var(--well); color: var(--fg); font: 400 var(--step--1)/1.25 var(--font-mono); }
  .path-text { overflow-wrap: anywhere; }
  .storage .num { color: var(--muted); }

  footer { grid-column: 2; display: flex; justify-content: flex-end; align-items: center; gap: 10px; padding: 12px 20px; border-top: 1px solid var(--line); background: var(--panel); }
  .unsaved { margin-right: auto; }

  /* ---- narrow (a small window, or large text): the categories along the top ---- */
  form.narrow { grid-template-columns: minmax(0, 1fr); grid-template-rows: auto minmax(0, 1fr) auto; }
  form.narrow .side { grid-row: auto; grid-template-rows: auto; grid-template-columns: auto minmax(8rem, 1fr); align-items: center; border-right: 0; border-bottom: 1px solid var(--line); padding: 12px 14px 8px; }
  form.narrow .tabs { grid-column: 1 / -1; flex-direction: row; overflow-x: auto; overflow-y: hidden; padding-bottom: 4px; }
  form.narrow [role="tab"] { width: auto; flex: none; }
  form.narrow [role="tab"].gap { margin-top: 0; margin-left: 8px; }
  form.narrow [role="tab"][aria-selected="true"] { box-shadow: inset 0 -2px 0 var(--accent-text), 0 0 0 1px var(--line); }
  form.narrow .body { padding: 16px 16px 22px; }
  form.narrow footer { grid-column: 1; }

  :global(::highlight(settings-found)) { background-color: var(--accent-soft); color: var(--fg); }
</style>
