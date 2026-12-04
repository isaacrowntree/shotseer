<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { app } from "../lib/state.svelte";
  import { chipPath, dayName, fmtBytes, fmtN, platform, plural, shortPath, store } from "../lib/format";
  import { shotsWords } from "../lib/state.svelte";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import { useSelection } from "../lib/selection.svelte"; // stream A2 (named hunk): selection, D1
  import type { Shot } from "../lib/types";
  import type { VerdictLevel } from "../lib/bindings";

  /** The card's verdict as its chip says it; one word per level (TypeScript fails on a missing one). */
  const VERDICT_CHIP: Record<VerdictLevel, string> = { Safe: "Safe to format", OneCopy: "One copy only", Empty: "Empty card", NotSafe: "Not safe to format" };
  import KeyHints from "../components/KeyHints.svelte"; // stream F (J13-09)
  import { setContext } from "svelte";
  import { usualKind } from "../lib/announce";
  import Moment, { type MomentStat } from "../components/Moment.svelte"; // Safelight: the import's end is a moment
  import type { ImportDone } from "../lib/types";

  const imp = $derived(app.imp!);
  const p = $derived(imp.preview);
  const keep = (s: Shot) => imp.filter === "all" || (imp.filter === "new" ? s.status === "new" : s.status !== "new");
  // Stream SAFE-CARD: photos and clips, never "shots" or files (D10).
  const count = (shots: Shot[]) => shotsWords(shots.filter((x) => x.stream === "photos").length, shots.filter((x) => x.stream === "videos").length);
  const all = $derived(p ? p.days.flatMap((d) => d.shots) : []);
  const usual = $derived(usualKind(all));
  setContext("usual-kind", () => usual); // stream F: tiles badge only the unusual format
  const fresh = $derived(all.filter((x) => x.status === "new"));
  const gone = $derived(all.filter((x) => x.status === "gone").length);
  const verdict = $derived(imp.done?.verdict ?? p?.verdict ?? null);
  // M15: on a Mac, Photos or Image Capture may open on every card; say how to stop that, once.
  let tipGone = $state(store.get("tip-photos-autoopen", false));
  const tip = $derived(platform === "mac" && !tipGone);
  // J2-18: shots after midnight that belong to the day before (the day starts at 4 am, say).
  const rolled = (day: string, shots: Shot[]) => shots.filter((x) => x.taken.slice(0, 10) !== day).length;
  const startHour = $derived(app.settings?.day_starts_at_hour ?? 0);
  // B2: why a dimmed tile isn't new, on the tile.
  const REASONS: Record<string, { text: string; title: string }> = {
    imported: { text: "In library", title: "Imported before: it's in your library" },
    duplicate: { text: "Duplicate", title: "The same photo or clip is already in your library (another name or card)" },
    gone: { text: "Deleted from library", title: "Imported before, then deleted from your library: tick it to import it again" },
    off: { text: "Not importing", title: "Its stream (Photos or Videos) is switched off for this import" },
    companion: { text: "Left on card", title: "A companion file you chose not to import (RAW only, no XML)" },
  };
  const sections = $derived.by(() => {
    if (!p) return [];
    const out: { day: string; shots: Shot[]; newIds: string[]; folder: string; exists: boolean; targets: string[]; video: string; videoExists: boolean }[] = [];
    for (const d of p.days) {
      const shots = d.shots.filter(keep);
      if (!shots.length) continue;
      const targets = [...new Set(shots.filter((s) => s.target).map((s) => s.target!))];
      out.push({ day: d.day, shots, newIds: shots.filter((s) => s.status === "new" || s.status === "gone").map((s) => s.id), folder: d.folder || "", exists: d.folder_exists, targets, video: d.video_folder || "", videoExists: d.video_folder_exists });
    }
    return out;
  });
  const flat = $derived(sections.flatMap((s) => s.shots));
  const sel = useSelection(() => flat);
  const flows = $derived((["photos", "videos"] as const).filter((st) => imp.work[st].enabled && imp.work[st].dest));
  const filters = [["all", "All"], ["new", "New"], ["imported", "Already in library"]] as const;
  $effect(() => { if (p) perfMark("view:import", { shots: p.total_shots }); }); // perf trace (lib/perf.ts)
  // Stream F (J13-04): the day headings stick right under the toolbar, however tall larger text makes it.
  let toolbarH = $state(63);
  $effect(() => { document.getElementById("main")?.style.setProperty("--day-head-top", `${toolbarH}px`); });

  // ---- Safelight: the import's end is a moment (a card pinned over the page, not a toast). The
  // Inspector keeps the details (failed files, each day); this says what happened and the next step.
  const done = $derived(app.importMoment());
  /** "38.4 GB" → value and unit, so the number is big and the unit small (one unit style: fmtBytes). */
  const sized = (b: number) => { const [v, u] = fmtBytes(b).split(" "); return { value: v, unit: u }; };
  const notCopied = (d: ImportDone) => d.failures.filter((f) => f.stage === "NotCopied").length;
  /** Celebrate only what earned it: a check for a clean import, nothing for one that stopped or lost files. */
  const clean = (d: ImportDone) => !d.cancelled && !d.stopped && !notCopied(d);
  function headline(d: ImportDone) {
    if (d.cancelled) return "Import cancelled.";
    if (d.stopped) return "The import stopped early.";
    if (notCopied(d)) return `${plural(notCopied(d), "file")} didn't copy.`;
    if (d.verdict.level === "Safe") return "Your card is safe to format.";
    if (d.verdict.level === "OneCopy") return "Imported. One copy so far.";
    return "Imported.";
  }
  function doneStats(d: ImportDone): MomentStat[] {
    const out: MomentStat[] = [];
    if (d.photos) out.push({ value: fmtN(d.photos), label: d.photos === 1 ? "photo" : "photos" });
    if (d.clips) out.push({ value: fmtN(d.clips), label: d.clips === 1 ? "clip" : "clips" });
    if (d.bytes) out.push({ ...sized(d.bytes), label: "copied" });
    if (d.verified) out.push({ value: fmtN(d.verified), label: d.verified === 1 ? "file verified" : "files verified", tone: "ok" });
    if (d.backed_up) out.push({ value: fmtN(d.backed_up), label: "backed up", tone: "ok" });
    if (d.failures.length) out.push({ value: fmtN(d.failures.length), label: "didn't make it", tone: notCopied(d) ? "danger" : "warn" });
    return out;
  }
  /** Leftovers still holding the card back (proxies, WAV…): a calm note under the moment, never red. */
  const leftovers = $derived(!!p?.leftovers.some((g) => !g.accepted));
  /** The moment's sentence: what the numbers can't say (how safe the copies are, what to do next);
   *  never the counts again. What's still on the card goes in the note: it isn't this import's failure. */
  function doneBody(d: ImportDone) {
    if (d.stopped) return d.stopped;
    if (d.cancelled) return "Stopped when you asked. What copied stays in your library; import again for the rest.";
    if (notCopied(d)) return "What did copy is in your library. The panel on the right lists the rest, with what to do.";
    if (d.photos && d.backed_up) return d.verified ? "Two copies of every photo, each checked against the card." : "Two copies of every photo: the library and the backup.";
    return d.verified ? "Every copy checked against the card." : "Copied to your library, size-checked (verification is off).";
  }
  // Clips copied into a Videos library with no backup folder have one copy: said plainly.
  const clipsOneCopy = (d: ImportDone) => d.clips > 0 && !imp.work.videos.backup;
  const firstPhotos = (d: ImportDone) => d.days.findIndex((x) => x.stream === "photos");
  const closeMoment = () => app.closeImportMoment();
  function showLeftovers() {
    closeMoment();
    document.getElementById("leftovers")?.scrollIntoView({ block: "start" });
    (document.querySelector("#leftovers details summary") as HTMLElement | null)?.focus();
  }
</script>

<div class="toolbar" bind:offsetHeight={toolbarH}>
  <h1>{p?.card.label ?? imp.card.label}</h1>
  {#if p}<span class="meta num">{count(all)} · {fresh.length ? `${count(fresh)} new` : "nothing new"}</span>{/if}
  {#if verdict && !imp.removed}<span class="chip-verdict {verdict.level}" id="verdict-chip" title={verdict.text}>{VERDICT_CHIP[verdict.level]}</span>{/if}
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

{#if imp.removed}
  <p class="banner" role="status" id="removed-banner">{imp.ejected ?? "The card was taken out. Insert it again to continue; what's below is how it looked."}</p>
{/if}
{#if tip && p}
  <p class="banner tip" id="autoopen-tip">If Photos or Image Capture opens whenever you insert a card: open Image Capture, select the card, and set "Connecting this device opens" to "No application".
    <button class="btn ghost" type="button" onclick={() => { tipGone = true; store.set("tip-photos-autoopen", true); }}>Got it</button></p>
{/if}
{#if p && imp.error}
  <p class="banner-err" role="alert">Couldn't refresh this card: {imp.error}. What's shown may be out of date.</p>
{/if}
{#if done}
  {@const d = done}
  {@const cull = firstPhotos(d)}
  <Moment id="import-moment" pinned onclose={closeMoment} icon={!clean(d) ? "none" : d.verdict.level === "Safe" ? "safe" : "done"} headline={headline(d)}
    body={doneBody(d)} stats={doneStats(d)}>
    {#snippet note()}
      {#if clipsOneCopy(d)}<p id="import-clips-one-copy">Your {plural(d.clips, "clip")} {d.clips === 1 ? "has" : "have"} one copy, in the library: Videos has no backup folder.</p>{/if}
      {#if d.verdict.level === "NotSafe" && !d.stopped}<p id="import-leftover-note">{d.verdict.text}{#if leftovers}{" "}<button class="link" type="button" onclick={showLeftovers}>See what's left on the card</button>{/if}</p>{/if}
      {#if d.eject_note}<p>{d.eject_note}</p>{/if}
      {#if d.ejected}<p>The card is ejected: you can take it out.</p>{/if}
    {/snippet}
    {#if d.days.length}
      <button class="btn primary big" type="button" id="import-start-culling" onclick={() => { closeMoment(); app.showImported(d, Math.max(0, cull)); }}>{cull >= 0 ? "Start culling" : "Show the clips"}</button>
    {/if}
    {#if !imp.removed && !d.ejected}<button class="btn big" type="button" id="import-eject" onclick={() => app.ejectCard(imp.card)}>Eject card</button>{/if}
    <button class="btn ghost big" type="button" id="import-moment-close" onclick={closeMoment}>Close</button>
  </Moment>
{/if}
{#if !p}
  {#if imp.error}
    <div class="empty"><h2>Couldn't read this card</h2><p>{imp.error}</p><button class="btn primary" type="button" onclick={() => app.loadPreview(true)}>Try again</button></div>
  {:else}
    <div class="loading"><div class="spinner"></div>Reading the card…</div>
  {/if}
{:else if !sections.length}
  {#if !done}<!-- after an import, the moment above says it -->
  <div class="empty"><h2>{!all.length ? "Nothing on this card to import" : imp.filter === "new" ? "Nothing new on this card" : "Nothing to show"}</h2>
    <p>{!all.length || imp.filter === "new" ? p.verdict.text : "Nothing here matches this filter."}</p>
    {#if all.length && imp.filter !== "all"}<button class="btn primary" type="button" onclick={() => (imp.filter = "all")}>Show everything on the card</button>
    {:else if !imp.removed}<button class="btn primary" type="button" onclick={() => app.ejectCard(imp.card)}>Eject the card</button>{/if}</div>
  {/if}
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
          <span class="meta">{count(sec.shots)}{sec.newIds.length && sec.newIds.length !== sec.shots.length ? ` · ${fmtN(sec.newIds.length)} new` : ""}{!sec.newIds.length ? " · already in library" : ""}{sec.shots.some((x) => x.status === "gone") ? ` · ${fmtN(sec.shots.filter((x) => x.status === "gone").length)} deleted from your library since (tick to import again)` : ""}</span>
          {#if rolled(sec.day, sec.shots)}
            <span class="meta rolled">Includes {plural(rolled(sec.day, sec.shots), "shot")} after midnight (the day starts at {startHour}:00 · Settings)</span>
          {/if}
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
                    <span class="hint">Split it into segments (01 Ceremony…) later, from the day in your library.</span>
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
            <Tile shot={s} {sel} dim={s.status !== "new"} reason={REASONS[s.status] ?? null}
              pick={s.status === "new" || s.status === "gone" ? { on: imp.sel?.has(s.id) ?? false, toggle: () => app.toggleShot(s.id) } : null} />
          {/each}
        </Grid>
      </section>
    {/each}
    <!-- Stream F (J13-09): how to tick and untick without the mouse, on screen. -->
    <KeyHints class="import-keys" items={["move", "import-toggle", ["open", 1], "help"]} />
  </div>
{/if}
{#if p && p.leftovers.length}
  <!-- Everything else on the card (J2-04, J11-10): formatting deletes these too. -->
  <section class="leftovers" id="leftovers" aria-labelledby="leftovers-h">
    <h2 id="leftovers-h">On the card but not imported</h2>
    <p class="meta">Siftshot doesn't import these. Formatting the card deletes them: copy them yourself, or tick "I don't need these".</p>
    {#each p.leftovers as g (g.key)}
      <details class="left-group" data-group={g.key}>
        <summary><b>{g.label}</b> <span class="meta num">{g.key === "unreadable" ? plural(g.files, "item") : `${plural(g.files, "file")} · ${fmtBytes(g.bytes)}`}</span>
          <label class="check"><input type="checkbox" checked={g.accepted} disabled={!!imp.progress || imp.removed} onchange={(e) => app.acceptLeftovers(g.key, (e.currentTarget as HTMLInputElement).checked)} />I don't need these</label></summary>
        <ul>{#each g.paths as f (f)}<li>{f}</li>{/each}{#if g.files > g.paths.length}<li>…and {fmtN(g.files - g.paths.length)} more</li>{/if}</ul>
      </details>
    {/each}
  </section>
{/if}

<style>
  .days :global(.import-keys) { position: sticky; bottom: 0; z-index: 3; margin: 24px -24px 0; padding: 8px 24px; background: var(--bg); border-top: 1px solid var(--line); }
  .banner { margin: 0 24px 8px; padding: 8px 12px; border-radius: var(--r2); background: var(--well); font-weight: 600; }
  .banner.tip { font-weight: 400; color: var(--muted); display: flex; gap: 12px; align-items: center; }
  .chip-verdict { font-size: var(--step--1); font-weight: 600; padding: 2px 8px; border-radius: 99px; background: var(--well); color: var(--danger, oklch(0.65 0.2 25)); white-space: nowrap; }
  .chip-verdict.Safe { color: var(--ok); }
  .chip-verdict.OneCopy { color: var(--warn); }
  .chip-verdict.Empty { color: var(--muted); }
  .leftovers { padding: 0 24px 48px; display: grid; gap: 8px; }
  .leftovers h2 { margin-top: 8px; }
  .left-group summary { display: flex; flex-wrap: wrap; gap: 10px; align-items: baseline; cursor: default; }
  .left-group ul { margin: 4px 0; padding-left: 18px; font: 400 var(--step--1) var(--font-mono); color: var(--muted); max-height: 30vh; overflow: auto; }
  .banner-err { margin: 0 24px 8px; padding: 8px 12px; border-radius: var(--r2); background: var(--well); color: var(--danger, oklch(0.65 0.2 25)); }
  .days { padding: 4px 24px 48px; }
  /* No content-visibility on .day: WebKitGTK left whole days blank while scrolling. */
  .day-head { position: sticky; top: var(--day-head-top, 63px); z-index: 2; display: flex; align-items: baseline; gap: 12px; flex-wrap: wrap; padding: 18px 0 10px; background: linear-gradient(var(--bg) 70%, transparent); }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .meta { color: var(--muted); font-variant-numeric: tabular-nums; }
  .dest-chip { font: 400 var(--step--1) var(--font-mono); color: var(--muted); background: var(--well); padding: 2px 8px; border-radius: 99px; }
  .dest-chip b { color: var(--accent-text); font-weight: 600; }
  .dests { display: grid; gap: 6px; flex-basis: 100%; }
  .dest { display: flex; align-items: baseline; gap: 10px; flex-wrap: wrap; min-width: 0; }
  .dest-kind { width: 4.5rem; color: var(--muted); font-size: var(--step--1); }
  .shoot-name.video { width: 22rem; }
  .shoot-name.video:placeholder-shown { border-color: var(--accent-text); }
  .shoot-name { min-width: 0; width: 15rem; padding: 4px 8px; border-radius: var(--r2); border: 1px dashed var(--line); background: transparent; color: var(--fg); }
  .shoot-name:hover { border-color: var(--faint); }
  .shoot-name:focus { border-style: solid; border-color: var(--accent-text); background: var(--well); }
  .shoot-name::placeholder { color: var(--faint); }
  .pick { width: 20px; height: 20px; border-radius: var(--r2); border: 1.5px solid var(--muted); background: var(--well); display: grid; place-items: center; cursor: default; align-self: center; }
  .pick[aria-checked="true"], .pick[aria-checked="mixed"] { background: var(--accent); border-color: var(--accent-text); }
  .pick[aria-checked="true"]::after { content: ""; width: 10px; height: 5px; border: 2px solid var(--accent-ink); border-top: 0; border-right: 0; transform: translateY(-1px) rotate(-45deg); }
  .pick[aria-checked="mixed"]::after { content: ""; width: 9px; height: 2px; background: var(--accent-ink); }
  .flow { display: flex; align-items: center; gap: 10px; min-width: 0; color: var(--muted); font-size: var(--step--1); }
  .arrow { color: var(--accent-text); font-weight: 700; }
  .flow-dest { white-space: nowrap; font-family: var(--font-mono); }
  .flow-dest b { font-family: var(--font-ui); color: var(--fg); font-weight: 600; }
  .flow-backup { color: var(--faint); }
</style>
