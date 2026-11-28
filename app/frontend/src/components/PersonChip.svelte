<script lang="ts">
  // The person filter for a grid's toolbar: "People ▾" opens the faces; picking one or more
  // shows only shots with all of them (combines with the view's own filters: "Picks with Maria").
  import { people } from "../lib/people.svelte";
  import Icon from "./Icon.svelte";
  let open = $state(false);
  let root: HTMLElement | undefined = $state();
  people.init();
  const label = $derived(people.filter.length ? people.filter.map((id) => people.name(id)).join(" & ") : "People");
  function onDoc(e: MouseEvent) { if (open && root && !root.contains(e.target as Node)) open = false; }
  function onKey(e: KeyboardEvent) { if (open && e.key === "Escape") { open = false; e.stopPropagation(); } }
</script>

<svelte:document onclick={onDoc} />
{#if people.status?.enabled && people.visible.length}
  <div class="chip-wrap" bind:this={root} role="presentation" onkeydown={onKey}>
    <button class="btn ghost chip" type="button" aria-haspopup="true" aria-expanded={open} aria-pressed={people.filter.length > 0}
      data-people-filter onclick={() => (open = !open)} title="Show only shots with these people">
      <Icon name="people" /><span class="txt">{label}</span>
    </button>
    {#if people.filter.length}<button class="x" type="button" aria-label="Clear the person filter" onclick={() => people.setFilter([])}>×</button>{/if}
    {#if open}
      <div class="pop" role="group" aria-label="People">
        {#each people.visible.slice(0, 48) as p (p.person.id)}
          <button type="button" class="who" aria-pressed={people.filter.includes(p.person.id)} data-person={p.person.id}
            onclick={() => people.toggle(p.person.id)} title={`${p.person.name ?? "Unnamed"}: ${p.person.photos} photos`}>
            {#if p.image}<img src={p.image} alt="" />{:else}<span class="ph"></span>{/if}
            <span class="n">{p.person.name ?? "Unnamed"}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .chip-wrap { position: relative; display: inline-flex; align-items: center; }
  .chip { display: inline-flex; align-items: center; gap: 6px; max-width: 220px; }
  .chip .txt { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chip[aria-pressed="true"] { color: var(--fg); background: var(--raised); }
  .x { border: 0; background: none; color: var(--muted); padding: 2px 6px; border-radius: var(--r1); cursor: default; }
  .x:hover { color: var(--fg); background: var(--well); }
  .pop { position: absolute; right: 0; top: calc(100% + 6px); z-index: 20; display: grid; grid-template-columns: repeat(4, 76px); gap: 6px; padding: 10px;
    max-height: 360px; overflow: auto; background: var(--panel); border: 1px solid var(--line); border-radius: var(--r3); box-shadow: 0 10px 30px rgb(0 0 0 / 0.3); }
  .who { display: grid; justify-items: center; gap: 4px; padding: 6px 2px; border: 0; border-radius: var(--r2); background: none; cursor: default; }
  .who:hover { background: var(--raised); }
  .who[aria-pressed="true"] { background: var(--raised); box-shadow: inset 0 0 0 2px var(--accent-text); }
  .who img, .ph { width: 52px; height: 52px; border-radius: 50%; object-fit: cover; background: var(--well); }
  .n { font-size: var(--step--1); max-width: 70px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
