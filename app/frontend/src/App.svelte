<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "./lib/state.svelte";
  import Titlebar from "./components/Titlebar.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import Inspector from "./components/Inspector.svelte";
  import Loupe from "./components/Loupe.svelte";
  import SettingsSheet from "./components/SettingsSheet.svelte";
  import ConfirmDialog from "./components/ConfirmDialog.svelte";
  import ComponentsSheet from "./components/ComponentsSheet.svelte";
  import Toast from "./components/Toast.svelte";
  import PrivacyNote from "./components/PrivacyNote.svelte"; // stream MAC
  import FirstRun from "./components/FirstRun.svelte"; // stream ONBOARD
  import BootError from "./components/BootError.svelte"; // stream ONBOARD
  import ReportSheet from "./components/ReportSheet.svelte"; // stream ONBOARD
  import StillRunning from "./components/StillRunning.svelte"; // stream ONBOARD
  import LibraryView from "./views/LibraryView.svelte";
  import TetherBar from "./components/TetherBar.svelte";
  import DayView from "./views/DayView.svelte";
  import MonthView from "./views/MonthView.svelte";
  import ImportView from "./views/ImportView.svelte";
  import TidyView from "./views/TidyView.svelte";
  import SyncView from "./views/SyncView.svelte";
  import SearchView from "./views/SearchView.svelte";
  import ShortcutsSheet from "./components/ShortcutsSheet.svelte";
  import { bind, dispatch } from "./lib/keys";
  import { undo } from "./lib/undo";
  import { getCurrentWindow } from "@tauri-apps/api/window";

  let loupe = $state<ReturnType<typeof Loupe>>();
  let main: HTMLElement;
  onMount(() => { app.boot().catch((e) => (window as any).__siftshotErrors?.push(String(e))); });
  // A new page starts at the top; the same page changing in place (a tethered batch) keeps its scroll (R7).
  const page = $derived.by(() => {
    const v = app.view;
    return v.kind === "library" ? `library|${v.stream}|${v.day?.path ?? ""}|${v.month?.key ?? ""}` : v.kind === "import" ? `import|${v.root}` : v.kind === "search" ? `search|${v.query}` : v.kind;
  });
  $effect(() => { void page; main?.scrollTo({ top: 0 }); });
  $effect(() => { document.documentElement.style.setProperty("--tile", `${app.tile}px`); });

  let viewerFrom: Element | null = null;
  $effect(() => {
    if (app.viewer) viewerFrom ??= document.activeElement;
    else if (viewerFrom) {
      // Back to the grid on the shot you were looking at.
      const tiles = [...document.querySelectorAll("#main .tile")] as HTMLElement[];
      (tiles[lastIndex] ?? (viewerFrom as HTMLElement))?.focus?.();
      viewerFrom = null;
    }
  });
  let lastIndex = $state(0);
  $effect(() => { if (app.viewer) lastIndex = app.viewer.index; });

  // Mouse back/forward buttons (and stop the webview treating them as page navigation).
  function mouse(e: MouseEvent) {
    if (e.button !== 3 && e.button !== 4) return;
    e.preventDefault();
    if (e.type === "mouseup") e.button === 3 ? app.back() : app.forward();
  }

  // Keys: the table in lib/keys.ts says which key is which; App, DayView and Loupe say what they do.
  function keydown(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    if (document.querySelector("dialog[open]") || t.matches?.("input, select, textarea")) return;
    dispatch(e, (s) => s === "tethered" ? !!app.tether?.running : s === "grid" ? !app.viewer
      : s === "loupe" || s === "develop" ? !!app.viewer : s === "import" ? app.view.kind === "import" && !!app.imp : true);
  }
  const focusedTile = () => (document.activeElement as HTMLElement | null)?.closest?.(".tile") as HTMLElement | null;
  /** Arrow keys in the grid: the tile left/right, or the nearest one in the row above/below. */
  function moveFocus(key: string) {
    const cur = focusedTile();
    const tiles = [...document.querySelectorAll("#main .tile")] as HTMLElement[];
    if (!tiles.length) return false;
    if (!cur) { tiles[0].focus(); return; }
    const i = tiles.indexOf(cur);
    if (key === "arrowleft") return tiles[Math.max(0, i - 1)].focus();
    if (key === "arrowright") return tiles[Math.min(tiles.length - 1, i + 1)].focus();
    const r = cur.getBoundingClientRect(), cx = r.left + r.width / 2, down = key === "arrowdown";
    const rows = tiles.filter((t) => { const b = t.getBoundingClientRect(); return down ? b.top > r.bottom - 2 : b.bottom < r.top + 2; });
    if (!rows.length) return;
    const edge = down ? Math.min(...rows.map((t) => t.getBoundingClientRect().top)) : Math.max(...rows.map((t) => t.getBoundingClientRect().top));
    const row = rows.filter((t) => Math.abs(t.getBoundingClientRect().top - edge) < 4);
    row.sort((a, b) => Math.abs(a.getBoundingClientRect().left + a.offsetWidth / 2 - cx) - Math.abs(b.getBoundingClientRect().left + b.offsetWidth / 2 - cx));
    row[0].focus();
    row[0].scrollIntoView({ block: "nearest" });
  }
  async function toggleFullscreen() {
    const w = getCurrentWindow();
    try { await w.setFullscreen(!(await w.isFullscreen())); } catch (e) { app.showToast(String(e), true); }
  }
  onMount(() => bind({
    "new-segment": (e) => { if (!e.repeat) app.newSegment(); },
    help: () => { app.helpOpen = !app.helpOpen; },
    undo: () => {
      undo.pop().then((what) => app.showToast(what ? `Undone: ${what}` : "Nothing to undo")).catch((err) => app.showToast(String(err), true));
    },
    // Tab keeps moving focus between buttons; it hides the panels from a photo, the grid or the loupe.
    panels: (e) => {
      const t = e.target as HTMLElement;
      if (t.matches?.("button:not(.tile), a, [role=button], [role=option], [role=radio]")) return false;
      app.panels = !app.panels;
    },
    fullscreen: () => { toggleFullscreen(); },
    settings: () => { app.settingsOpen = "normal"; },
    back: () => { app.back(); },
    forward: () => { app.forward(); },
    move: (e) => moveFocus(e.key.toLowerCase()),
    loupe: () => { const cur = focusedTile(); if (!cur) return false; cur.click(); },
    bigger: () => { app.setTile(app.tile + 24); },
    smaller: () => { app.setTile(app.tile - 24); },
    grid: (e) => {
      if (e.key === "Escape" && (loupe?.unzoom() || loupe?.leaveTools())) return;
      if (loupe) loupe.close(); else app.viewer = null;
    },
    prev: () => { loupe?.step(-1); },
    next: () => { loupe?.step(1); },
    develop: () => { loupe?.toggleDevelop(); },
    crop: () => { loupe?.toggleCrop(); },
    filmstrip: () => { loupe?.toggleFilm(); },
    "import-toggle": () => {
      if (app.viewer) { const s = app.viewer.list[app.viewer.index]; if (s.status === "new") app.toggleShot(s.id); return; }
      const cur = focusedTile();
      if (!cur?.querySelector(".pick")) return false;
      app.toggleShot(cur.dataset.id!);
    },
  }));
  const v = $derived(app.view);
</script>

<svelte:document onkeydown={keydown} onkeyup={(e) => {
  // A focused button acts on Space's keyup: while tethered, Space means "new segment" only.
  const t = e.target as HTMLElement;
  if (e.key === " " && app.tether?.running && !t.matches?.("input, select, textarea") && !document.querySelector("dialog[open]")) e.preventDefault();
}} />
<svelte:window onmousedown={mouse} onmouseup={mouse} onauxclick={(e) => (e.button === 3 || e.button === 4) && e.preventDefault()} />

<div class="shell" class:bare={!app.panels}>
  <Titlebar />
  <Sidebar />
  <div class="center">
    <main id="main" class="main" tabindex="-1" bind:this={main}>
      {#if v.kind === "import" && app.imp}<ImportView />
      {:else if v.kind === "tidy" && app.tidy.job && app.tidy.old}<TidyView />
      {:else if v.kind === "sync"}<SyncView />
      {:else if v.kind === "search"}<SearchView query={v.query} />
      {:else if v.kind === "library" && v.day}{#key v.day.path}<DayView stream={v.stream} day={v.day} />{/key}
      {:else if v.kind === "library" && v.month}<MonthView stream={v.stream} month={v.month} />
      {:else if v.kind === "library"}<LibraryView stream={v.stream} />{/if}
    </main>
    {#if app.viewer}<Loupe bind:this={loupe} />{/if}
    {#if app.tether?.enabled}<TetherBar />{/if}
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
<Toast />
<PrivacyNote />

<style>
  .shell { display: grid; grid-template-columns: 240px minmax(0, 1fr) auto; grid-template-rows: auto minmax(0, 1fr); height: 100vh; }
  .shell > :global(.sidebar), .shell > .center, .shell > :global(.inspector) { grid-row: 2; }
  :global(:root.linux) .shell { grid-template-rows: minmax(0, 1fr); }
  :global(:root.linux) .shell > :global(.sidebar), :global(:root.linux) .shell > .center, :global(:root.linux) .shell > :global(.inspector) { grid-row: 1; }
  .shell > .center { grid-column: 2; }
  .shell.bare { grid-template-columns: 0 minmax(0, 1fr) 0; }
  .shell.bare > :global(.sidebar), .shell.bare > :global(.inspector) { display: none; }
  .center { position: relative; min-width: 0; min-height: 0; display: grid; overflow: hidden; background: var(--bg); }
  .main { overflow: auto; min-width: 0; min-height: 0; outline: none; scroll-padding-top: 64px; }
</style>
