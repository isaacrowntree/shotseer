<script lang="ts">
  // A grid of shots, drawn a screenful at a time as it scrolls (thumbnails load lazily and stay in
  // the service worker's cache). Tap opens the loupe; in Select mode taps pick shots to share together.
  import type { Shot } from "./api";
  import { MAX_SHARE, STEP } from "./logic";

  let {
    shots,
    selecting = false,
    selected = $bindable(new Set<string>()),
    onopen,
  }: { shots: Shot[]; selecting?: boolean; selected?: Set<string>; onopen: (i: number) => void } = $props();

  let shown = $state(STEP);
  let sentinel: HTMLElement | undefined = $state();

  $effect(() => {
    void shots;
    shown = STEP;
  });

  $effect(() => {
    if (!sentinel) return;
    const io = new IntersectionObserver((es) => {
      if (es.some((e) => e.isIntersecting)) shown = Math.min(shots.length, shown + STEP);
    }, { rootMargin: "800px" });
    io.observe(sentinel);
    return () => io.disconnect();
  });

  function tap(i: number) {
    const s = shots[i];
    if (!selecting) return onopen(i);
    const next = new Set(selected);
    if (next.has(s.id)) next.delete(s.id);
    else if (next.size < MAX_SHARE) next.add(s.id);
    selected = next;
  }

  function words(s: Shot): string {
    const parts = [s.name, s.video ? "clip" : "photo"];
    if (s.flag === "pick") parts.push("Pick");
    if (s.flag === "reject") parts.push("Rejected");
    if (s.rating) parts.push(`${s.rating} star${s.rating > 1 ? "s" : ""}`);
    if (s.label) parts.push(`${s.label} label`);
    if (s.edited) parts.push("edited");
    return parts.join(", ");
  }
</script>

<ul class="grid" aria-label="Shots">
  {#each shots.slice(0, shown) as s, i (s.id)}
    <li>
      <button
        class="tile"
        class:sel={selected.has(s.id)}
        aria-pressed={selecting ? selected.has(s.id) : undefined}
        aria-label={words(s)}
        onclick={() => tap(i)}
      >
        <img src={s.thumb} alt="" loading="lazy" decoding="async" />
        {#if s.video}<span class="badge" aria-hidden="true">▶</span>{/if}
        {#if s.flag === "pick"}<span class="flag" aria-hidden="true">●</span>{/if}
        {#if s.rating}<span class="stars" aria-hidden="true">{"★".repeat(s.rating)}</span>{/if}
        {#if selecting}<span class="check" aria-hidden="true">{selected.has(s.id) ? "✓" : ""}</span>{/if}
      </button>
    </li>
  {/each}
</ul>
{#if shown < shots.length}<div bind:this={sentinel} class="more" aria-hidden="true"></div>{/if}

<style>
  .grid { list-style: none; margin: 0; padding: 2px; display: grid; grid-template-columns: repeat(auto-fill, minmax(min(31vw, 9rem), 1fr)); gap: 2px; }
  li { aspect-ratio: 1; }
  .tile { position: relative; width: 100%; height: 100%; padding: 0; border: 0; border-radius: 0; background: var(--stage-well); overflow: hidden; display: block; }
  .tile img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .tile.sel { outline: 3px solid var(--accent); outline-offset: -3px; }
  .tile.sel img { opacity: 0.75; }
  .badge, .flag, .stars, .check { position: absolute; color: var(--scrim-fg); background: var(--scrim); border-radius: var(--r1); padding: 0 5px; font-size: var(--step--1); line-height: 1.6; }
  .badge { left: 4px; bottom: 4px; }
  .flag { right: 4px; top: 4px; color: var(--accent-text); }
  .stars { left: 4px; top: 4px; }
  .check { right: 4px; bottom: 4px; min-width: 1.6em; text-align: center; border: 1px solid var(--scrim-fg); }
  .more { height: 1px; }
</style>
