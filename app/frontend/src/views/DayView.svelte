<script lang="ts">
  import { mark as perfMark } from "../lib/perf";
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { bind, run } from "../lib/keys";
  import { undo } from "../lib/undo";
  import KeyHints from "../components/KeyHints.svelte";
  import { commands, events } from "../lib/bindings";
  import { dayName, fmtN, kbd, plural } from "../lib/format";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import Icon from "../components/Icon.svelte";
  import SegmentName from "../components/SegmentName.svelte";
  import type { Cull, LibDay, Segment, Shot, Stream } from "../lib/types";
  let { stream, day }: { stream: Stream; day: LibDay } = $props();

  let shots = $state<Shot[] | null>(null);
  let cull = $state<Record<string, Cull>>({});
  let analysing = $state(false);
  let expanded = $state<Set<number>>(new Set());
  let allOpen = $state(false);
  let filter = $state<"all" | "picks" | "rated" | "rejects">("all");
  // ---- Dust filter (stream DUST, named hunk): photos showing sensor dust; found on demand (the
  // day's analysis is cached after the first time).
  let dustOnly = $state(false), dustBusy = $state(false);
  let dust = $state<{ path: string; photos: Map<string, number> } | null>(null);
  async function toggleDust() {
    dustOnly = !dustOnly;
    const path = day.path;
    if (!dustOnly || dust?.path === path) return;
    dustBusy = true;
    try {
      const d = await commands.dustDay(path);
      if (day.path === path) dust = { path, photos: new Map(d.photos) };
    } catch (e) { app.showToast(`Couldn't find dust: ${e}`, true); dustOnly = false; } finally { dustBusy = false; }
  }
  async function removeDustDay() {
    dustBusy = true;
    try {
      const r = await commands.removeDustDay(day.path);
      app.showToast(`Removed dust from ${plural(r.filter((x) => x.spots).length, "photo")}`);
    } catch (e) { app.showToast(`Couldn't remove dust: ${e}`, true); } finally { dustBusy = false; }
  }
  const dustHere = (s: Shot) => !!dust && dust.path === day.path && s.files.some((f) => dust!.photos.has(f.name));
  // ---- end Dust

  $effect(() => {
    const path = day.path;
    const cached = app.dayCache.get(path);
    shots = cached ?? null; cull = {}; expanded = new Set(); allOpen = false;
    app.loadDay(path).then((fresh) => {
      if (day.path !== path) return;
      if (!cached || fresh.map((x) => x.id).join() !== cached.map((x) => x.id).join()) shots = fresh;
    });
    if (stream === "photos" && !day.outside) {
      analysing = true;
      commands.cullDay(path).then((c) => { if (day.path === path) cull = Object.fromEntries(c.map((x) => [x.id, x])); })
        .catch(() => {}).finally(() => { if (day.path === path) analysing = false; });
    }
  });

  const isRejected = (c?: Cull) => c?.flag === "reject" || (!c?.flag && (c?.blurry || c?.misfire || c?.eyes_closed || c?.soft_face));
  // Faces are measured after the first pass: cull again once they're in for this day
  // (keeping flags set meanwhile).
  $effect(() => {
    const path = day.path;
    if (stream !== "photos" || day.outside) return;
    const off = events.cullFaces.listen(({ payload: p }) => {
      if (p !== path || day.path !== path) return;
      commands.cullDay(path).then((c) => {
        if (day.path === path) cull = Object.fromEntries(c.map((x) => [x.id, { ...x, flag: cull[x.id]?.flag ?? x.flag }]));
      }).catch(() => {});
    });
    return () => { off.then((f) => f()); };
  });
  const isPick = (c?: Cull) => c?.flag === "pick" || (!c?.flag && c?.pick);
  // Bursts collapse to their best frame unless expanded; filters apply on top.
  const visible = $derived.by(() => {
    if (!shots) return [];
    return shots.filter((s) => {
      const c = cull[s.id];
      if (filter === "picks" && !isPick(c)) return false;
      if (filter === "rejects" && !isRejected(c)) return false;
      if (filter === "rated" && !c?.rating) return false;
      if (dustOnly && !dustHere(s)) return false;
      if (c && c.stack != null && c.stack_size > 1 && !c.best && !allOpen && !expanded.has(c.stack) && filter === "all") return false;
      return true;
    });
  });
  // Segments (numbered sub-folders of the day): one section each, the day folder's own shots first.
  const sections = $derived.by(() => {
    const by = new Map<number, { seg: Segment | null; shots: Shot[] }>();
    for (const s of visible) {
      const n = s.segment?.number ?? 0;
      if (!by.has(n)) by.set(n, { seg: s.segment ?? null, shots: [] });
      by.get(n)!.shots.push(s);
    }
    return [...by.entries()].sort((a, b) => a[0] - b[0]).map(([, v]) => v);
  });
  const ordered = $derived(sections.flatMap((x) => x.shots));
  async function renameSegment(seg: Segment, name: string | null, place: string | null) {
    try {
      await commands.segmentRename(day.path, seg.number, name, place);
      shots = await app.loadDay(day.path);
      commands.cullDay(day.path).then((c) => { cull = Object.fromEntries(c.map((x) => [x.id, x])); }).catch(() => {});
      app.refreshTether();
    } catch (e) { app.showToast(String(e), true); }
  }
  const counts = $derived.by(() => {
    const cs = Object.values(cull);
    return { stacks: new Set(cs.filter((c) => c.stack != null && c.stack_size > 1).map((c) => c.stack)).size,
      picks: cs.filter(isPick).length, rejects: cs.filter(isRejected).length };
  });
  function toggleStack(k: number | null) {
    if (k == null) return;
    const s = new Set(expanded); s.has(k) ? s.delete(k) : s.add(k); expanded = s;
  }
  // ---- your flags, stars and colour labels ----
  type Marks = { flag?: string | null; rating?: number; label?: string | null };
  const LABELS = ["Red", "Yellow", "Green", "Blue"]; // keys 6–9, Lightroom's set (Purple has no key)
  const describe = (m: Marks) => m.flag !== undefined ? (m.flag ? `flag ${m.flag}` : "flag cleared")
    : m.rating !== undefined ? (m.rating ? `${m.rating} ★` : "stars cleared") : m.label ? `label ${m.label}` : "label cleared";
  /** Change a shot's marks: shown at once, saved in order, undoable with Ctrl/⌘+Z. */
  export async function mark(id: string, m: Marks, undoable = true) {
    const c = cull[id];
    if (!c) return;
    const keys = Object.keys(m) as (keyof Marks)[];
    if (keys.every((k) => c[k] === m[k])) return;
    const before: Marks = Object.fromEntries(keys.map((k) => [k, c[k]]));
    cull = { ...cull, [id]: { ...c, ...m } };
    if (undoable) undo.push(`${describe(m)} (${c.path.split(/[\\/]/).pop()})`, () => mark(id, before, false));
    // Saves for one photo run in order (quick P/X/U, 1…5), so the last key pressed is what's stored.
    const run = (saving.get(c.path) ?? Promise.resolve()).then(async () => {
      if (m.flag !== undefined) await commands.setFlag(c.path, m.flag as "pick" | "reject" | null);
      if (m.rating !== undefined) await commands.setRating(c.path, m.rating);
      if (m.label !== undefined) await commands.setLabel(c.path, m.label);
    });
    const tail = run.catch(() => {});
    saving.set(c.path, tail);
    try { await run; } catch (e) {
      // Not stored: show what is (unless a later key already changed it again).
      const now = cull[id];
      if (now && keys.every((k) => now[k] === m[k])) cull = { ...cull, [id]: { ...now, ...before } };
      app.showToast(String(e), true);
    } finally {
      if (saving.get(c.path) === tail) saving.delete(c.path);
    }
  }
  /** P / X: pressing the same key again clears the flag. */
  export const flag = (id: string, f: "pick" | "reject" | null) => mark(id, { flag: cull[id]?.flag === f ? null : f });
  const saving = new Map<string, Promise<void>>();
  /** The shot the keys act on: the loupe's, or the selected tile's. */
  const target = () => {
    const id = app.viewer ? app.viewer.list[app.viewer.index]?.id : (document.activeElement as HTMLElement | null)?.closest?.(".tile")?.getAttribute("data-id");
    return id && cull[id] ? id : null;
  };
  /** Shift (or Caps Lock, Lightroom's auto advance): on to the next photo afterwards. */
  function advance(e: KeyboardEvent, always = false) {
    if (!always && !e.getModifierState?.("CapsLock")) return;
    if (app.viewer) { run("next", e); return; }
    const tiles = [...document.querySelectorAll("#main .tile")] as HTMLElement[];
    const i = tiles.indexOf((document.activeElement as HTMLElement).closest(".tile") as HTMLElement);
    tiles[i + 1]?.focus();
    tiles[i + 1]?.scrollIntoView({ block: "nearest" });
  }
  /** A handler acting on the target shot; false (key passed on) when there's none. */
  const on = (fn: (id: string, e: KeyboardEvent) => void, next = false) => (e: KeyboardEvent) => {
    const id = target();
    if (!id) return false;
    fn(id, e);
    advance(e, next);
  };
  const digit = (e: KeyboardEvent) => +e.code.slice(-1);
  const FLAGS = ["reject", null, "pick"] as const;
  const stepFlag = (id: string, d: number) => {
    const i = FLAGS.indexOf((cull[id].flag ?? null) as (typeof FLAGS)[number]);
    mark(id, { flag: FLAGS[Math.max(0, Math.min(2, (i < 0 ? 1 : i) + d))] });
  };
  const setLabel = (id: string, e: KeyboardEvent) => { const l = LABELS[digit(e) - 6]; mark(id, { label: cull[id].label === l ? null : l }); };
  onMount(() => bind({
    bursts: () => { allOpen = !allOpen; expanded = new Set(); },
    pick: on((id) => flag(id, "pick")),
    reject: on((id) => flag(id, "reject")),
    unflag: on((id) => mark(id, { flag: null })),
    "pick-next": on((id) => mark(id, { flag: "pick" }), true),
    "reject-next": on((id) => mark(id, { flag: "reject" }), true),
    "unflag-next": on((id) => mark(id, { flag: null }), true),
    "flag-toggle": on((id) => mark(id, { flag: cull[id].flag ? null : "pick" })),
    "flag-up": on((id) => stepFlag(id, 1)),
    "flag-down": on((id) => stepFlag(id, -1)),
    rate: on((id, e) => mark(id, { rating: digit(e) })),
    "rate-next": on((id, e) => mark(id, { rating: digit(e) }), true),
    "rate-up": on((id) => mark(id, { rating: Math.min(5, cull[id].rating + 1) })),
    "rate-down": on((id) => mark(id, { rating: Math.max(0, cull[id].rating - 1) })),
    label: on(setLabel),
    "label-next": on(setLabel, true),
    export: () => {
      if (app.viewer) return false;
      const id = target();
      const s = id && shots?.find((x) => x.id === id);
      if (!s || s.kind === "video") return false;
      commands.exportPhotos([s.view], 92)
        .then(([out]) => app.showToast(`Exported ${out.split(/[\\/]/).pop()}`, false, ["Show", () => commands.reveal(out)]))
        .catch((err) => app.showToast(String(err), true));
    },
  }));
  const dn = $derived(dayName(day.name));
  $effect(() => { if (shots) perfMark("view:day", { shots: shots.length }); }); // perf trace (lib/perf.ts)
</script>

<div class="toolbar">
  <button class="btn ghost" type="button" onclick={() => app.showLibrary(stream)}><Icon name="back" /> All days</button>
  <h1>{dn.event || dn.date}{#if dn.event}<span class="sub">{" · "}{dn.date}</span>{/if}</h1>
  <span class="meta num">{day.outside ? `${plural(shots?.length ?? 0, "shot")} · not in your library` : plural(day.shots, stream === "videos" ? "clip" : "shot")}</span>
  {#if analysing}<span class="meta">Analysing…</span>
  {:else if counts.stacks || counts.rejects}<span class="meta num">{plural(counts.stacks, "burst")} · {fmtN(counts.picks)} picks · {fmtN(counts.rejects)} to skip</span>{/if}
  <span class="spacer"></span>
  {#if Object.keys(cull).length}
    <div class="seg" role="group" aria-label="Show">
      {#each [["all", "All"], ["picks", "Picks"], ["rated", "★"], ["rejects", "Skip"]] as [v, t] (v)}<button type="button" aria-pressed={filter === v} onclick={() => (filter = v as typeof filter)}>{t}</button>{/each}
    </div>
    <button class="btn ghost" id="dust-filter" type="button" aria-pressed={dustOnly} disabled={dustBusy} onclick={toggleDust}>{dustBusy ? "Finding dust…" : dust && dustOnly ? `Dust · ${dust.photos.size}` : "Dust"}</button>
    {#if dustOnly && dust?.photos.size}<button class="btn ghost" id="dust-remove-day" type="button" disabled={dustBusy} onclick={removeDustDay}>Remove dust</button>{/if}
    <button class="btn ghost" type="button" aria-pressed={allOpen} onclick={() => { allOpen = !allOpen; expanded = new Set(); }} title={`Show every frame of every burst (${kbd("bursts")})`}>{allOpen ? "Collapse bursts" : "Show all frames"} <kbd>{kbd("bursts")}</kbd></button>
  {/if}
  <Zoom />
  <button class="btn ghost" type="button" onclick={() => commands.openPath(day.path)}>Open folder</button>
</div>

{#if !shots}
  <div class="loading"><div class="spinner"></div>Reading folder…</div>
{:else}
  <div class="days" class:tethered={app.tether?.running}>
    {#each sections as sec (sec.seg?.number ?? 0)}
      {#if sec.seg}
        <div class="segment-head">
          <span class="num">{String(sec.seg.number).padStart(2, "0")}</span>
          <SegmentName segment={sec.seg} onsave={(n, p) => renameSegment(sec.seg!, n, p)} compact />
          <span class="meta num">{plural(sec.shots.length, stream === "videos" ? "clip" : "shot")}</span>
        </div>
      {:else if sections.length > 1}
        <div class="segment-head"><span class="meta">In the day folder</span></div>
      {/if}
      <Grid>
        {#each sec.shots as s (s.id)}
          {@const c = cull[s.id]}
          <Tile shot={s} onopen={() => (app.viewer = { list: ordered, index: ordered.indexOf(s), marks: (id) => cull[id] })}
            cull={c ? { ...c, collapsed: !allOpen && !expanded.has(c.stack ?? -1) } : null} onexpand={() => toggleStack(c?.stack ?? null)} />
        {/each}
      </Grid>
    {/each}
    <KeyHints class="day-keys" items={["move", ...(app.tether?.running ? ["new-segment", ["loupe", 1]] : [["loupe", 0]]) as (string | [string, number])[], "pick", "reject", "unflag", "rate", "label", "bursts", "undo", "help"]} />
  </div>
{/if}

<style>
  .days { padding: 14px 24px 24px; }
  .days.tethered { padding-bottom: 90px; } /* room for the tether bar */
  .segment-head { display: flex; align-items: center; gap: 10px; margin: 22px 0 10px; }
  .segment-head:first-child { margin-top: 4px; }
  .segment-head .num { font: 600 var(--step-1) var(--font-display); color: var(--accent); min-width: 2ch; }
  .sub { color: var(--muted); font-weight: 400; }
  .days :global(.day-keys) { padding-top: 24px; }
  .btn[aria-pressed="true"] { color: var(--fg); background: var(--raised); }
</style>
