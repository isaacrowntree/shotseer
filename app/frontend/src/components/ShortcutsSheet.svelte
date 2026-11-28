<script lang="ts">
  // Ctrl/⌘+/: every shortcut, grouped like Lightroom's module shortcuts. Non-modal: keys keep
  // working underneath; Esc (App's "escape": after any open dialog) or the shortcut again closes it.
  import { app } from "../lib/state.svelte";
  import { SCOPES, SHORTCUTS, keysOf } from "../lib/keys";
  import { platform } from "../lib/format";
  const mac = platform === "mac";
  // Shown with Alt/⌥ while single-key shortcuts are off (Settings), so it reads the setting each time it opens.
  const groups = SCOPES.map((s) => ({ ...s, rows: SHORTCUTS.filter((x) => x.scope === s.id) }));
  // Stream F (J13-09): opening it moves focus into its list (a screen reader hears it open, and the
  // arrows scroll it); closing puts focus back where it was.
  import { onMount } from "svelte";
  let cols: HTMLElement;
  onMount(() => {
    const was = document.activeElement as HTMLElement | null;
    cols?.focus({ preventScroll: true });
    return () => { if (was && document.contains(was) && (!document.activeElement || document.activeElement === document.body || cols?.contains(document.activeElement))) was.focus({ preventScroll: true }); };
  });
</script>

<div id="shortcuts" class="shortcuts" role="dialog" aria-modal="false" aria-label="Keyboard shortcuts">
  <header>
    <h2 id="shortcuts-title">Keyboard shortcuts</h2>
    <span class="meta">Lightroom Classic's keys</span>
    <span class="spacer"></span>
    <button class="btn ghost" type="button" onclick={() => (app.helpOpen = false)}>Close <kbd>Esc</kbd></button>
  </header>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex (a scrolling list is reached and scrolled by keyboard, WCAG 2.1.1) -->
  <div class="cols" tabindex="0" role="region" aria-labelledby="shortcuts-title" bind:this={cols}>
    {#each groups as g (g.id)}
      <section>
        <h3>{g.title}</h3>
        {#if g.note}<p class="note">{g.note}</p>{/if}
        <dl>
          {#each g.rows as s (s.id)}
            <dt>{#each keysOf(s, mac) as k (k)}<kbd>{k}</kbd>{/each}</dt><dd>{s.label}</dd>
          {/each}
        </dl>
      </section>
    {/each}
  </div>
</div>

<style>
  .shortcuts { position: fixed; inset: 56px 24px 24px auto; width: min(760px, calc(100vw - 48px)); z-index: 55; display: grid; grid-template-rows: auto minmax(0, 1fr);
    background: var(--raised); border: 1px solid var(--line); border-radius: var(--r3); box-shadow: 0 18px 60px oklch(0 0 0 / 0.4); }
  header { display: flex; align-items: center; gap: 12px; padding: 12px 16px; border-bottom: 1px solid var(--line); }
  h2 { font: 600 var(--step-1) var(--font-display); margin: 0; }
  .spacer { flex: 1; }
  .cols { overflow: auto; padding: 8px 16px 16px; columns: 2 320px; column-gap: 28px; }
  section { break-inside: avoid; padding-top: 10px; }
  h3 { font: 600 var(--step-0) var(--font-display); margin: 0 0 6px; color: var(--accent-text); }
  .note { margin: 0 0 6px; color: var(--muted); font-size: var(--step--1); }
  dl { display: grid; grid-template-columns: max-content 1fr; gap: 5px 12px; margin: 0; font-size: var(--step--1); }
  dt { display: flex; gap: 4px; flex-wrap: wrap; }
  dd { margin: 0; color: var(--fg); }
</style>
