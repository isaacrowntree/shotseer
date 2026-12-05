<script lang="ts">
  import { onMount } from "svelte";
  import { commands } from "./lib/bindings";
  import { app } from "./lib/state.svelte";
  import Titlebar from "./components/Titlebar.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import Inspector from "./components/Inspector.svelte";
  import Loupe from "./components/Loupe.svelte";
  import { zoomOpen } from "./components/Tile.svelte"; // stream SAFELIGHT: the loupe grows out of its tile
  import Compare from "./components/Compare.svelte"; // stream E
  import SettingsSheet from "./components/SettingsSheet.svelte";
  import ConfirmDialog from "./components/ConfirmDialog.svelte";
  import ComponentsSheet from "./components/ComponentsSheet.svelte";
  import Toast from "./components/Toast.svelte";
  import PrivacyNote from "./components/PrivacyNote.svelte"; // stream MAC
  import FirstRun from "./components/FirstRun.svelte"; // stream ONBOARD
  import BootError from "./components/BootError.svelte"; // stream ONBOARD
  import ReportSheet from "./components/ReportSheet.svelte"; // stream ONBOARD
  import StillRunning from "./components/StillRunning.svelte"; // stream ONBOARD
  import PublishSheet from "./components/PublishSheet.svelte"; // stream PUBLISH
  import LooksSheet from "./components/LooksSheet.svelte"; // stream UICLUB
  import { looks } from "./lib/looks.svelte";
  import ExportSheet from "./components/ExportSheet.svelte"; // stream D
  import LibraryView from "./views/LibraryView.svelte";
  import TetherBar from "./components/TetherBar.svelte";
  import DayView from "./views/DayView.svelte";
  import MonthView from "./views/MonthView.svelte";
  import ImportView from "./views/ImportView.svelte";
  import TidyView from "./views/TidyView.svelte";
  import SyncView from "./views/SyncView.svelte";
  import SearchView from "./views/SearchView.svelte";
  import PeopleView from "./views/PeopleView.svelte"; // stream PEOPLE
  import ShortcutsSheet from "./components/ShortcutsSheet.svelte";
  import ContextMenu from "./components/ContextMenu.svelte"; // stream G
  import CollectionsView from "./views/CollectionsView.svelte"; // stream LIB, reachable from stream G's sidebar
  import SimilarView from "./views/SimilarView.svelte"; // stream G
  import DuplicatesView from "./views/DuplicatesView.svelte"; // stream G
  import MapView from "./views/MapView.svelte"; // stream MAP (ADR 0022)
  import KeywordsSheet from "./components/KeywordsSheet.svelte"; // stream G
  import { copyImage } from "./lib/menu.svelte"; // stream G
  import { bind, dispatch, run, setSingleKeys } from "./lib/keys";
  import { undo } from "./lib/undo";
  import { grid, tileEl, type Direction } from "./lib/selection.svelte";
  import { kbd, store } from "./lib/format";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { tick, untrack } from "svelte";
  import { announce } from "./lib/announce"; // stream F
  import { problemText, say } from "./lib/messages.svelte"; // ADR 0030

  let loupe = $state<ReturnType<typeof Loupe>>();
  let main: HTMLElement;
  onMount(() => { app.boot().catch((e) => (window as any).__shotseerErrors?.push(problemText(e, "start Shotseer"))); });
  // A new page starts at the top; the same page changing in place (a tethered batch) keeps its scroll (R7).
  const page = $derived.by(() => {
    const v = app.view;
    return v.kind === "library" ? `library|${v.stream}|${v.day?.path ?? ""}|${v.month?.key ?? ""}` : v.kind === "import" ? `import|${v.root}` : v.kind === "search" ? `search|${v.query}` : v.kind;
  });
  $effect(() => { void page; main?.scrollTo({ top: 0 }); });
  // Stream F (J13-02): a new page says what it is ("Sat 8 Nov 2026, 15 photos"), without moving focus.
  let firstPage = true;
  $effect(() => {
    void page;
    if (firstPage) { firstPage = false; return; }
    const t = setTimeout(() => {
      const h = main?.querySelector("h1, h2")?.textContent?.trim();
      const meta = main?.querySelector(".toolbar .meta")?.textContent?.trim();
      if (h) announce(meta ? `${h}, ${meta}` : h);
    }, 400);
    return () => clearTimeout(t);
  });
  // stream H: a day left behind cancels its thumbnails still waiting in the server's queue.
  let shownDay = "";
  $effect(() => {
    const d = app.view.kind === "library" ? (app.view.day?.path ?? "") : "";
    if (shownDay && shownDay !== d) commands.thumbsLeave(shownDay);
    shownDay = d;
  });
  $effect(() => { document.documentElement.style.setProperty("--tile", `${app.tile}px`); });
  // WCAG 2.1.4: Settings → "Single-key shortcuts" (on by default; off: they need Alt/⌥).
  $effect(() => { setSingleKeys(app.settings?.single_key_shortcuts ?? true); });
  // Stream F (J13-04): Settings › Text size scales every rem in the window (100–200%).
  $effect(() => { document.documentElement.style.setProperty("--text-scale", String(Math.min(200, Math.max(100, app.settings?.text_scale ?? 100)) / 100)); });
  /** F7: the left panel (sidebar). F8 (app.panels): the right one (Edit, the import inspector). */
  // (app.sidebar: stream G's Find shows a hidden sidebar, J4-11.)

  // R10: the loupe takes focus (the grid behind it is inert, so Space/Enter/Tab can't reach hidden
  // tiles); closing it puts focus back on the shot it showed (the selection's focus).
  const open = $derived(!!app.viewer || !!app.compare);

  // ---- Safelight stage mode: with the loupe, Edit or Compare open the window is the photo's (Lightroom,
  // Capture One): the sidebar takes the stage's colours and glides shut; F7 opens it again. Each mode
  // remembers its own choice (the grid's is app.sidebar, the stage's is kept here).
  let stageSide = $state(store.get("stageSidebar", false));
  const sideShown = $derived(open ? stageSide : app.sidebar);
  function setSide(on: boolean) {
    if (open) { stageSide = on; store.set("stageSidebar", on); } else app.setSidebar(on);
  }
  // The grid behind the stage keeps the width it had (no columns reflowing under the loupe, nor when it
  // comes back while the sidebar glides in): measured as the stage opens, let go once the glide is over.
  let gridW = $state<number | null>(null);
  let wasOpen = false, thaw: ReturnType<typeof setTimeout> | undefined;
  $effect.pre(() => {
    const o = open;
    untrack(() => {
      if (o === wasOpen) return;
      wasOpen = o;
      clearTimeout(thaw);
      if (o) { const w = main?.getBoundingClientRect().width; if (w) gridW = w; }
      else thaw = setTimeout(() => (gridW = null), 400); // past --t-glide: the sidebar is back in place
    });
  });
  $effect(() => {
    if (open) {
      tick().then(() => {
        const v = document.getElementById("compare") ?? document.getElementById("viewer");
        if (v && !v.contains(document.activeElement)) v.focus({ preventScroll: true });
      });
      return () => {
        tick().then(() => {
          const f = grid.sel?.focus;
          const el = f != null ? tileEl(f) : null;
          if (el) { el.focus({ preventScroll: true }); el.scrollIntoView({ block: "nearest" }); }
        });
      };
    }
  });

  // Mouse back/forward buttons (and stop the webview treating them as page navigation).
  function mouse(e: MouseEvent) {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    if (e.type === "mouseup") e.button === 3 ? app.back() : app.forward();
  }

  // ---- keys: the table in lib/keys.ts says which key is which; App, the views and Loupe say what they do ----
  /** Where typing goes: shortcuts never take its keys (R11: only text fields block them). */
  const TEXTLIKE = "textarea, select, [contenteditable]:not([contenteditable=false]), input:not([type=range]):not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=reset]):not([type=color]):not([type=file]):not([type=image])";
  /** What a focused slider keeps for itself (R11); every other key is a shortcut as usual. */
  const SLIDER_KEYS = new Set(["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]);
  /** Controls Space and Enter activate natively (a tile's Space/Enter are the app's: open). */
  const CONTROL = "button:not(.tile), a[href], summary, input, [role=button], [role=checkbox], [role=radio], [role=switch], [role=menuitem], [role=tab]";
  const inPlayer = () => !!(document.activeElement as HTMLElement | null)?.closest?.(".player");
  /** The grid's keys (arrows, Home/End, Enter…) need the focus in the grid, or nowhere (macOS doesn't
   *  focus clicked tiles): never from a filter button, a menu or a field. */
  const gridFocus = () => {
    const a = document.activeElement as HTMLElement | null;
    return !a || a === document.body || a === main || !!a.closest?.("#main .tile");
  };
  function keydown(e: KeyboardEvent) {
    if (e.defaultPrevented || document.querySelector("dialog[open]")) return;
    const t = e.target as HTMLElement;
    // A list (the loupe's zoom, a tool's choice) keeps only the keys that work it; letters stay shortcuts,
    // so G still goes back to the grid after choosing a zoom level.
    if (t.matches?.("select")) { if (SLIDER_KEYS.has(e.key) || e.key === " " || e.key === "Enter" || e.key === "Escape" || e.key === "Tab") return; }
    else if (t.matches?.(TEXTLIKE)) return;
    if (t.matches?.("input[type=range]") && SLIDER_KEYS.has(e.key)) return;
    if ((e.key === " " || e.key === "Enter") && !e.ctrlKey && !e.metaKey && !e.altKey && t.closest?.(CONTROL) && !t.closest(".player")) return;
    dispatch(e, (s) => s === "video" ? inPlayer() : s === "tethered" ? !!app.tether?.running
      : s === "compare" ? !!app.compare
      : s === "grid" ? !app.viewer && !app.compare : s === "loupe" || s === "develop" ? !!app.viewer && !app.compare
      : s === "import" ? app.view.kind === "import" && !!app.imp : true);
  }
  // R11: a slider lets go of focus once dragged, so the next key is a shortcut again.
  function pointerup() {
    const a = document.activeElement as HTMLElement | null;
    if (a?.matches?.("input[type=range]")) a.blur();
  }

  let full = $state(false);
  async function setFullscreen(on: boolean) {
    const w = getCurrentWindow();
    try { await w.setFullscreen(on); full = await w.isFullscreen(); } catch (e) { say.fail("change full screen", e); }
  }
  async function toggleFullscreen() {
    try { await setFullscreen(!(await getCurrentWindow().isFullscreen())); } catch (e) { say.fail("change full screen", e); }
  }
  /** The loupe's photo (the selection's focus), or the grid's. */
  const current = () => app.viewer ? app.viewer.list[app.viewer.index] ?? null : grid.sel?.focusShot() ?? grid.sel?.targets()[0] ?? null;
  /** E, D, R, Z from the grid: open the loupe on the selection first. */
  async function inLoupe(): Promise<boolean> {
    if (app.viewer) return true;
    if (!grid.sel?.open()) return false;
    await tick();
    return !!loupe;
  }
  /** Enter, Space or E from the grid: the loupe grows out of the focused tile (Safelight). */
  function openFromGrid(): boolean {
    if (!gridFocus() || !grid.sel) return false;
    const s = grid.sel.focusShot();
    if (!s) return !!grid.sel.open();
    zoomOpen(s.thumb, () => { grid.sel?.open(); });
    return true;
  }
  const clipNote = () => say.note("Clips can't be edited here: Edit, crop and export are for photos.");
  onMount(() => bind({
    "new-segment": (e) => { if (!e.repeat) app.newSegment(); },
    help: () => { app.helpOpen = !app.helpOpen; },
    undo: () => {
      undo.pop().then((what) => say.note(what ? `Undone: ${what}` : "Nothing to undo")).catch((err) => say.fail("undo", err));
    },
    redo: () => {
      undo.redo().then((what) => say.note(what ? `Redone: ${what}` : "Nothing to redo")).catch((err) => say.fail("redo", err));
    },
    sidebar: () => { setSide(!sideShown); },
    // Stream G: Ctrl/⌘+F, the search box (J4-11); on the stage the sidebar opens for it too.
    find: () => { if (open && !stageSide) setSide(true); app.focusSearch(); },
    // Stream G: the keyword sheet for the selection, or the loupe's photo (J10-15).
    keywords: () => {
      const list = app.viewer ? [app.viewer.list[app.viewer.index]] : grid.sel?.targets() ?? [];
      const photos = list.filter((s) => s && s.kind !== "video");
      if (!photos.length || app.view.kind === "import") return false;
      app.keywordsFor = photos;
    },
    // Stream UICLUB: apply a look to the selection, or the loupe's photo (the Looks sheet).
    "apply-look": () => {
      if (app.view.kind === "import") return false;
      const list = app.viewer ? [app.viewer.list[app.viewer.index]] : grid.sel?.targets() ?? [];
      return looks.show(list.filter((s) => !!s));
    },
    panels: () => { app.panels = !app.panels; },
    fullscreen: () => { toggleFullscreen(); },
    settings: () => { app.settingsOpen = "normal"; },
    import: () => { app.onMenu("import"); }, // stream F (J13-06)
    back: () => { app.back(); },
    forward: () => { app.forward(); },
    reveal: () => { const s = current(); if (!s) return false; commands.reveal(s.thumb).catch((err) => say.fail("show the file", err)); },
    // ---- views (Lightroom: G grid, E loupe, D develop, R crop, Z zoom; only D toggles, the owner's choice) ----
    grid: () => { if (!app.viewer) return false; if (loupe) loupe.close(); else app.viewer = null; },
    loupe: () => {
      if (!app.viewer) { if (!openFromGrid()) return false; return; }
      loupe?.leaveTools(true);
    },
    develop: () => {
      // D toggles Edit (owner's choice, 2026-11-30; Lightroom's D only enters): in Edit, back to the loupe,
      // keeping a crop being drawn, as E does.
      if (app.viewer && loupe?.isDeveloping()) { loupe.leaveTools(true); return; }
      if (!app.viewer && !gridFocus()) return false;
      const s = current();
      if (!s) return false;
      if (s.kind === "video") { clipNote(); return; }
      inLoupe().then((ok) => ok && loupe?.setDevelop(true));
    },
    crop: () => {
      if (!app.viewer && !gridFocus()) return false;
      const s = current();
      if (!s) return false;
      if (s.kind === "video") { clipNote(); return; }
      inLoupe().then((ok) => ok && loupe?.toggleCrop());
    },
    zoom: (e) => {
      if (!app.viewer) { if (!gridFocus() || !current()) return false; inLoupe().then((ok) => ok && run("zoom", e)); return; }
      return false; // the loupe's own handler zooms
    },
    // Esc: an open dialog first (the keys never get here then), then zoom, crop or Edit, the loupe, full screen.
    escape: () => {
      if (app.helpOpen) { app.helpOpen = false; return; }
      if (loupe) { if (loupe.unzoom() || loupe.leaveTools()) return; loupe.close(); return; }
      if (full) { setFullscreen(false); return; }
      getCurrentWindow().isFullscreen().then((f) => { if (f) setFullscreen(false); }).catch(() => {});
      return false;
    },
    // ---- the grid's selection (D1) ----
    // (Only with focus in the grid or nowhere: arrows on a filter button or in a menu stay theirs.)
    move: (e) => gridFocus() && grid.sel?.move(e.key.toLowerCase() as Direction, false) ? undefined : false,
    extend: (e) => gridFocus() && grid.sel?.move(e.key.toLowerCase() as Direction, true) ? undefined : false,
    first: (e) => gridFocus() && grid.sel?.edge(false, e.shiftKey) ? undefined : false,
    last: (e) => gridFocus() && grid.sel?.edge(true, e.shiftKey) ? undefined : false,
    "select-all": () => { if (!grid.sel || !gridFocus()) return false; grid.sel.all(); },
    "select-none": () => { if (!grid.sel || !gridFocus()) return false; grid.sel.none(); },
    open: () => openFromGrid() ? undefined : false,
    bigger: () => { app.setTile(app.tile + 24); },
    smaller: () => { app.setTile(app.tile - 24); },
    prev: (e) => { loupe?.step(-1, e.repeat); },
    next: (e) => { loupe?.step(1, e.repeat); },
    filmstrip: () => { loupe?.toggleFilm(); },
    "import-toggle": () => {
      const imp = app.imp;
      if (!imp?.sel) return false;
      const shots = (app.viewer ? [app.viewer.list[app.viewer.index]] : grid.sel?.targets() ?? []).filter((s) => s?.status === "new");
      if (!shots.length) return false;
      // Several: tick them all, or untick them all if they all are.
      const on = !shots.every((s) => imp.sel!.has(s.id));
      for (const s of shots) if (imp.sel.has(s.id) !== on) app.toggleShot(s.id);
    },
  }));
  const v = $derived(app.view);
</script>

<svelte:document oncopy={(e) => {
  // Stream G (J5-03): Ctrl/⌘+C (and Edit ▸ Copy) copies the photo as it looks with its edit, unless
  // text is selected or a field has focus (then it copies the text, as usual).
  const t = e.target as HTMLElement;
  if (t?.matches?.(TEXTLIKE) || (getSelection()?.toString() ?? "") !== "" || document.querySelector("dialog[open]")) return;
  const s = current();
  if (!s) return;
  e.preventDefault();
  copyImage(s);
}} oncontextmenu={(e) => {
  // M31: no WebKit default menu (Reload, Inspect…) outside text fields; our menus come from the tiles.
  if (!(e.target as HTMLElement)?.matches?.(TEXTLIKE)) e.preventDefault();
}} onkeydown={keydown} onpointerup={pointerup} onkeyup={(e) => {
  // A focused button acts on Space's keyup: on a tile (Space opens it) and while tethered (Space is
  // "new segment"), Space is the app's.
  const t = e.target as HTMLElement;
  if (e.key === " " && (t.closest?.(".tile") || app.tether?.running) && !t.matches?.(TEXTLIKE) && !document.querySelector("dialog[open]")) e.preventDefault();
}} />
<svelte:window onmousedown={mouse} onmouseup={mouse} onauxclick={(e) => (e.button === 3 || e.button === 4) && e.preventDefault()} />

<div class="shell" class:no-left={!sideShown} class:no-right={!app.panels} class:stage={open}>
  <Titlebar />
  <Sidebar />
  <div class="center">
    <main id="main" class="main" tabindex="-1" bind:this={main} inert={open} style:width={gridW ? `${gridW}px` : undefined}>
      {#if v.kind === "import" && app.imp}<ImportView />
      {:else if v.kind === "tidy" && app.tidy.job && app.tidy.old}<TidyView />
      {:else if v.kind === "sync"}<SyncView />
      {:else if v.kind === "search"}<SearchView query={v.query} />
      {:else if v.kind === "similar"}<SimilarView path={v.path} name={v.name} />
      {:else if v.kind === "duplicates"}<DuplicatesView />
      {:else if v.kind === "map"}<MapView />
      {:else if v.kind === "collections"}<CollectionsView open={v.id ?? null} />
      {:else if v.kind === "people"}<PeopleView person={v.person ?? null} />
      {:else if v.kind === "library" && v.day}{#key v.day.path}<DayView stream={v.stream} day={v.day} />{/key}
      {:else if v.kind === "library" && v.month}{#key `${v.stream}:${v.month.key}`}<MonthView stream={v.stream} month={v.month} />{/key}
      {:else if v.kind === "library"}<LibraryView stream={v.stream} />{/if}
    </main>
    {#if app.viewer}<Loupe bind:this={loupe} />{/if}
    {#if app.compare}<Compare />{/if}
    {#if app.tether?.enabled}<TetherBar />{/if}
    <!-- Safelight: the shut sidebar's edge on the stage (Lightroom's panel triangle); F7 does the same. -->
    {#if open && !stageSide}<button class="edge" type="button" id="stage-sidebar" aria-label="Show the sidebar" title={`Show the sidebar (${kbd("sidebar")})`} onclick={() => setSide(true)}><i aria-hidden="true"></i></button>{/if}
  </div>
  {#if v.kind === "import" && app.imp}<Inspector />{/if}
</div>

{#if app.settingsOpen === "first"}<FirstRun />{:else if app.settingsOpen}<SettingsSheet />{/if}
{#if app.confirm}<ConfirmDialog />{/if}
{#if app.comp.open}<ComponentsSheet />{/if}
{#if app.helpOpen}<ShortcutsSheet />{/if}
{#if app.bootError}<BootError />{/if}
{#if app.reportOpen}<ReportSheet />{/if}
{#if app.stillRunning}<StillRunning />{/if}
{#if app.publishOpen}<PublishSheet />{/if}
{#if looks.open}<LooksSheet />{/if}
{#if app.exportOpen}<ExportSheet />{/if}
{#if app.keywordsFor}<KeywordsSheet />{/if}
<Toast />
<PrivacyNote />
<ContextMenu />

<style>
  .shell { display: grid; grid-template-columns: min(15rem, 30vw) minmax(0, 1fr) auto; grid-template-rows: auto minmax(0, 1fr); height: 100vh; overflow: hidden;
    transition: grid-template-columns var(--t-glide) var(--ease-out), background-color var(--t-dissolve) var(--ease-out); }
  .shell > :global(.sidebar), .shell > .center, .shell > :global(.inspector) { grid-row: 2; }
  :global(:root.linux) .shell { grid-template-rows: minmax(0, 1fr); }
  :global(:root.linux) .shell > :global(.sidebar), :global(:root.linux) .shell > .center, :global(:root.linux) .shell > :global(.inspector) { grid-row: 1; }
  .shell > .center { grid-column: 2; }
  .shell.no-left { grid-template-columns: 0 minmax(0, 1fr) auto; }
  .shell.no-right { grid-template-columns: min(15rem, 30vw) minmax(0, 1fr) 0; }
  .shell.no-left.no-right { grid-template-columns: 0 minmax(0, 1fr) 0; }
  .shell.no-right > :global(.inspector) { display: none; }
  /* The sidebar glides shut (and open) with its column: it keeps its width and slides out as the column
     closes, then leaves the layout (display: none at the end of the glide). */
  .shell > :global(.sidebar) { width: min(15rem, 30vw); box-sizing: border-box; grid-column: 1;
    transition: transform var(--t-glide) var(--ease-out), opacity var(--t-quick) var(--ease-out), display var(--t-glide) allow-discrete; }
  .shell.no-left > :global(.sidebar) { display: none; transform: translateX(-100%); }
  @starting-style { .shell:not(.no-left) > :global(.sidebar) { transform: translateX(-100%); } }
  .center { position: relative; min-width: 0; min-height: 0; display: grid; overflow: hidden; background: var(--bg); }
  .main { overflow: auto; min-width: 0; min-height: 0; outline: none; scroll-padding-top: var(--day-head-top, 64px); scroll-padding-bottom: 3rem; /* stream F: never under the pinned hint bar (WCAG 2.4.11) */ }
  /* Stage mode: the window's chrome darkens around the photo too (the title bar's tokens, as .on-stage). */
  .shell.stage > :global(.titlebar) {
    --bg: var(--stage); --panel: var(--stage); --raised: var(--stage-raised); --well: var(--stage-well);
    --fg: var(--stage-fg); --muted: var(--stage-muted); --faint: var(--stage-muted);
    --line: var(--stage-raised); --accent-text: var(--stage-focus); --focus: var(--stage-focus);
    --accent: var(--stage-accent); --accent-ink: var(--stage-accent-ink); --accent-soft: var(--stage-accent-soft);
    color: var(--fg); transition: background-color var(--t-glide) var(--ease-out), opacity var(--t-quick) var(--ease-out);
  }
  .shell.stage .center { background: var(--stage); }
  /* A 24 px target on the stage's left edge, drawn as a slim tab (above the loupe's arrows, never on them). */
  .edge { position: absolute; left: 0; top: 24%; translate: 0 -50%; z-index: 30; width: var(--target); height: 96px; padding: 0; border: 0; background: none; cursor: default;
    opacity: 0.35; transition: width var(--t-quick) var(--ease-out), opacity var(--t-quick) var(--ease-out); }
  .edge i { position: absolute; left: 0; top: 0; bottom: 0; width: 8px; border-radius: 0 var(--r2) var(--r2) 0; background: var(--stage-line); transition: width var(--t-quick) var(--ease-out); }
  .edge:hover, .edge:focus-visible { opacity: 1; }
  .edge:hover i, .edge:focus-visible i { width: 12px; }
  /* Lights (L, the loupe's): on the whole window, not only the viewer. Dimmed: the chrome steps back until
     pointed at; off: only the photo. They go down slowly (--t-dissolve) and come back at once (--t-quick). */
  :global(:root[data-lights]) .shell { background: var(--stage-well); }
  :global(:root[data-lights]) .shell > :global(:is(.sidebar, .titlebar)),
  :global(:root[data-lights]) .edge { transition-duration: var(--t-glide), var(--t-dissolve), var(--t-glide); }
  :global(:root[data-lights="dim"]) .shell > :global(:is(.sidebar, .titlebar):not(:hover, :focus-within)),
  :global(:root[data-lights="dim"]) .edge:not(:hover, :focus-visible) { opacity: 0.25; }
  :global(:root[data-lights="off"]) .shell > :global(:is(.sidebar, .titlebar):not(:focus-within)),
  :global(:root[data-lights="off"]) .edge:not(:focus-visible) { opacity: 0; pointer-events: none; }
  :global(:root[data-lights="off"]) .center { background: var(--stage-well); }
</style>
