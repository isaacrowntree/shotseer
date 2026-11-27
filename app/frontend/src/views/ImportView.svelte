<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { app } from "../lib/state.svelte";
  import { chipPath, dayName, fmtN, plural, shortPath } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import { useSelection } from "../lib/selection.svelte"; // stream A2 (named hunk): selection, D1
  import type { Shot } from "../lib/types";

  const imp = $derived(app.imp!);
  const p = $derived(imp.preview);
  const keep = (s: Shot) => imp.filter === "all" || (imp.filter === "new" ? s.status === "new" : s.status !== "new");
  const sections = $derived.by(() => {
    if (!p) return [];
    const out: { day: string; shots: Shot[]; newIds: string[]; folder: string; exists: boolean; targets: string[]; video: string; videoExists: boolean }[] = [];
    for (const d of p.days) {
      const shots = d.shots.filter(keep);
      if (!shots.length) continue;
      const targets = [...new Set(shots.filter((s) => s.target).map((s) => s.target!))];
      out.push({ day: d.day, shots, newIds: shots.filter((s) => s.status === "new").map((s) => s.id), folder: d.folder || "", exists: d.folder_exists, targets, video: d.video_folder || "", videoExists: d.video_folder_exists });
    }
    return out;
  });
  const flat = $derived(sections.flatMap((s) => s.shots));
  const sel = useSelection(() => flat);
  const flows = $derived((["photos", "videos"] as const).filter((st) => imp.work[st].enabled && imp.work[st].dest));
  const filters = [["all", "All"], ["new", "New"], ["imported", "Already in library"]] as const;
  $effect(() => { if (p) perfMark("view:import", { shots: p.total_shots }); }); // perf trace (lib/perf.ts)
</script>

<div class="toolbar">
  <h1>{p?.card.label ?? imp.card.label}</h1>
  {#if p}<span class="meta num">{fmtN(p.total_shots)} shots · {fmtN(p.new_shots)} new</span>{/if}
  {#if flows.length}
    <span class="flow"><span class="arrow" aria-hidden="true">→</span>
      {#each flows as st (st)}
        <span class="flow-dest" title={imp.work[st].dest}><b>{st === "photos" ? "Photos" : "Videos"}</b> {shortPath(imp.work[st].dest!)}{#if imp.work[st].backup}<span class="flow-backup">{" + "}{shortPath(imp.work[st].backup!)}</span>{/if}</span>
      {/each}
    </span>
  {/if}
  <span class="spacer"></span>
  <div class="seg" role="group" aria-label="Show">
    {#each filters as [v, t] (v)}<button type="button" aria-pressed={imp.filter === v} onclick={() => (imp.filter = v)}>{t}</button>{/each}
  </div>
  <Zoom />
</div>

{#if p && imp.error}
  <p class="banner-err" role="alert">Couldn't refresh this card: {imp.error}. What's shown may be out of date.</p>
{/if}
{#if !p}
  {#if imp.error}
    <div class="empty"><h2>Couldn't read this card</h2><p>{imp.error}</p></div>
  {:else}
    <div class="loading"><div class="spinner"></div>Reading the card…</div>
  {/if}
{:else if !sections.length}
  <div class="empty"><h2>{imp.filter === "new" ? "Nothing new on this card" : "Nothing to show"}</h2>
    <p id="import-verdict">{imp.filter !== "new" ? "Try another filter." : p.verdict.safe ? "Every photo and clip on this card is in your library. It's safe to format it in the camera." : p.verdict.text}</p></div>
{:else}
  <div class="days">
    {#each sections as sec (sec.day)}
      {@const nSel = sec.newIds.filter((id) => imp.sel?.has(id)).length}
      <section class="day">
        <header class="day-head">
          {#if sec.newIds.length}
            <span class="pick day-pick" role="checkbox" tabindex="0" aria-label={`Import all new shots from ${sec.day}`}
              aria-checked={nSel === sec.newIds.length ? "true" : nSel ? "mixed" : "false"}
              onclick={() => app.setDay(sec.newIds, nSel !== sec.newIds.length)}
              onkeydown={(e) => { if (e.key === " " || e.key === "Enter") { e.preventDefault(); app.setDay(sec.newIds, nSel !== sec.newIds.length); } }}></span>
          {/if}
          <h2>{dayName(sec.day).date}</h2>
          <span class="meta">{plural(sec.shots.length, "shot")}{sec.newIds.length && sec.newIds.length !== sec.shots.length ? ` · ${fmtN(sec.newIds.length)} new` : ""}{!sec.newIds.length ? " · already in library" : ""}</span>
          {#if sec.newIds.length && (sec.folder || sec.video)}
            <div class="dests">
              {#if sec.folder}
                <div class="dest"><span class="dest-kind">Photos</span>
                  {#if sec.exists}
                    <span class="dest-chip" title="This day already has a folder in your library"><b>→ </b>{sec.folder}</span>
                  {:else}
                    <input class="shoot-name" type="text" id={`name-${sec.day}`} placeholder="Name (optional)" maxlength="80" spellcheck="false"
                      aria-label={`Photo folder name for ${sec.day}`} bind:value={imp.names[sec.day]} />
                    <span class="dest-chip"><b>→ </b><span class="chip-path">{chipPath(sec.folder, imp.names[sec.day])}</span></span>
                  {/if}
                </div>
              {/if}
              {#if sec.video}
                <div class="dest"><span class="dest-kind">Videos</span>
                  {#if sec.videoExists}
                    <span class="dest-chip" title="This day already has a video folder"><b>→ </b>{sec.video}</span>
                  {:else}
                    <input class="shoot-name video" type="text" id={`vname-${sec.day}`} placeholder="Event - Place" maxlength="100" spellcheck="false"
                      title="Videos need more than a date: e.g. Beach Wedding - Byron Bay"
                      aria-label={`Video folder name for ${sec.day}`} bind:value={imp.videoNames[sec.day]} />
                    <span class="dest-chip"><b>→ </b><span class="chip-path">{chipPath(sec.video, imp.videoNames[sec.day])}</span></span>
                  {/if}
                </div>
              {/if}
            </div>
          {/if}
        </header>
        <Grid select label={`Shots on ${sec.day}`}>
          {#each sec.shots as s (s.id)}
            <Tile shot={s} {sel} dim={s.status !== "new"}
              pick={s.status === "new" ? { on: imp.sel?.has(s.id) ?? false, toggle: () => app.toggleShot(s.id) } : null} />
          {/each}
        </Grid>
      </section>
    {/each}
  </div>
{/if}

<style>
  .banner-err { margin: 0 24px 8px; padding: 8px 12px; border-radius: 8px; background: var(--well); color: var(--danger, oklch(0.65 0.2 25)); }
  .days { padding: 4px 24px 48px; }
  .day { content-visibility: auto; contain-intrinsic-size: auto 600px; }
  .day-head { position: sticky; top: 63px; z-index: 2; display: flex; align-items: baseline; gap: 12px; flex-wrap: wrap; padding: 18px 0 10px; background: linear-gradient(var(--bg) 70%, transparent); }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .meta { color: var(--muted); font-variant-numeric: tabular-nums; }
  .dest-chip { font: 400 var(--step--1) var(--font-mono); color: var(--muted); background: var(--well); padding: 2px 8px; border-radius: 99px; }
  .dest-chip b { color: var(--accent); font-weight: 600; }
  .dests { display: grid; gap: 6px; flex-basis: 100%; }
  .dest { display: flex; align-items: baseline; gap: 10px; flex-wrap: wrap; min-width: 0; }
  .dest-kind { width: 4.5rem; color: var(--muted); font-size: var(--step--1); }
  .shoot-name.video { width: 22rem; }
  .shoot-name.video:placeholder-shown { border-color: var(--accent); }
  .shoot-name { min-width: 0; width: 15rem; padding: 4px 8px; border-radius: 6px; border: 1px dashed var(--line); background: transparent; color: var(--fg); }
  .shoot-name:hover { border-color: var(--faint); }
  .shoot-name:focus { border-style: solid; border-color: var(--accent); outline: none; background: var(--well); }
  .shoot-name::placeholder { color: var(--faint); }
  .pick { width: 20px; height: 20px; border-radius: 5px; border: 1.5px solid var(--muted); background: var(--well); display: grid; place-items: center; cursor: default; align-self: center; }
  .pick[aria-checked="true"], .pick[aria-checked="mixed"] { background: var(--accent); border-color: var(--accent); }
  .pick[aria-checked="true"]::after { content: ""; width: 10px; height: 5px; border: 2px solid var(--accent-ink); border-top: 0; border-right: 0; transform: translateY(-1px) rotate(-45deg); }
  .pick[aria-checked="mixed"]::after { content: ""; width: 9px; height: 2px; background: var(--accent-ink); }
  .flow { display: flex; align-items: center; gap: 10px; min-width: 0; color: var(--muted); font-size: var(--step--1); }
  .arrow { color: var(--accent); font-weight: 700; }
  .flow-dest { white-space: nowrap; font-family: var(--font-mono); }
  .flow-dest b { font-family: var(--font-ui); color: var(--fg); font-weight: 600; }
  .flow-backup { color: var(--faint); }
</style>
