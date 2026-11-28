<script lang="ts">
  // Inline (never modal) name + place fields for a segment. Enter saves and hands focus back, so
  // the next Space starts another segment; Escape leaves it as it was.
  import { untrack } from "svelte";
  import type { Segment } from "../lib/types";
  import { orNull } from "../lib/segments";

  let { segment, onsave, compact = false }: {
    segment: Segment;
    onsave: (name: string | null, place: string | null) => void;
    compact?: boolean;
  } = $props();
  let name = $state("");
  let place = $state("");
  // Follow the segment when another one starts, or when it was renamed elsewhere, but never wipe
  // what's being typed: the segment arrives anew with every batch of shots (R8). A different segment
  // number always starts afresh.
  let editing = $state(false);
  let synced = { number: -1, name: "", place: "" };
  $effect(() => {
    const next = { number: segment.number, name: segment.name ?? "", place: segment.place ?? "" };
    untrack(() => {
      const typed = name !== synced.name || place !== synced.place;
      if (next.number !== synced.number || (!editing && !typed)) { name = next.name; place = next.place; }
      synced = next;
    });
  });
  const dirty = $derived((orNull(name) ?? null) !== (segment.name ?? null) || (orNull(place) ?? null) !== (segment.place ?? null));
  function save() { if (dirty) onsave(orNull(name), orNull(place)); }
  function key(e: KeyboardEvent) {
    if (e.key === "Enter") { e.preventDefault(); save(); (e.target as HTMLElement).blur(); (document.getElementById("main") as HTMLElement | null)?.focus(); }
    else if (e.key === "Escape") { e.preventDefault(); name = segment.name ?? ""; place = segment.place ?? ""; (e.target as HTMLElement).blur(); }
  }
</script>

<span class="seg-name" class:compact onfocusin={() => (editing = true)} onfocusout={() => (editing = false)}>
  <input type="text" placeholder="Name" bind:value={name} onkeydown={key} onblur={save} aria-label={`Name of segment ${segment.number}`} />
  <input type="text" placeholder="Place" bind:value={place} onkeydown={key} onblur={save} aria-label={`Place of segment ${segment.number}`} class="place" />
</span>

<style>
  .seg-name { display: inline-flex; gap: 6px; min-width: 0; }
  input { width: 14ch; min-width: 0; padding: 4px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
  input.place { width: 12ch; }
  input:focus { outline: 2px solid var(--accent-text); outline-offset: -1px; }
  .compact input { padding: 2px 6px; font-size: var(--step--1); }
</style>
