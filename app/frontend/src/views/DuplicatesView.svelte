<script lang="ts">
  // Stream G (G-X3): the same photo in several places. Exact copies across the library, other
  // libraries plugged in and the cards in; look-alikes inside the library (with the AI). Show me and
  // Keep the best only: Shotseer never deletes a copy (rejects go to the Trash only from their button).
  import { app } from "../lib/state.svelte";
  import { say, problemText } from "../lib/messages.svelte";
  import { commands } from "../lib/bindings";
  import { thumbUrl } from "../lib/api";
  import { fmtBytes, plural } from "../lib/format";
  import { marks } from "../lib/marks.svelte";
  import { revealLabel, shotMenu } from "../lib/menu.svelte";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import type { Duplicates, Shot } from "../lib/types";

  let res = $state<Duplicates | null>(null);
  let error = $state<string | null>(null);
  $effect(() => {
    const places = app.cards.map((c) => c.root).filter((r) => !r.includes("|"));
    commands.duplicates(places).then((d) => (res = d)).catch((e) => (error = problemText(e)));
  });
  const where = (f: string) => {
    const p = res?.places.find((p) => f.startsWith(p));
    return p ? f.slice(p.length).replace(/^[\\/]/, "") : f;
  };
  const placeOf = (f: string) => res?.places.find((p) => f.startsWith(p)) ?? "";
  /** Keep the best: it becomes a pick and the others rejects (undo with Ctrl/⌘+Z; nothing is deleted). */
  async function keepBest(shots: Shot[], best: number) {
    for (const [i, s] of shots.entries()) await marks.set(s, { flag: i === best ? "pick" : "reject" });
    say.note(`Kept ${shots[best].name}; ${plural(shots.length - 1, "look-alike")} marked as rejects (nothing deleted)`);
  }
</script>

<div class="toolbar"><h1>Duplicates</h1>{#if res}<span class="meta num" id="dupes-count">{plural(res.exact.length, "photo")} in more than one place{res.near_available ? ` · ${plural(res.near.length, "group")} of look-alikes` : ""}</span>{/if}</div>
{#if error}<div class="empty"><h2>Couldn't look for duplicates</h2><p>{error}</p><button class="btn primary" type="button" onclick={() => app.back()}>Back</button></div>
{:else if !res}<div class="loading"><div class="spinner"></div>Comparing photos in your library{app.cards.length ? " and on the card" : ""}…</div>
{:else}
  <p class="scope">Looked in {res.places.join(", ")}. Shotseer only shows copies; it never deletes one.</p>
  {#if !res.exact.length && !res.near.length}<div class="empty"><h2>No duplicates</h2><p>Every photo is in one place.</p><button class="btn primary" type="button" onclick={() => app.back()}>Back</button></div>{/if}
  <div class="groups">
    {#each res.exact as g (g.files[0])}
      <section class="group exact">
        <h2>{g.files[0].split(/[\\/]/).pop()} <span class="num">{g.files.length} copies · {fmtBytes(g.size)} each</span></h2>
        <ul>
          {#each g.files as f, i (f)}
            <li>
              <img src={thumbUrl(f, 160)} alt="" loading="lazy" />
              <span class="path" title={f}><b>{i === 0 ? `Keep (${g.keep})` : "Copy"}</b> {where(f)}<span class="place">{placeOf(f)}</span></span>
              <button type="button" class="btn ghost" onclick={() => commands.reveal(f).catch((e) => say.fail("show the file", e))}>{revealLabel}</button>
            </li>
          {/each}
        </ul>
      </section>
    {/each}
    {#if !res.near_available}<p class="scope">With the AI download, Shotseer also finds look-alikes (the same moment shot twice, the phone's copy of a camera shot).</p>{/if}
    {#each res.near as g, k (k)}
      <section class="group">
        <h2>Look-alikes <span class="num">{plural(g.shots.length, "photo")} · {Math.round(g.similarity * 100)}% alike</span>
          <button type="button" class="btn" onclick={() => keepBest(g.shots, g.best)} title="The best becomes a pick, the others rejects. Nothing is deleted.">Keep the best</button></h2>
        <Grid>{#each g.shots as s, i (s.id)}<span class="cell" class:best={i === g.best}><Tile shot={s} marks={marks.of(s)} onopen={() => (app.viewer = { list: g.shots, index: i })} oncontextmenu={(e) => shotMenu(e, s, g.shots)} /></span>{/each}</Grid>
      </section>
    {/each}
  </div>
{/if}

<style>
  .groups { padding: 6px 24px 24px; }
  .scope { padding: 0 24px; color: var(--muted); font-size: var(--step--1); }
  .group { margin-bottom: 18px; }
  .group h2 { font: 600 var(--step-0) var(--font-display); display: flex; gap: 10px; align-items: center; }
  .group h2 .num { color: var(--muted); font-weight: 400; font-size: var(--step--1); }
  ul { list-style: none; padding: 0; margin: 0; display: grid; gap: 6px; }
  li { display: grid; grid-template-columns: 64px 1fr auto; gap: 10px; align-items: center; }
  li img { width: 64px; height: 48px; object-fit: cover; border-radius: var(--r1); background: var(--well); }
  .path { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--step--1); }
  .place { display: block; color: var(--faint); }
  .cell { display: contents; }
  .cell.best :global(.tile) { outline: 2px solid var(--accent-text); outline-offset: 1px; }
</style>
