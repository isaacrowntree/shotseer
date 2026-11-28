<script lang="ts">
  // Stream G: the right-click menu (M31): keyboard-operable (arrows, Enter, Esc), closes on any
  // click outside, stays inside the window. No WebKit default menu: App prevents it in release builds.
  import { tick } from "svelte";
  import { closeMenu, menu } from "../lib/menu.svelte";
  let el = $state<HTMLDivElement>();
  let pos = $state({ x: 0, y: 0 });
  $effect(() => {
    if (!menu.items.length) return;
    const { x, y } = menu;
    tick().then(() => {
      if (!el) return;
      const r = el.getBoundingClientRect();
      pos = { x: Math.max(4, Math.min(x, innerWidth - r.width - 4)), y: Math.max(4, Math.min(y, innerHeight - r.height - 4)) };
      (el.querySelector("button:not(:disabled)") as HTMLElement | null)?.focus();
    });
  });
  function key(e: KeyboardEvent) {
    const items = [...(el?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [])];
    const i = items.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "Escape") { closeMenu(); e.preventDefault(); e.stopPropagation(); }
    else if (e.key === "ArrowDown") { items[(i + 1) % items.length]?.focus(); e.preventDefault(); e.stopPropagation(); }
    else if (e.key === "ArrowUp") { items[(i - 1 + items.length) % items.length]?.focus(); e.preventDefault(); e.stopPropagation(); }
    else if (e.key === "Tab") { closeMenu(); }
  }
  function run(i: Exclude<(typeof menu.items)[number], "sep">) {
    closeMenu();
    if (!i.disabled) i.run();
  }
</script>

<svelte:window onpointerdowncapture={(e) => { if (menu.items.length && !el?.contains(e.target as Node)) closeMenu(); }} onblur={closeMenu} onresize={closeMenu} />

{#if menu.items.length}
  <!-- svelte-ignore a11y_interactive_supports_focus (the menu takes focus itself when it opens; its items are buttons) -->
  <div class="ctx" role="menu" id="context-menu" tabindex="-1" bind:this={el} style:left={`${pos.x}px`} style:top={`${pos.y}px`} onkeydown={key}>
    {#each menu.items as it, k (k)}
      {#if it === "sep"}<hr />{:else}
        <button type="button" role="menuitem" data-menu={it.id} disabled={it.disabled} onclick={() => run(it)}><span>{it.label}</span>{#if it.keys}<kbd>{it.keys}</kbd>{/if}</button>
      {/if}
    {/each}
  </div>
{/if}

<style>
  .ctx { position: fixed; z-index: 1000; min-width: 220px; padding: 4px; border-radius: var(--r2); background: var(--raised); border: 1px solid var(--line); box-shadow: 0 8px 28px #0006; display: flex; flex-direction: column; }
  .ctx button { display: flex; justify-content: space-between; gap: 18px; padding: 6px 10px; border: 0; border-radius: var(--r2); background: none; color: var(--fg); text-align: left; font: inherit; cursor: default; }
  .ctx button:hover:not(:disabled), .ctx button:focus-visible { background: var(--accent); color: var(--accent-ink); outline: none; }
  .ctx button:disabled { color: var(--faint); }
  .ctx kbd { color: inherit; opacity: 0.7; font: inherit; font-size: var(--step--1); }
  .ctx hr { border: 0; border-top: 1px solid var(--line); margin: 4px 2px; }
</style>
