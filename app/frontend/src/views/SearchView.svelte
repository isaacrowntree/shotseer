<script lang="ts">
  // Stream G: the search box's results (J4-01, J4-06, J4-07, J4-10, G-X1). What was typed is read into
  // filters (chips) and words; what you wrote about photos comes first, grouped by day, then what the
  // pictures look like (the AI), strong matches apart from the rest.
  import { mark as perfMark } from "../lib/perf";
  import { onDestroy, onMount } from "svelte";
  import { moments, clock, clipsFound } from "../lib/moments.svelte"; // stream G2 (G-X5): clips open where they matched
  import { app } from "../lib/state.svelte";
  import { say, problemText } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys, targetIn } from "../lib/marks.svelte";
  import { useSelection } from "../lib/selection.svelte"; // stream A2 (named hunk): selection, D1
  import { commands } from "../lib/bindings";
  import { dayName, fmtN, os, plural } from "../lib/format";
  import { shotMenu } from "../lib/menu.svelte";
  import { offerRejects, rejectsAmong, trashRejects } from "../lib/rejects.svelte"; // rejects to the Trash from anywhere
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import PersonChip from "../components/PersonChip.svelte"; // stream PEOPLE
  import { people } from "../lib/people.svelte";
  import type { Searched, FoundShot, Shot } from "../lib/types";
  let { query }: { query: string } = $props();
  let res = $state<Searched | null>(null);
  let error = $state<string | null>(null);
  let more = $state(false);
  let shown = ""; // the query whose results are on screen (a re-run keeps them until the new ones arrive)
  $effect(() => {
    const q = query;
    void clipsFound.n; // clips became findable (G-X5): the same search runs again
    void app.rejectsMoved; // rejects went to the Trash or came back: the same search runs again
    if (q !== shown) { res = null; error = null; more = false; shown = q; }
    const stamp = marks.stamp();
    commands.search(q).then((r) => {
      if (q !== query) return;
      marks.settle(r.results.map((f) => f.shot), stamp);
      moments.clear();
      for (const f of r.results) if (f.at != null) moments.set(f.shot.view, f.at);
      res = r;
    }).catch((e) => { if (q === query) error = problemText(e, "search"); }); // only this query's error
  });
  onDestroy(() => moments.clear());
  /** A clip found by what's in it: a chip with the moment it opens at. */
  const momentOf = (f: FoundShot) => (f.at != null ? { text: `▶ ${clock(f.at)}`, title: `Opens at ${clock(f.at)}, where it matched` } : null);
  const keep = (f: FoundShot) => people.matches(f.shot); // stream PEOPLE: person filter
  const matched = $derived(res ? res.results.filter((f) => f.band === "Match" && keep(f)) : []);
  const looks = $derived(res ? res.results.filter((f) => f.band === "Looks" && keep(f)) : []);
  const maybe = $derived(res ? res.results.filter((f) => f.band === "More" && keep(f)) : []);
  /** Every shot shown, in display order: the selection and the loupe walk this list. */
  const shots = $derived<Shot[]>([...matched, ...looks, ...(more ? maybe : [])].map((f) => f.shot));
  const sel = useSelection(() => shots);
  // Rejects to the Trash: the rejects among the results shown.
  const rejects = $derived(rejectsAmong(shots));
  const scope = () => ({ shots: rejects, where: `in the results for “${query}”` });
  onMount(() => offerRejects(scope));
  // Flags, stars and labels work here as in a day, in the grid and the loupe (R18).
  onMount(() => bind(markKeys(targetIn(() => shots))));
  $effect(() => { if (res) perfMark("view:search", { shots: res.results.length }); }); // perf trace (lib/perf.ts)

  /** What you wrote, newest day first, a heading per day that opens it (J4-07). */
  const days = $derived.by(() => {
    const by = new Map<string, FoundShot[]>();
    for (const f of [...matched].reverse()) {
      const dir = f.shot.thumb.replace(/[\\/][^\\/]*$/, "");
      const key = dir.split(/[\\/]/).slice(-2).join("/");
      by.set(key, [...(by.get(key) ?? []), f]);
    }
    return [...by.entries()].map(([key, list]) => {
      // A segment folder ("01 Ceremony") sits under its day.
      const parts = key.split("/");
      const day = /^\d{4}-\d{2}-\d{2}/.test(parts[1] ?? "") ? parts[1] : parts[0];
      const seg = day === parts[1] ? "" : parts[1];
      const n = dayName(day);
      return { key, title: n.iso ? `${n.date}${n.event ? ` · ${n.event}` : ""}${seg ? ` · ${seg}` : ""}` : key, list };
    });
  });
  const WHY: Record<string, string> = { Folder: "day name", FileName: "file name", Keyword: "keyword", Caption: "caption", Place: "place", TextInPhoto: "text in the photo" };
  const whyOf = (f: FoundShot) => f.why.map((w) => WHY[w] ?? w).join(", ");
  /** Run the search again without one part (a chip's ×). */
  function drop(said: string) {
    const rest = query.replace(said, " ").replace(/\s*,\s*,/g, ",").replace(/\s+/g, " ").replace(/^[\s,]+|[\s,]+$/g, "");
    if (rest) app.search(rest); else app.showLibrary("photos");
  }
  async function saveAsCollection() {
    if (!res) return;
    try {
      const c = await commands.collectionSave({ id: "", name: query, query: res.query });
      say.note(`Saved “${c.name}” as a smart collection`, { label: "Show", run: () => app.showCollections(c.id) });
    } catch (e) { say.fail("save the smart collection", e); }
  }
  const partial = $derived(res && res.ai !== "off" && res.analysed < res.photos);
  const nothing = $derived(res && !matched.length && !looks.length && !maybe.length);
</script>

<div class="toolbar">
  <h1>“{query}”</h1>
  {#if res}
    <span class="meta num" id="search-count">{plural(matched.length + looks.length, "photo")}{maybe.length ? ` · ${fmtN(maybe.length)} more might match` : ""}</span>
  {/if}
  <span class="spacer"></span>
  {#if rejects.length}<button class="btn ghost" id="search-trash-rejects" type="button" onclick={() => trashRejects(scope())}>Move {plural(rejects.length, "reject")} to {os.trash}…</button>{/if}
  {#if res && !nothing}<button type="button" id="search-save" onclick={saveAsCollection}>Save as smart collection…</button>{/if}
  <PersonChip /><Zoom />
</div>
{#if res?.understood.length}
  <div class="chips" id="search-chips" aria-label="How the search was read">
    {#each res.understood as u (u.said + u.label)}
      <span class="chip" title={`From “${u.said}”`}>{u.label}<button type="button" aria-label={`Search without ${u.label}`} onclick={() => drop(u.said)}>×</button></span>
    {/each}
    {#if res.query.words}<span class="words">and “{res.query.words}”</span>{/if}
  </div>
{/if}
{#if error}<div class="empty"><h2>Search isn't available</h2><p>{error}</p><button class="btn primary" type="button" onclick={() => app.back()}>Back</button></div>
{:else if !res}<div class="loading"><div class="spinner"></div>Searching your library…</div>
{:else}
  <p class="scope" id="search-scope">
    Searched {plural(res.photos, "photo")} in Photos{#if res.clips}{" "}and {plural(res.clips, "clip")}{/if}{#if res.query.words}: day names, file names, keywords, captions, places{#if res.text_reader}, text in photos{/if}{/if}{#if res.query.text && res.ai !== "off"}, and what pictures look like{/if}.
    {#if res.query.words && !res.text_reader}<span id="search-no-reader">Text in photos isn't read on this computer.</span>{/if}
    {#if partial}<strong id="search-partial">{fmtN(res.analysed)} of {fmtN(res.photos)} are analysed so far; the rest are still being analysed, so look-alikes may be missing.</strong>{/if}
    {#if res.query.text && res.ai === "off"}<button type="button" class="link" onclick={() => app.comp.show()}>Install the AI to also find what's in photos</button>{/if}
  </p>
  {#if nothing}
    <div class="empty" id="search-empty"><h2>Nothing found</h2>
      <p>{res.ai === "off" ? "No day, file, keyword or caption has those words. With the AI download, Shotseer also finds what's in the photos." : res.analysed ? "Try other words: a place, an event, “red car”, “kids on the beach”." : "Shotseer is still analysing your library; search by look works on analysed photos."}</p>
    </div>
  {/if}
  <div class="days">
    {#each days as d (d.key)}
      <section class="group">
        <h2><button type="button" class="link" onclick={() => app.showDayOf(d.list[0].shot)} title="Open this day">{d.title}</button> <span class="num">{d.list.length}</span></h2>
        <Grid select label={`Photos for “${query}”, ${d.title}`}>
          {#each d.list as f (f.shot.id)}<span class="cell" title={whyOf(f) ? `Found in the ${whyOf(f)}` : ""}><Tile shot={f.shot} {sel} marks={marks.of(f.shot)} oncontextmenu={(e) => shotMenu(e, f.shot, shots)} /></span>{/each}
        </Grid>
      </section>
    {/each}
    {#if looks.length}
      <section class="group" id="search-looks">
        <h2>{res.ai === "tags" ? `Tagged “${res.query.text}”` : "Looks like it"} <span class="num">{looks.length}</span></h2>
        <Grid select label={`Looks like “${query}”`}>{#each looks as f, i (f.shot.id + i)}<Tile shot={f.shot} {sel} marks={marks.of(f.shot)} reason={momentOf(f)} oncontextmenu={(e) => shotMenu(e, f.shot, shots)} />{/each}</Grid>
      </section>
    {/if}
    {#if maybe.length}
      <section class="group">
        {#if more}
          <h2>Might match <span class="num">{maybe.length}</span></h2>
          <Grid select label={`Might match “${query}”`}>{#each maybe as f, i (f.shot.id + i)}<Tile shot={f.shot} {sel} marks={marks.of(f.shot)} reason={momentOf(f)} oncontextmenu={(e) => shotMenu(e, f.shot, shots)} />{/each}</Grid>
        {:else}<button type="button" id="search-more" onclick={() => (more = true)}>Show {plural(maybe.length, "photo")} that might match</button>{/if}
      </section>
    {/if}
  </div>
{/if}
<style>
  .days { padding: 6px 24px 24px; }
  .group { margin-bottom: 18px; }
  .group h2 { font: 600 var(--step-0) var(--font-display); margin: 10px 0 8px; display: flex; gap: 8px; align-items: baseline; }
  .group h2 .num { color: var(--muted); font-weight: 400; font-size: var(--step--1); }
  .cell { display: contents; }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; padding: 0 24px 6px; align-items: center; }
  .chip { display: inline-flex; align-items: center; gap: 2px; padding: 2px 4px 2px 9px; border-radius: 99px; background: var(--raised); border: 1px solid var(--line); font-size: var(--step--1); }
  .chip button { border: 0; background: none; color: var(--muted); width: 22px; height: 22px; border-radius: 99px; }
  .chip button:hover { color: var(--fg); background: var(--well); }
  .words { color: var(--muted); font-size: var(--step--1); }
  .scope { padding: 0 24px; margin: 4px 0 0; color: var(--muted); font-size: var(--step--1); }
  .scope strong { display: block; font-weight: 500; color: var(--fg); margin-top: 4px; }
</style>
