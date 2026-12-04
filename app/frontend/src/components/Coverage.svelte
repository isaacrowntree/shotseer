<script lang="ts">
  // Coverage list (stream E, E-A2): the people who must appear in this shoot (typed, pasted or from
  // People's names) and who still has no sharp, eyes-open keeper. Re-checked after every analysis,
  // so during tethering it follows each batch.
  import { commands } from "../lib/bindings";
  import { say } from "../lib/messages.svelte";
  import type { DayCoverage } from "../lib/bindings";

  let { day, tick = 0 }: { day: string; tick?: number } = $props();
  let cov = $state<DayCoverage | null>(null);
  let open = $state(false), editing = $state(false), text = $state("");
  async function refresh() {
    try { cov = await commands.coverageDay(day); } catch { cov = null; }
  }
  $effect(() => { void tick; void day; refresh(); });
  const missing = $derived(cov ? cov.people.filter((p) => p.status !== "covered").length : 0);
  async function save() {
    try {
      await commands.coverageSet(day, text);
      editing = false;
      await refresh();
    } catch (e) { say.fail("save the coverage list", e); }
  }
  function edit() { text = (cov?.names ?? []).join(", "); editing = true; }
  function add(name: string) { text = text.trim() ? `${text.replace(/[,\s]*$/, "")}, ${name}` : name; }
  const STATUS: Record<string, string> = { covered: "✓", not_picked: "~", no_good_frame: "✗", not_seen: "✗", unknown: "?" };
  function go(shot: string | null) {
    if (!shot) return;
    const el = [...document.querySelectorAll("#main .tile")].find((t) => (t as HTMLElement).dataset.key?.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, "") === shot) as HTMLElement | undefined;
    el?.scrollIntoView({ block: "center" });
    el?.focus();
  }
</script>

<span class="coverage">
  <button class="btn ghost" type="button" id="coverage-btn" aria-expanded={open} onclick={() => { open = !open; if (open && !cov?.names.length) edit(); }}
    title="Who must appear in this shoot, and who has no sharp, eyes-open keeper yet">
    Coverage{#if cov?.names.length}{" "}<span class="num" class:bad={missing > 0}>{cov.names.length - missing}/{cov.names.length}</span>{/if}
  </button>
  {#if open}
    <div class="pop" id="coverage" role="dialog" aria-label="Coverage">
      {#if editing}
        <label for="coverage-names">People who must appear (comma or one per line)</label>
        <textarea id="coverage-names" rows="3" bind:value={text} placeholder="Ann, Ben, Grandma"></textarea>
        {#if cov?.known.length}<p class="known">From People: {#each cov.known.slice(0, 12) as n (n)}<button type="button" class="tag" onclick={() => add(n)}>{n}</button>{/each}</p>{/if}
        <div class="row"><button class="btn primary" type="button" id="coverage-save" onclick={save}>Save list</button><button class="btn ghost" type="button" onclick={() => (editing = false)}>Cancel</button></div>
      {:else if cov}
        <ul id="coverage-list">
          {#each cov.people as p (p.name)}
            <li data-status={p.status}><span class="st" aria-hidden="true">{STATUS[p.status]}</span><b>{p.name}</b>
              {#if p.shot}<button type="button" class="link" onclick={() => go(p.shot ?? null)}>{p.note}</button>{:else}<span class="note">{p.note}</span>{/if}</li>
          {/each}
        </ul>
        <p class="meta">{missing ? `${missing === 1 ? "1 person" : `${missing} people`} without a sharp, eyes-open pick yet.` : "Everyone on the list has a keeper."} Faces and names come from People.</p>
        <button class="btn ghost" type="button" id="coverage-edit" onclick={edit}>Edit list…</button>
      {/if}
    </div>
  {/if}
</span>

<style>
  .coverage { position: relative; }
  .num.bad { color: var(--warn); }
  .pop { position: absolute; right: 0; top: calc(100% + 6px); z-index: 30; width: 340px; padding: 12px; border-radius: var(--r3); background: var(--raised); border: 1px solid var(--line); box-shadow: 0 8px 28px oklch(0 0 0 / 0.3); display: grid; gap: 8px; }
  textarea { width: 100%; box-sizing: border-box; padding: 6px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
  ul { list-style: none; margin: 0; padding: 0; display: grid; gap: 6px; }
  li { display: flex; gap: 8px; align-items: baseline; }
  .st { width: 1.2em; text-align: center; font-weight: 700; }
  li[data-status="covered"] .st { color: var(--accent-text); }
  .note, .meta { color: var(--muted); font-size: var(--step--1); }
  .link { border: 0; background: none; padding: 0; font: inherit; font-size: var(--step--1); color: var(--fg); text-decoration: underline; text-align: left; cursor: default; }
  .known { display: flex; flex-wrap: wrap; gap: 4px; margin: 0; font-size: var(--step--1); color: var(--muted); }
  .tag { font-size: var(--step--1); padding: 1px 8px; border-radius: 99px; border: 0; background: var(--well); color: var(--fg); cursor: default; }
  .row { display: flex; gap: 8px; }
</style>
