<script lang="ts">
  // Collapsible sidebar panel (Lightroom-style). Ctrl/Cmd-click a header to solo it.
  import type { Snippet } from "svelte";
  import { store } from "../lib/format";
  let { id, title, children, hidden = false, attrs = {} }: { id: string; title: string; children: Snippet; hidden?: boolean; attrs?: Record<string, string> } = $props();
  let open = $state(true);
  $effect(() => { open = !store.get<string[]>("closedPanels", []).includes(id); });
  $effect(() => {
    const solo = (e: Event) => { if ((e as CustomEvent).detail !== id) { open = false; persist(); } };
    window.addEventListener("panel-solo", solo);
    return () => window.removeEventListener("panel-solo", solo);
  });
  function toggle(e: MouseEvent) {
    if (e.ctrlKey || e.metaKey) {
      window.dispatchEvent(new CustomEvent("panel-solo", { detail: id }));
      open = true;
    } else open = !open;
    persist();
  }
  function persist() {
    const closed = new Set(store.get<string[]>("closedPanels", []));
    open ? closed.delete(id) : closed.add(id);
    store.set("closedPanels", [...closed]);
  }
</script>

<section class="panel" data-panel={id} {hidden} {...attrs}>
  <button class="head" type="button" aria-expanded={open} onclick={toggle}>{title}</button>
  {#if open}<div class="body">{@render children()}</div>{/if}
</section>

<style>
  .panel { display: grid; gap: 2px; }
  .panel { margin-bottom: 4px; }
  .head {
    display: flex; align-items: center; gap: 6px; width: 100%; margin: 8px 0 2px; padding: 4px 8px;
    border: 0; background: none; cursor: default;
    font: 600 var(--step--2) var(--font-ui); letter-spacing: 0.08em; text-transform: uppercase; color: var(--faint);
  }
  .head::before { content: "›"; display: inline-block; width: 10px; font-size: 0.85rem; transition: transform var(--t-quick) var(--ease-out); }
  .head[aria-expanded="true"]::before { transform: rotate(90deg); }
  .head:hover { color: var(--muted); }
  .body { display: grid; gap: 1px; }
</style>
