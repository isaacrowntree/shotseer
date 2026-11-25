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
  import LibraryView from "./views/LibraryView.svelte";
  import TetherBar from "./components/TetherBar.svelte";
  import DayView from "./views/DayView.svelte";
  import MonthView from "./views/MonthView.svelte";
  import ImportView from "./views/ImportView.svelte";
  import TidyView from "./views/TidyView.svelte";
  import SyncView from "./views/SyncView.svelte";
  import SearchView from "./views/SearchView.svelte";

  let loupe = $state<ReturnType<typeof Loupe>>();
  let main: HTMLElement;
  onMount(() => { app.boot().catch((e) => (window as any).__siftshotErrors?.push(String(e))); });
  $effect(() => { void app.view; main?.scrollTo({ top: 0 }); });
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

  function keydown(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    if (document.querySelector("dialog[open]") || t.matches?.("input, select, textarea")) return;
    if (e.altKey && e.key === "ArrowLeft") { e.preventDefault(); app.back(); return; }
    if (e.altKey && e.key === "ArrowRight") { e.preventDefault(); app.forward(); return; }
    if (e.key === "Backspace") { e.preventDefault(); app.back(); return; }
    // Tethered: Space (or Lightroom's Ctrl/⌘+Shift+T, "new shot") starts the next segment.
    if (app.tether?.running && ((e.key === " " && !e.ctrlKey && !e.metaKey && !e.altKey) || ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === "t" || e.key === "T")))) {
      e.preventDefault(); if (!e.repeat) app.newSegment(); return;
    }
    if (app.viewer) {
      if (e.key === "Escape" || e.key === "g" || e.key === "G") { e.preventDefault(); if (e.key === "Escape" && (loupe?.unzoom() || loupe?.leaveTools())) return; if (loupe) loupe.close(); else app.viewer = null; }
      else if (e.key === "d" || e.key === "D" || ((e.key === "e" || e.key === "E") && app.viewer)) { e.preventDefault(); loupe?.toggleDevelop(); }
      else if (e.key === "r" || e.key === "R") { e.preventDefault(); loupe?.toggleCrop(); }
      else if (e.key === "ArrowLeft") { e.preventDefault(); loupe?.step(-1); }
      else if (e.key === "ArrowRight") { e.preventDefault(); loupe?.step(1); }
      else if (e.key === "F6") { e.preventDefault(); loupe?.toggleFilm(); }
      else if ((e.key === "x" || e.key === "X") && app.view.kind === "import" && app.imp) { const s = app.viewer.list[app.viewer.index]; if (s.status === "new") app.toggleShot(s.id); }
      return;
    }
    const cur = (document.activeElement as HTMLElement | null)?.closest?.(".tile") as HTMLElement | null;
    if (cur && (e.key === "x" || e.key === "X") && cur.querySelector(".pick")) { e.preventDefault(); app.toggleShot(cur.dataset.id!); return; }
    if (cur && (e.key === "e" || e.key === "E")) { e.preventDefault(); cur.click(); return; }
    const mod = e.ctrlKey || e.metaKey; // Ctrl on Windows/Linux, ⌘ on a Mac
    if (mod && e.key === ",") { e.preventDefault(); app.settingsOpen = "normal"; return; }
    if (mod && (e.key === "=" || e.key === "+")) { e.preventDefault(); app.setTile(app.tile + 24); return; }
    if (mod && e.key === "-") { e.preventDefault(); app.setTile(app.tile - 24); return; }
    const tiles = [...document.querySelectorAll("#main .tile")] as HTMLElement[];
    if (!tiles.length || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) return;
    e.preventDefault();
    if (!cur) { tiles[0].focus(); return; }
    const i = tiles.indexOf(cur);
    if (e.key === "ArrowLeft") return tiles[Math.max(0, i - 1)].focus();
    if (e.key === "ArrowRight") return tiles[Math.min(tiles.length - 1, i + 1)].focus();
    const r = cur.getBoundingClientRect(), cx = r.left + r.width / 2, down = e.key === "ArrowDown";
    const rows = tiles.filter((t) => { const b = t.getBoundingClientRect(); return down ? b.top > r.bottom - 2 : b.bottom < r.top + 2; });
    if (!rows.length) return;
    const edge = down ? Math.min(...rows.map((t) => t.getBoundingClientRect().top)) : Math.max(...rows.map((t) => t.getBoundingClientRect().top));
    const row = rows.filter((t) => Math.abs(t.getBoundingClientRect().top - edge) < 4);
    row.sort((a, b) => Math.abs(a.getBoundingClientRect().left + a.offsetWidth / 2 - cx) - Math.abs(b.getBoundingClientRect().left + b.offsetWidth / 2 - cx));
    row[0].focus();
    row[0].scrollIntoView({ block: "nearest" });
  }
  const v = $derived(app.view);
</script>

<svelte:document onkeydown={keydown} onkeyup={(e) => {
  // A focused button acts on Space's keyup: while tethered, Space means "new segment" only.
  const t = e.target as HTMLElement;
  if (e.key === " " && app.tether?.running && !t.matches?.("input, select, textarea") && !document.querySelector("dialog[open]")) e.preventDefault();
}} />
<svelte:window onmousedown={mouse} onmouseup={mouse} onauxclick={(e) => (e.button === 3 || e.button === 4) && e.preventDefault()} />

<div class="shell">
  <Titlebar />
  <Sidebar />
  <div class="center">
    <main id="main" class="main" tabindex="-1" bind:this={main}>
      {#if v.kind === "import" && app.imp}<ImportView />
      {:else if v.kind === "tidy" && app.tidy.job && app.tidy.old}<TidyView />
      {:else if v.kind === "sync"}<SyncView />
      {:else if v.kind === "search"}<SearchView query={v.query} />
      {:else if v.kind === "library" && v.day}<DayView stream={v.stream} day={v.day} />
      {:else if v.kind === "library" && v.month}<MonthView stream={v.stream} month={v.month} />
      {:else if v.kind === "library"}<LibraryView stream={v.stream} />{/if}
    </main>
    {#if app.viewer}<Loupe bind:this={loupe} />{/if}
    {#if app.tether?.running}<TetherBar />{/if}
  </div>
  {#if v.kind === "import" && app.imp}<Inspector />{/if}
</div>

{#if app.settingsOpen}<SettingsSheet />{/if}
{#if app.confirm}<ConfirmDialog />{/if}
{#if app.comp.open}<ComponentsSheet />{/if}
<Toast />

<style>
  .shell { display: grid; grid-template-columns: 240px minmax(0, 1fr) auto; grid-template-rows: auto minmax(0, 1fr); height: 100vh; }
  .shell > :global(.sidebar), .shell > .center, .shell > :global(.inspector) { grid-row: 2; }
  :global(:root.linux) .shell { grid-template-rows: minmax(0, 1fr); }
  :global(:root.linux) .shell > :global(.sidebar), :global(:root.linux) .shell > .center, :global(:root.linux) .shell > :global(.inspector) { grid-row: 1; }
  .center { position: relative; min-width: 0; min-height: 0; display: grid; overflow: hidden; background: var(--bg); }
  .main { overflow: auto; min-width: 0; min-height: 0; outline: none; scroll-padding-top: 64px; }
</style>
