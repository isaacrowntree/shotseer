<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon, { type IconName } from "./Icon.svelte";
  let { current = false, onclick, icon, children, count = "", attrs = {}, cls = "" }: {
    current?: boolean; onclick: () => void; icon?: IconName; children: Snippet; count?: string | number; attrs?: Record<string, string>; cls?: string;
  } = $props();
</script>

<button class="nav-item {cls}" type="button" aria-current={current ? "true" : undefined} {onclick} {...attrs}>
  {#if icon}<span class="ic"><Icon name={icon} /></span>{/if}
  <span class="label">{@render children()}</span>
  {#if count !== ""}<span class="count">{count}</span>{/if}
</button>

<style>
  .nav-item { display: flex; align-items: center; gap: 9px; width: 100%; padding: 7px 8px; border: 0; border-radius: var(--r2); background: none; text-align: left; cursor: default; }
  .nav-item:hover { background: var(--raised); }
  .nav-item[aria-current="true"] { background: var(--raised); box-shadow: inset 2px 0 0 var(--accent-text); }
  .ic { display: inline-grid; color: var(--muted); }
  .label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .label :global(.sub) { display: block; color: var(--faint); font-size: var(--step--1); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .count { color: var(--muted); font-size: var(--step--1); font-variant-numeric: tabular-nums; }
  .count:global(.pill) { background: var(--accent); color: var(--accent-ink); border-radius: 99px; padding: 0 7px; font-weight: 600; }
  .day { padding-left: 38px; font-size: var(--step--1); }
  /* A row that may wrap its name (a card's, at large text sizes) instead of hiding it under its end. */
  .wrap .label { white-space: normal; overflow-wrap: anywhere; }
</style>
