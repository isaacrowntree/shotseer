<script lang="ts">
  // People (ADR 0018): everyone found in the library, most photographed first; one person's
  // photos, and their faces for corrections (not this person, move to a new person, cover, name,
  // hide, merge, forget).
  import { app } from "../lib/state.svelte";
  import { say } from "../lib/messages.svelte";
  import { people, type FaceCard } from "../lib/people.svelte";
  import { commands } from "../lib/bindings";
  import { fmtN, os, plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import Icon from "../components/Icon.svelte";
  import type { Shot } from "../lib/types";
  let { person = null }: { person?: number | null } = $props();
  people.init();

  let showHidden = $state(false);
  let picked = $state<Set<number>>(new Set());
  const list = $derived(people.persons.filter((p) => showHidden || !p.person.hidden));
  const me = $derived(person == null ? null : people.persons.find((p) => p.person.id === person) ?? null);
  let tab = $state<"photos" | "faces">("photos");
  let shots = $state<Shot[] | null>(null);
  let faces = $state<FaceCard[] | null>(null);
  let chosen = $state<Set<number>>(new Set());
  let name = $state("");

  $effect(() => {
    const id = person;
    shots = null; faces = null; chosen = new Set(); tab = "photos";
    if (id == null) return;
    name = people.persons.find((p) => p.person.id === id)?.person.name ?? "";
    commands.peopleShots([id]).then((s) => { if (person === id) shots = s; }).catch((e) => say.fail("show this person's photos", e));
  });
  $effect(() => {
    const id = person;
    if (id == null || tab !== "faces") return;
    void people.persons; // reload after a correction
    commands.personFaces(id).then((f) => { if (person === id) faces = f; }).catch((e) => say.fail("show this person's faces", e));
  });

  const open = (id: number) => app.navigate({ kind: "people", person: id });
  function clickCard(e: MouseEvent, id: number) {
    if (e.metaKey || e.ctrlKey) {
      const s = new Set(picked);
      if (s.has(id)) s.delete(id); else s.add(id);
      picked = s;
    } else open(id);
  }
  /** `doing`: what it does, as it completes "Couldn't …" ("merge them"). */
  async function act(what: Promise<unknown>, done: string | undefined, doing: string) {
    try { await what; if (done) say.note(done); await people.refresh(); } catch (e) { say.fail(doing, e); }
  }
  const label = (id: number) => people.persons.find((p) => p.person.id === id)?.person.name ?? "this person";
  function merge() {
    const ids = [...picked].sort((a, b) => (people.persons.findIndex((p) => p.person.id === a) - people.persons.findIndex((p) => p.person.id === b)));
    act(commands.peopleMerge(ids), `Merged ${ids.length} people`, "merge them").then(() => (picked = new Set()));
  }
  function rename(e: SubmitEvent) {
    e.preventDefault();
    if (person != null) act(commands.personRename(person, name.trim() || null), undefined, "rename this person");
  }
  function forget() {
    if (person == null) return;
    const id = person;
    app.confirm = {
      title: `Forget ${label(id)}?`,
      body: "Their name, their faces and everything Siftshot knows about them are deleted from this library. Your photos aren't touched.",
      items: [], go: "Forget",
      onGo: () => act(commands.personForget(id), undefined, "forget this person").then(() => app.navigate({ kind: "people" })),
    };
  }
  function toggleFace(id: number) {
    const s = new Set(chosen);
    if (s.has(id)) s.delete(id); else s.add(id);
    chosen = s;
  }
  const busy = $derived(people.progress);
</script>

{#if !people.status}
  <div class="loading"><div class="spinner"></div>Loading people…</div>
{:else if !people.status.enabled}
  <div class="empty" id="people-off">
    <h2>People</h2>
    <p>Siftshot can recognise the people in your photos so you can see every shot of someone, or only your picks with them.
      It all happens on this computer; faces and names never leave it.</p>
    <button class="btn primary" type="button" id="people-turn-on" onclick={() => (app.settingsOpen = "normal")}>Turn on in Settings…</button>
  </div>
{:else if me}
  <div class="toolbar">
    <button class="btn ghost" type="button" onclick={() => app.navigate({ kind: "people" })}><Icon name="back" /> People</button>
    <form class="name" onsubmit={rename}>
      <input id="person-name" placeholder="Add a name" bind:value={name} aria-label="Name" onblur={() => { if ((me?.person.name ?? "") !== name.trim()) rename(new SubmitEvent("submit")); }} />
    </form>
    <span class="meta num">{plural(me.person.photos, "photo")}</span>
    <span class="spacer"></span>
    <div class="seg" role="group" aria-label="Show">
      <button type="button" aria-pressed={tab === "photos"} onclick={() => (tab = "photos")}>Photos</button>
      <button type="button" aria-pressed={tab === "faces"} id="person-faces-tab" onclick={() => (tab = "faces")}>Faces</button>
    </div>
    <button class="btn ghost" type="button" onclick={() => { people.setFilter([me.person.id]); app.showLibrary("photos"); }}
      title="Browse your days with only the shots they're in">Filter library</button>
    <button class="btn ghost" type="button" onclick={() => act(commands.personHide(me.person.id, !me.person.hidden), undefined, me.person.hidden ? "show this person" : "hide this person")}>{me.person.hidden ? "Show" : "Hide"}</button>
    <button class="btn ghost" type="button" id="person-forget" onclick={forget}>Forget…</button>
    {#if tab === "photos"}<Zoom />{/if}
  </div>
  {#if tab === "photos"}
    {#if !shots}<div class="loading"><div class="spinner"></div>Finding their photos…</div>
    {:else}<div class="days"><Grid>{#each shots as s, i (s.id + i)}<Tile shot={s} onopen={() => (app.viewer = { list: shots!, index: i })} />{/each}</Grid></div>{/if}
  {:else}
    <div class="facebar">
      <span class="meta">{chosen.size ? `${chosen.size} selected` : "Select faces that aren't them, or that belong together as someone else."}</span>
      <span class="spacer"></span>
      <button class="btn" type="button" id="faces-not" disabled={!chosen.size}
        onclick={() => act(commands.personNot(me.person.id, [...chosen]), `${plural(chosen.size, "face")} taken out`, "take the faces out").then(() => (chosen = new Set()))}>Not {me.person.name ?? "this person"}</button>
      <button class="btn" type="button" id="faces-split" disabled={!chosen.size}
        onclick={() => act(commands.peopleSplit([...chosen]), "Moved to a new person", "move the faces to a new person").then(() => (chosen = new Set()))}>Move to a new person</button>
      <button class="btn" type="button" disabled={chosen.size !== 1}
        onclick={() => act(commands.personCover(me.person.id, [...chosen][0]), "Cover photo set", "set the cover photo").then(() => (chosen = new Set()))}>Use as cover</button>
    </div>
    {#if !faces}<div class="loading"><div class="spinner"></div>Loading faces…</div>
    {:else}
      <div class="faces">
        {#each faces as f (f.id)}
          <button type="button" class="face" aria-pressed={chosen.has(f.id)} data-face={f.id} onclick={() => toggleFace(f.id)} title={f.photo.split(/[\\/]/).pop()}>
            <img src={f.image} alt="" />
          </button>
        {/each}
      </div>
    {/if}
  {/if}
{:else}
  <div class="toolbar">
    <h1>People</h1>
    <span class="meta num">{list.length === 1 ? "1 person" : `${fmtN(list.length)} people`}</span>
    {#if busy}<span class="meta num">Looking for faces {fmtN(busy[0])} / {fmtN(busy[1])}</span>{/if}
    <span class="spacer"></span>
    {#if picked.size > 1}<button class="btn primary" type="button" id="people-merge" onclick={merge}>Merge {picked.size} people</button>{/if}
    {#if picked.size}<button class="btn ghost" type="button" onclick={() => (picked = new Set())}>Clear selection</button>{/if}
    <label class="check"><input type="checkbox" bind:checked={showHidden} />Show hidden</label>
  </div>
  {#if people.status.note}<p class="note" id="people-note">{people.status.note}
    {#if !people.status.running}<button class="btn" type="button" onclick={() => app.comp.show()}>Install components</button>{/if}</p>{/if}
  {#if !list.length}
    <div class="empty"><h2>No people yet</h2><p>{busy ? "Siftshot is looking through your photos; people appear here as they're found." : "People appear here once someone is in at least two photos."}</p></div>
  {:else}
    <p class="hint">Click someone to see their photos. {os.mod}-click to pick several, then merge them if they're the same person.</p>
    <div class="grid" id="people-grid">
      {#each list as p (p.person.id)}
        <button type="button" class="card" class:hidden={p.person.hidden} aria-pressed={picked.has(p.person.id)} data-person={p.person.id}
          onclick={(e) => clickCard(e, p.person.id)}>
          {#if p.image}<img src={p.image} alt="" />{:else}<span class="ph"></span>{/if}
          <span class="n">{p.person.name ?? "Add a name"}</span>
          <span class="c num">{plural(p.person.photos, "photo")}</span>
        </button>
      {/each}
    </div>
  {/if}
{/if}

<style>
  .days { padding: 14px 24px 24px; }
  .hint { margin: 4px 24px 0; color: var(--muted); font-size: var(--step--1); }
  .note { margin: 8px 24px 0; display: flex; gap: 12px; align-items: center; color: var(--muted); }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(132px, 1fr)); gap: 14px; padding: 16px 24px 32px; }
  .card { display: grid; justify-items: center; gap: 6px; padding: 12px 6px; border: 0; border-radius: var(--r3); background: none; cursor: default; text-align: center; }
  .card:hover { background: var(--raised); }
  .card[aria-pressed="true"] { background: var(--raised); box-shadow: inset 0 0 0 2px var(--accent-text); }
  .card.hidden { opacity: 0.55; }
  .card img, .ph { width: 104px; height: 104px; border-radius: 50%; object-fit: cover; background: var(--well); }
  .n { font-weight: 600; max-width: 120px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .card .n:empty::before { content: "Add a name"; color: var(--faint); }
  .c { color: var(--muted); font-size: var(--step--1); }
  .name input { font: 600 var(--step-2) var(--font-display); background: none; border: 1px solid transparent; border-radius: var(--r2); color: var(--fg); padding: 2px 6px; width: 16ch; }
  .name input:hover, .name input:focus { border-color: var(--control-border); }
  .facebar { display: flex; align-items: center; gap: 8px; padding: 10px 24px; }
  .faces { display: grid; grid-template-columns: repeat(auto-fill, 96px); gap: 8px; padding: 6px 24px 32px; }
  .face { padding: 0; border: 0; border-radius: var(--r2); overflow: hidden; background: none; cursor: default; width: 96px; height: 96px; }
  .face img { width: 100%; height: 100%; display: block; }
  .face[aria-pressed="true"] { box-shadow: 0 0 0 3px var(--accent); }
</style>
