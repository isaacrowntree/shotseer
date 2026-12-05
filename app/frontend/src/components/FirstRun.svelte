<script lang="ts">
  // stream ONBOARD (J1-01…11): the first run, a few short steps instead of the whole Settings form.
  // Welcome → Library (new folder, a folder you already have, or your Lightroom catalog's) → Backup →
  // Stay ready (open at login, where the icon is) → Optional downloads (pick per row, installed in
  // the background). Everything else keeps its default and stays in Settings.
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { commands } from "../lib/bindings";
  import { clone, fmtBytes, fmtN, kbd, os, platform, plural } from "../lib/format";
  import PathButton from "./PathButton.svelte";
  import { announce } from "../lib/announce";
  import { say, problemText } from "../lib/messages.svelte";
  import type { ComponentStatus, LibraryFound, LightroomLibrary, Settings } from "../lib/types";

  const STEPS = ["welcome", "library", "backup", "ready", "downloads"] as const;
  type Step = (typeof STEPS)[number];
  let step = $state<Step>("welcome");
  const at = $derived(STEPS.indexOf(step));
  let dlg: HTMLDialogElement;
  $effect(() => { dlg.showModal(); });

  const defaults = clone(app.info!.defaults) as Settings;
  let work = $state<Settings>(clone(defaults));
  let autostart = $state(app.info!.autostart_possible || app.info!.autostart);
  let imported = $state(false);

  // ---------- library ----------
  let mode = $state<"new" | "existing" | "lightroom">("new");
  let found = $state<LibraryFound | null>(null);
  let looking = $state(false);
  let lookError = $state<string | null>(null);
  let free = $state<Record<string, number | null>>({});
  let catalogs = $state<LightroomLibrary[]>([]);
  const LOW = 50e9;
  async function freeOf(p: string | null | undefined) {
    if (!p || p in free) return;
    free[p] = null;
    free[p] = await commands.freeSpace(p).catch(() => null);
  }
  $effect(() => { freeOf(work.photos.dest); freeOf(work.photos.backup); freeOf(work.videos.dest); freeOf(work.videos.backup); });
  onMount(() => { commands.lightroomLibraries().then((l) => (catalogs = l.filter((c) => c.folders.length))).catch(() => {}); });

  async function adopt(path: string) {
    work.photos.dest = path;
    looking = true; lookError = null; found = null;
    try {
      found = await commands.inspectLibrary(path);
      // New imports follow the folder's own layout (J1-02).
      work.photos.layout = found.layout ?? defaults.photos.layout;
    } catch (e) { lookError = problemText(e, "look in that folder"); }
    looking = false;
  }
  async function chooseExisting() {
    const p = await commands.pickFolder("Choose the folder your photos are in", work.photos.dest);
    if (p) { mode = "existing"; await adopt(p); }
    else syncRadios(); // cancelled: the choice stays what it was, and the radios show it
  }
  /** The radios follow `mode` one way; a click whose picker was cancelled leaves `mode` unchanged, so
   *  Svelte has nothing to redraw: put every radio back to what `mode` says. */
  function syncRadios() {
    for (const r of dlg.querySelectorAll<HTMLInputElement>('input[name="lib"]')) {
      r.checked = r.id === "fr-lib-new" ? mode === "new"
        : r.id === "fr-lib-existing" ? mode === "existing"
        : mode === "lightroom" && work.photos.dest === r.dataset.folder;
    }
  }
  async function chooseNew() {
    const p = await commands.pickFolder("Where should Shotseer keep your photos?", work.photos.dest);
    if (p) { work.photos.dest = p; found = null; }
  }
  async function chooseVideos() {
    const p = await commands.pickFolder("Where should clips go?", work.videos.dest);
    if (p) work.videos.dest = p;
  }
  function useNew() { mode = "new"; found = null; work.photos.dest = defaults.photos.dest; work.photos.layout = defaults.photos.layout; }
  async function useCatalog(folder: string) { mode = "lightroom"; await adopt(folder); }
  async function importSettings() {
    try {
      const s = await commands.importSettings();
      if (s) {
        work = s; imported = true; step = "library"; mode = "existing";
        announce("Settings from your other computer are filled in. Check the folders: drive letters and names may differ here.");
        if (s.photos.dest) adopt(s.photos.dest);
      }
    } catch (e) { say.fail("import the settings", e); }
  }
  const years = $derived(found?.first_year ? (found.first_year === found.last_year ? found.first_year : `${found.first_year}–${found.last_year}`) : "");

  // ---------- backup ----------
  async function chooseBackup() {
    const p = await commands.pickFolder("Where should the second copy of your photos go?", work.photos.backup);
    if (p) work.photos.backup = p;
  }
  /** The drive a path is on, as far as its path tells: a Windows drive letter or share, a Mac volume under
   *  /Volumes (else the startup disk), a Linux mount under /media, /run/media or /mnt (else the system disk). */
  function driveOf(p: string): string {
    const w = /^([a-z]):/i.exec(p) ?? /^(\\\\[^\\]+\\[^\\]+)/.exec(p);
    if (w) return w[1].toLowerCase();
    const m = /^\/Volumes\/[^/]+/.exec(p) ?? /^\/run\/media\/[^/]+\/[^/]+/.exec(p) ?? /^\/media\/[^/]+\/[^/]+/.exec(p) ?? /^\/mnt\/[^/]+/.exec(p);
    return m ? m[0] : "/";
  }
  // A backup on the library's own drive dies with it: said, not refused (a second internal folder is
  // still better than nothing). Same drive by path, or by the exact same free space.
  const sameDrive = $derived.by(() => {
    const a = work.photos.dest, b = work.photos.backup;
    if (!a || !b) return false;
    if (driveOf(a) === driveOf(b)) return true;
    return free[a] != null && free[a] === free[b];
  });

  // ---------- optional downloads ----------
  const c = $derived(app.comp);
  let picked = $state<Set<string>>(new Set());
  let pickedOnce = false;
  const offerable = (r: ComponentStatus) => !r.built_in && (r.action === "install" || r.action === "update");
  $effect(() => {
    if (step === "downloads" && !c.rows && !c.checking) c.check();
  });
  $effect(() => {
    // Small downloads start ticked; the big AI ones are the user's choice.
    if (c.rows && !pickedOnce) { pickedOnce = true; picked = new Set(c.rows.filter((r) => offerable(r) && r.size < 200e6).map((r) => r.id)); }
  });
  const needsMet = (r: ComponentStatus) => !r.needs || picked.has(r.needs) || !!c.rows?.find((o) => o.id === r.needs && (o.installed || o.built_in));
  function toggle(r: ComponentStatus, on: boolean) {
    const s = new Set(picked);
    if (on) s.add(r.id);
    else s.delete(r.id); // what needed it drops out of `chosen` by itself (needsMet)
    picked = s;
  }
  const chosen = $derived((c.rows ?? []).filter((r) => picked.has(r.id) && offerable(r) && needsMet(r)));
  const total = $derived(chosen.reduce((a, r) => a + r.size, 0));
  const offline = $derived(!!c.rows?.length && c.rows.filter((r) => r.problem).length > 0 && c.rows.filter((r) => r.problem).every((r) => r.problem?.kind === "offline"));

  // ---------- finish ----------
  let saving = $state(false);
  // A card already in: it can be imported straight away with the usual folders, set up after.
  const card = $derived(app.allCards() ?? app.cards[0] ?? null);
  async function finish(download: boolean) {
    saving = true;
    try { await app.saveSettings($state.snapshot(work) as Settings, autostart, null); } catch (e) { say.fail("save the settings", e); saving = false; return; }
    const ids = chosen.map((r) => r.id);
    if (download && ids.length) app.comp.install(ids); // in the background: the window is free at once
    // Asked once: not offered again at startup, only where a feature needs it (search, a clip) (J1-06).
    if (app.info?.needs_components) app.comp.later();
    dlg.close();
    app.settingsOpen = false;
    whatsNext();
  }
  /** "Import now, set up later": the defaults (or the settings brought from another computer) saved as
   *  they are, straight to the card. Settings has every choice; the downloads are offered later. */
  async function importNow() {
    if (!card) return;
    saving = true;
    try { await app.saveSettings($state.snapshot(work) as Settings, autostart, null); } catch (e) { say.fail("save the settings", e); saving = false; return; }
    dlg.close();
    app.settingsOpen = false;
    whatsNext();
  }
  /** The first run ends on what happens next, not on "Settings saved". */
  function whatsNext() {
    const c = app.allCards() ?? app.cards[0];
    if (c) {
      app.openImport(c);
      say.note(`You're set up. ${c.label} is ready to import.`);
    } else say.note(`You're set up. Put a camera card in and it shows up here, under Devices.`);
  }
  function next() { step = STEPS[Math.min(at + 1, STEPS.length - 1)]; }
  function back() { step = STEPS[Math.max(at - 1, 0)]; }
  const gb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(b / 1e6))} MB`);
  const freeLine = (p: string | null | undefined) => (p && free[p] != null ? `${fmtBytes(free[p]!)} free` : "");
  const where = os.tray;
</script>

<dialog id="first-run" class="sheet" data-step={step} bind:this={dlg} oncancel={(e) => e.preventDefault()}>
  <header>
    <ol class="steps" aria-label="Setup steps">
      {#each ["Welcome", "Library", "Backup", "Stay ready", "Downloads"] as s, i (s)}<li class:on={i === at} class:done={i < at} aria-current={i === at ? "step" : undefined}><i aria-hidden="true"></i>{s}</li>{/each}
    </ol>
  </header>

  <div class="body">
    {#if step === "welcome"}
      <h1 class="moment">Welcome to Shotseer</h1>
      <p class="lead">A few quick choices and you're ready; you can change any of them later in Settings ({kbd("settings")}).</p>
      <ul class="points">
        <li><b>Copies your camera cards</b> into a folder per shooting day, and checks every copy. It never deletes or changes anything on the card.</li>
        <li><b>Sift the keepers</b> with P (pick), X (reject) and 0–5 stars, with blurry shots, closed eyes and bursts pointed out.</li>
        <li><b>Works with what you already use:</b> your folders stay ordinary folders, and picks, stars and edits reach Lightroom Classic through its .xmp sidecars.</li>
      </ul>
      {#if card}
        <div class="now" id="fr-import-now">
          <p><b>{card.label} is in.</b> Import it now with the usual folders, and set the rest up later in Settings.</p>
          <span class="hint">Photos go to {work.photos.dest ?? "your Pictures folder"}{work.videos.dest ? `, clips to ${work.videos.dest}` : ""}.</span>
          <button class="btn" type="button" onclick={importNow} disabled={saving}>Import now, set up later</button>
        </div>
      {/if}
      <p class="muted">Moving from another computer? <button class="link" type="button" id="fr-import-settings" onclick={importSettings}>Use the settings you saved there…</button></p>

    {:else if step === "library"}
      <h1>Where do your photos live?</h1>
      {#if imported}<p class="ok">Settings from your other computer are filled in. Check the folders below: drive letters and names may differ here.</p>{/if}
      <div class="choices" role="radiogroup" aria-label="Library">
        <label class="choice" class:on={mode === "new"}>
          <input type="radio" name="lib" id="fr-lib-new" checked={mode === "new"} onchange={useNew} />
          <span><b>Start a new library</b><span class="muted">A Shotseer folder of its own; nothing else in your Pictures folder is touched.</span></span>
        </label>
        {#if mode === "new"}
          <div class="sub">
            <PathButton path={work.photos.dest ?? null} onpick={chooseNew} />
            <span class="hint" id="fr-free">{freeLine(work.photos.dest)}{work.photos.dest && free[work.photos.dest] != null && free[work.photos.dest]! < LOW ? ". That's not much for photos: pick a bigger drive if you have one." : ""}</span>
          </div>
        {/if}
        <label class="choice" class:on={mode === "existing"}>
          <input type="radio" name="lib" id="fr-lib-existing" checked={mode === "existing"} onchange={chooseExisting} />
          <span><b>Use a folder I already have</b><span class="muted">Your photos stay where they are; new imports join them. Already used Shotseer? Choose its library folder: flags, edits and search come with it.</span></span>
        </label>
        {#if mode === "existing" || mode === "lightroom"}
          <div class="sub">
            <PathButton path={work.photos.dest ?? null} onpick={chooseExisting} />
            {#if looking}<span class="hint">Looking through it…</span>{/if}
            {#if lookError}<span class="hint err">{lookError}</span>{/if}
            {#if found}
              <p class="found" id="fr-found">
                {#if found.shotseer}This is a Shotseer library: its flags, stars, edits and search index come with it.<br />{/if}
                Found {plural(found.photos, "photo")}{found.clips ? ` and ${plural(found.clips, "clip")}` : ""} in {plural(found.folders, "folder")}{years ? `, ${years}` : ""}.
                {#if found.layout_words}Organised {found.layout_words}: new imports will follow that layout.{:else if found.photos}Its folders don't share one layout, so new imports go into Year / Date folders.{/if}
                {#if found.camera_folders}<br />{plural(found.camera_folders, "camera folder")} (like 100MSDCF) can be sorted into day folders later, from Tidy up › Old imports.{/if}
              </p>
              <span class="hint">{freeLine(work.photos.dest)}</span>
            {/if}
          </div>
        {/if}
        {#each catalogs as cat (cat.catalog)}
          {@const top = cat.folders[0]}
          <label class="choice" class:on={mode === "lightroom" && work.photos.dest === top[0]}>
            <input type="radio" name="lib" data-catalog={cat.catalog} data-folder={top[0]} checked={mode === "lightroom" && work.photos.dest === top[0]} onchange={() => useCatalog(top[0])} />
            <span><b>Use my Lightroom Classic folder</b><span class="muted">“{cat.name}” keeps {fmtN(top[1])} photos in {top[0]}. Shotseer files new shoots there, and Lightroom reads your picks and stars from the sidecars (Metadata › Read Metadata from Files).</span></span>
          </label>
        {/each}
      </div>
      <div class="row videos">
        <span class="lbl">Clips go to</span><PathButton path={work.videos.dest ?? null} onpick={chooseVideos} /><span class="hint">{freeLine(work.videos.dest)}</span>
      </div>

    {:else if step === "backup"}
      <h1>Keep a second copy?</h1>
      <p>Until you format the card, it's often the only other copy of a shoot. Shotseer can copy every import to a second drive as well, and checks that copy too.</p>
      <div class="row">
        <span class="lbl">Backup drive</span>
        <PathButton path={work.photos.backup ?? null} placeholder="No backup" action={work.photos.backup ? "Change" : "Choose…"} onpick={chooseBackup} />
        <span class="hint">{work.photos.backup ? freeLine(work.photos.backup) : "Optional. Without one, keep the card until your usual backup has run."}</span>
      </div>
      {#if sameDrive}<p class="warn" id="fr-backup-same">That looks like the same drive as your library. If the drive fails, both copies go with it: choose another drive if you can.</p>{/if}
      {#if work.photos.backup}<button class="link" type="button" onclick={() => (work.photos.backup = null)}>No backup for now</button>{/if}

    {:else if step === "ready"}
      <h1>Stay ready for cards</h1>
      <p>Shotseer notices a card the moment it goes in, as long as it's running.</p>
      <label class="check"><input type="checkbox" id="fr-autostart" bind:checked={autostart} disabled={!app.info?.autostart_possible} />
        {os.openAtLogin}, so cards are noticed after a restart</label>
      {#if !app.info?.autostart_possible}<span class="hint">{os.loginNeedsInstall}</span>{/if}
      {#if app.info?.autostart_note}<span class="hint">{app.info.autostart_note}</span>{/if}
      <p class="where" id="fr-tray-hint">{app.info?.tray_hint}</p>
      {#if platform === "mac"}<p class="muted">The first time a card goes in, macOS asks whether Shotseer may read removable volumes: choose Allow, or the card won't show up.</p>{/if}

    {:else}
      <h1>Optional downloads</h1>
      <p>Shotseer works without these. Pick what you want: they download in the background while you use Shotseer, and you can add or remove them later in Settings › Updates & components.</p>
      {#if c.checking && !c.rows}<div class="loading"><div class="spinner"></div>Checking what's available…</div>{/if}
      {#if offline}<p class="banner" id="fr-offline">You're offline, or the download sites can't be reached. Carry on without them and install them later from Settings › Updates & components. <button class="link" type="button" onclick={() => c.check()}>Try again</button></p>{/if}
      <ul class="dl">
        {#each c.rows ?? [] as r (r.id)}
          {@const can = offerable(r)}
          <li data-component={r.id}>
            <label class="check" class:off={!can || !needsMet(r)}>
              <input type="checkbox" checked={picked.has(r.id) && can && needsMet(r)} disabled={!can || !needsMet(r) || c.installing} onchange={(e) => toggle(r, (e.currentTarget as HTMLInputElement).checked)} />
              <span><b>{r.title}</b>{#if can}{` · ${gb(r.size)}`}{:else if r.built_in}{" · built in"}{:else if r.installed || r.action === "system"}{" · already here"}{:else if r.problem}{" · unavailable now"}{/if}
                <span class="muted">{r.purpose}.</span>
                {#if can}<span class="muted">{r.without}</span>{/if}
                {#if can && !needsMet(r)}<span class="muted">Needs the {c.rows?.find((o) => o.id === r.needs)?.title ?? r.needs}: tick it first.</span>{/if}
              </span>
            </label>
          </li>
        {/each}
      </ul>
    {/if}
  </div>

  <footer>
    {#if at > 0}<button class="btn" type="button" onclick={back} disabled={saving}>Back</button>{/if}
    <span class="spacer"></span>
    {#if step === "downloads"}
      <button class="btn" type="button" id="fr-skip" onclick={() => finish(false)} disabled={saving}>{chosen.length ? "Not now" : "Start using Shotseer"}</button>
      {#if chosen.length}<button class="btn primary" type="button" id="fr-finish" onclick={() => finish(true)} disabled={saving}>Download {gb(total)} and start</button>{/if}
    {:else}
      <button class="btn primary" type="button" id="fr-next" onclick={next} disabled={looking || !work.photos.dest}>{step === "backup" && !work.photos.backup ? "Skip for now" : "Continue"}</button>
    {/if}
  </footer>
</dialog>

<style>
  .sheet { width: min(620px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: var(--e-overlay); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; } /* stream F: one scroller, the body */
  header { padding: 16px 24px 0; }
  /* Safelight: the steps are a quiet progress line (a hairline per step, lit up to here), not pills. */
  .steps { display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 6px; list-style: none; margin: 0; padding: 0; font-size: var(--step--2); color: var(--faint); letter-spacing: 0.02em; }
  .steps li { display: grid; gap: 6px; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; transition: color var(--t-glide) var(--ease-out); }
  .steps li i { display: block; height: 2px; border-radius: 99px; background: var(--line); transition: background var(--t-glide) var(--ease-out); }
  .steps li.done { color: var(--muted); }
  .steps li.done i { background: var(--muted); }
  .steps li.on { color: var(--fg); font-weight: 600; }
  .steps li.on i { background: var(--fg); }
  .body { overflow: auto; padding: 14px 24px 18px; display: grid; gap: 12px; align-content: start; }
  h1 { margin: 0; font: 600 var(--step-3)/1.2 var(--font-display); }
  /* The welcome is a moment: the serif, larger, then one sentence. */
  h1.moment { font: 500 var(--step-3)/1.15 var(--font-moment); font-size: calc(var(--step-3) * 1.25); letter-spacing: -0.01em; text-wrap: balance; }
  .lead { color: var(--muted); font-size: var(--step-1); margin-top: -4px; }
  .points { color: var(--muted); }
  .points b { color: var(--fg); }
  p { margin: 0; max-width: 62ch; }
  .muted { color: var(--muted); display: block; }
  .points { margin: 0; padding-left: 18px; display: grid; gap: 8px; }
  .choices { display: grid; gap: 8px; }
  .choice { display: flex; gap: 10px; align-items: flex-start; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--r3); background: var(--well); }
  .choice { transition: border-color var(--t-quick) var(--ease-out); }
  .choice.on { border-color: var(--fg); }
  .choice input { margin-top: 3px; }
  .sub { display: grid; gap: 6px; padding: 0 12px 4px 34px; }
  .found { color: var(--fg); }
  .row { display: grid; gap: 5px; }
  .lbl { color: var(--muted); font-size: var(--step--1); }
  .hint { color: var(--muted); font-size: var(--step--1); }
  .err { color: var(--danger); }
  .ok { color: var(--ok); }
  .warn { color: var(--warn); }
  .now { display: grid; gap: 6px; justify-items: start; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--r3); background: var(--well); }
  .where { padding: 10px 12px; border-radius: var(--r3); background: var(--raised); }
  .banner { padding: 10px 12px; border-radius: var(--r3); background: var(--raised); }
  .dl { list-style: none; margin: 0; padding: 0; display: grid; gap: 8px; }
  .dl .check { display: flex; gap: 10px; align-items: flex-start; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--r3); background: var(--well); }
  .dl .check.off { opacity: 0.7; }
  .loading { display: flex; gap: 10px; align-items: center; color: var(--muted); }
  footer { display: flex; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
  .spacer { flex: 1; }
</style>
