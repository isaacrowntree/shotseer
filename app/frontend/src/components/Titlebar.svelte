<script lang="ts">
  // Windows 11-style title bar: app identity + menus, drag region, native-looking caption buttons
  // (injected by tauri-plugin-decorum into [data-tauri-decorum-tb], with Snap Layouts).
  // macOS keeps its traffic lights inset into this bar; Linux keeps its native frame (no bar here).
  import { kbd, os, platform } from "../lib/format";
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { commands } from "../lib/bindings";
  import ReachBadge from "./ReachBadge.svelte"; // stream DESKUI: the phone library, reachable from where

  let open = $state<string | null>(null);
  type Item = { label: string; keys?: string; run: () => void; disabled?: boolean } | "sep";
  const menus: Record<string, () => Item[]> = {
    File: () => [
      { label: "Import from card", run: () => { const c = app.allCards() ?? app.cards[0]; if (c) app.openImport(c); }, disabled: !app.cards.length },
      { label: "Old imports…", run: () => app.tidy.old?.library && app.tidy.show(), disabled: !app.tidy.old?.library },
      "sep",
      // The view on screen's rejects (a day, month, year, library, search, collection), with a confirm (D4).
      { label: `Move rejects to ${os.trash}…`, run: () => app.onMenu("trash-rejects") },
      "sep",
      { label: "Settings…", keys: kbd("settings"), run: () => (app.settingsOpen = "normal") },
      "sep",
      { label: "Close window", keys: "Alt+F4", run: () => getCurrentWindow().close() },
      // stream ONBOARD (J1-07): closing leaves Shotseer running; this is the way out.
      { label: "Quit Shotseer", run: () => commands.firstCloseAnswer(true).catch(() => {}) },
    ],
    // Stream DUST (ADR 0007): the photo in Edit's sensor dust (its Spots & dust section has the same).
    Photo: () => [
      { label: "Find dust spots", keys: kbd("find-dust"), run: () => app.onMenu("find-dust") },
      { label: "Visualize spots", keys: kbd("dust-visualize"), run: () => app.onMenu("dust-visualize") },
    ],
    View: () => [
      { label: "Photos", run: () => app.showLibrary("photos") },
      { label: "Videos", run: () => app.showLibrary("videos") },
      "sep",
      { label: "Grid", keys: kbd("grid"), run: () => (app.viewer = null) },
      { label: "Bigger thumbnails", keys: kbd("bigger"), run: () => app.setTile(app.tile + 24) },
      { label: "Smaller thumbnails", keys: kbd("smaller"), run: () => app.setTile(app.tile - 24) },
      "sep",
      { label: "Histogram", keys: kbd("histogram"), run: () => app.onMenu("histogram") },
    ],
    Help: () => [
      { label: "Keyboard shortcuts", keys: kbd("help"), run: () => (app.helpOpen = true) },
      { label: "Hide or show the right panel", keys: kbd("panels"), run: () => (app.panels = !app.panels) },
      // stream ONBOARD (J12-04)
      "sep",
      { label: "Report a problem…", run: () => (app.reportOpen = true) },
      { label: "Show logs", run: () => commands.showLogs().catch((e) => say.fail("show the logs", e)) },
      "sep",
      { label: `Shotseer ${app.info?.version ?? ""}`, run: () => {}, disabled: true },
    ],
  };
  function run(i: Item) {
    open = null;
    if (i !== "sep" && !i.disabled) i.run();
  }
</script>

<!-- Capture phase: Escape that closes a menu is the menu's alone (the app would also close the viewer etc.). -->
<svelte:window onclick={(e) => { if (!(e.target as HTMLElement).closest(".menus")) open = null; }}
  onkeydowncapture={(e) => { if (e.key === "Escape" && open) { open = null; e.preventDefault(); e.stopPropagation(); } }} />

{#if platform !== "linux"}
  <header class="titlebar chrome" class:mac={platform === "mac"} data-tauri-drag-region>
    {#if platform !== "mac"}
      <img src="/logo.svg" alt="" width="16" height="16" data-tauri-drag-region />
      <span class="name" data-tauri-drag-region>Shotseer</span>
    {/if}
    <nav class="menus" aria-label="Menu">
      {#each Object.keys(menus) as m (m)}
        <div class="menu">
          <button type="button" class:on={open === m} aria-haspopup="menu" aria-expanded={open === m}
            onclick={() => (open = open === m ? null : m)} onmouseenter={() => open && (open = m)}>{m}</button>
          {#if open === m}
            <div class="drop" role="menu">
              {#each menus[m]() as it, k (k)}
                {#if it === "sep"}<hr />{:else}
                  <button type="button" role="menuitem" disabled={it.disabled} onclick={() => run(it)}>
                    <span>{it.label}</span>{#if it.keys}<kbd>{it.keys}</kbd>{/if}
                  </button>
                {/if}
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    </nav>
    <div class="drag" data-tauri-drag-region></div>
    <ReachBadge />
    <div class="controls" data-tauri-decorum-tb></div>
  </header>
{/if}

<style>
  .titlebar {
    grid-column: 1 / -1; min-height: 40px; display: flex; align-items: center; gap: 10px;
    padding-left: 14px; border-bottom: 1px solid var(--line); background: var(--panel);
  }
  .titlebar.mac { padding-left: 84px; } /* room for the traffic lights */
  .name { font: 600 var(--step--1) var(--font-ui); color: var(--muted); margin-right: 6px; }
  .menus { display: flex; gap: 2px; }
  .menu { position: relative; }
  .menu > button {
    border: 0; background: none; padding: 5px 10px; border-radius: var(--r2); cursor: default; font-size: var(--step--1); color: var(--fg);
  }
  .menu > button:hover, .menu > button.on { background: var(--raised); }
  .drop {
    position: absolute; top: calc(100% + 4px); left: 0; z-index: 100; min-width: 240px; padding: 4px;
    background: var(--raised); border: 1px solid var(--line); border-radius: var(--r2); box-shadow: 0 12px 32px oklch(0 0 0 / 0.35);
    display: grid;
  }
  .drop button {
    display: flex; justify-content: space-between; gap: 18px; align-items: center; padding: 6px 10px;
    border: 0; background: none; border-radius: var(--r2); text-align: left; cursor: default; font-size: var(--step--1);
  }
  .drop button:hover:not(:disabled) { background: var(--accent-soft); }
  .drop button:disabled { color: var(--faint); }
  .drop hr { border: 0; border-top: 1px solid var(--line); margin: 4px 2px; }
  .drag { flex: 1; align-self: stretch; }
  .controls { display: flex; align-self: stretch; }
  .titlebar.mac :global(.reach) { margin-right: 12px; }
</style>
