<script lang="ts">
  // A hint bar ("P pick · X reject …") from the shortcut table. An item is an id, or [id, n] to
  // show only the shortcut's n-th key (negative: from the end, so ["help", -1] is just "?").
  import { keysOf, shortcut } from "../lib/keys";
  import { platform } from "../lib/format";
  let { items, class: cls = "" }: { items: (string | [string, number])[]; class?: string } = $props();
  const rows = $derived(items.flatMap((it) => {
    const [id, n] = typeof it === "string" ? [it, null] : it;
    const s = shortcut(id);
    if (!s) return [];
    const keys = keysOf(s, platform === "mac");
    return [{ id, keys: n == null ? keys.join(" ") : keys.at(n) ?? keys[0], hint: s.hint ?? s.label }];
  }));
</script>

<div class="keys {cls}">{#each rows as r (r.id)}<span><kbd>{r.keys}</kbd> {r.hint}</span>{/each}</div>

<style>
  .keys { display: flex; gap: 12px; flex-wrap: wrap; color: var(--faint); font-size: var(--step--1); }
</style>
