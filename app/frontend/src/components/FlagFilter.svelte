<script lang="ts">
  // The "Show" toolbar of a grid (the day's and the month's): which photos by your marks.
  // The rule each choice applies is `passes` in lib/flagfilter.ts.
  import { FILTERS, type Filter } from "../lib/flagfilter";
  import { fmtN } from "../lib/format";
  let { value = $bindable(), only = FILTERS.map(([v]) => v), suggested = null }: {
    value: Filter;
    /** The choices offered (all of them by default). */
    only?: Filter[];
    /** A day's suggested rejects: shown while there are some (or it's chosen), with their count. */
    suggested?: { count: number; pending: boolean } | null;
  } = $props();
  const shown = $derived(FILTERS.filter(([v]) => only.includes(v) && (v !== "suggested" || (suggested && (suggested.count || value === v)))));
</script>

<div class="seg" role="group" aria-label="Show">
  {#each shown as [v, t] (v)}<button type="button" data-filter={v} aria-pressed={value === v} onclick={() => (value = v)}>{t}{#if v === "suggested" && suggested}{" "}<span class="num">{fmtN(suggested.count)}</span>{#if suggested.pending}<span class="pending" title="Closed eyes and missed focus on faces are still being checked: this list may grow"> (faces still being checked)</span>{/if}{/if}</button>{/each}
</div>
