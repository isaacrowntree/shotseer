<script lang="ts">
  // Stream MAP (ADR 0022): the library's photos on a map, clustered by area. A cluster selects its
  // photos in the grid below (and a second click zooms in to them); selecting in the grid or stepping
  // in the loupe rings the clusters those photos are in. The background is OpenStreetMap's tiles
  // through the app's tile cache (Settings › Map tiles, on by default), drawn over the bundled land
  // outline, which is all there is offline or with tiles off.
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { say, problemText } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { marks, markKeys, targetIn } from "../lib/marks.svelte";
  import { keyOf, useSelection } from "../lib/selection.svelte";
  import { commands } from "../lib/bindings";
  import { plural } from "../lib/format";
  import { shotMenu } from "../lib/menu.svelte";
  import { tileUrl } from "../lib/api";
  import { announce } from "../lib/announce";
  import { LAND } from "../lib/land";
  import Tile from "../components/Tile.svelte";
  import Grid from "../components/Grid.svelte";
  import Zoom from "../components/Zoom.svelte";
  import type { MapPoint, MapPoints, Shot } from "../lib/types";

  let data = $state<MapPoints | null>(null);
  let error = $state<string | null>(null);
  $effect(() => { commands.mapPoints().then((d) => { data = d; fit(d.points); }).catch((e) => (error = problemText(e, "load the map"))); });

  // ---- the view: Web Mercator, `zoom` fractional, the centre in world pixels at that zoom ----
  let w = $state(800), h = $state(420);
  let zoom = $state(1.5);
  let cx = $state(0), cy = $state(0);
  const MAXZ = 18;
  const world = (z: number) => 256 * 2 ** z;
  function project(lon: number, lat: number, z: number): [number, number] {
    const la = Math.max(-85.0511, Math.min(85.0511, lat)) * Math.PI / 180;
    const W = world(z);
    return [((lon + 180) / 360) * W, ((1 - Math.log(Math.tan(la) + 1 / Math.cos(la)) / Math.PI) / 2) * W];
  }
  const sx = (x: number) => x - cx + w / 2;
  const sy = (y: number) => y - cy + h / 2;
  function setZoom(z: number, about: [number, number] = [w / 2, h / 2]) {
    const nz = Math.max(0, Math.min(MAXZ, z));
    const f = 2 ** (nz - zoom);
    // Keep the world point under `about` where it is.
    const wx = cx + (about[0] - w / 2), wy = cy + (about[1] - h / 2);
    cx = wx * f - (about[0] - w / 2);
    cy = wy * f - (about[1] - h / 2);
    zoom = nz;
  }
  /** Show every point given (the whole world when there are none). */
  function fit(pts: MapPoint[]) {
    if (!pts.length) { zoom = 1; [cx, cy] = project(0, 20, 1); return; }
    const xy = pts.map((p) => project(p.lon, p.lat, 0));
    const xs = xy.map((p) => p[0]), ys = xy.map((p) => p[1]);
    const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
    const span = Math.max((x1 - x0) / (w * 0.7), (y1 - y0) / (h * 0.7), 1e-9);
    const z = Math.max(1, Math.min(14, Math.log2(1 / span)));
    zoom = z;
    const f = 2 ** z;
    cx = ((x0 + x1) / 2) * f; cy = ((y0 + y1) / 2) * f;
  }

  // ---- pan (drag) and zoom (wheel, buttons) ----
  let drag = $state<{ x: number; y: number; cx: number; cy: number; moved: boolean } | null>(null);
  function down(e: PointerEvent) {
    if ((e.target as HTMLElement).closest("button")) return;
    drag = { x: e.clientX, y: e.clientY, cx, cy, moved: false };
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  }
  function move(e: PointerEvent) {
    if (!drag) return;
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
    cx = drag.cx - dx; cy = Math.max(0, Math.min(world(zoom), drag.cy - dy));
  }
  function up() { drag = null; }
  let mapEl = $state<HTMLElement>();
  function wheel(e: WheelEvent) {
    e.preventDefault();
    if (!mapEl) return;
    const r = mapEl.getBoundingClientRect();
    setZoom(zoom - Math.sign(e.deltaY) * 0.5, [e.clientX - r.left, e.clientY - r.top]);
  }

  // ---- tiles (when on) over the land outline ----
  const tz = $derived(Math.max(0, Math.min(MAXZ, Math.round(zoom))));
  const tiles = $derived.by(() => {
    if (!data?.tiles) return [];
    const scale = 2 ** (zoom - tz), size = 256 * scale, n = 2 ** tz;
    const left = cx - w / 2, top = cy - h / 2;
    const out: { key: string; href: string; x: number; y: number; size: number }[] = [];
    for (let ty = Math.max(0, Math.floor(top / size)); ty <= Math.min(n - 1, Math.floor((top + h) / size)); ty++) {
      for (let tx = Math.floor(left / size); tx <= Math.floor((left + w) / size); tx++) {
        const wx = ((tx % n) + n) % n;
        out.push({ key: `${tz}/${tx}/${ty}`, href: tileUrl(tz, wx, ty), x: tx * size - left, y: ty * size - top, size });
      }
    }
    return out;
  });
  const land = $derived.by(() => {
    let d = "";
    const W = world(zoom);
    // Draw the copy of the world that the centre is in, and its neighbours (panning past ±180°).
    for (const shift of [-W, 0, W]) {
      const off = Math.floor(cx / W) * W + shift;
      for (const ring of LAND) {
        for (let i = 0; i < ring.length; i += 2) {
          const [x, y] = project(ring[i], ring[i + 1], zoom);
          d += `${i ? "L" : "M"}${(sx(x + off)).toFixed(1)} ${(sy(y)).toFixed(1)}`;
        }
        d += "Z";
      }
    }
    return d;
  });

  // ---- clusters: points within 64 px of a grid cell's corner share a marker ----
  const CELL = 64;
  type Cluster = { key: string; x: number; y: number; pts: MapPoint[]; label: string };
  const clusters = $derived.by(() => {
    if (!data) return [] as Cluster[];
    const W = world(zoom), base = Math.floor(cx / W) * W;
    const by = new Map<string, MapPoint[]>();
    const pos = new Map<MapPoint, [number, number]>();
    for (const p of data.points) {
      let [x, y] = project(p.lon, p.lat, zoom);
      x += base;
      // The copy of the point nearest the centre.
      if (x - cx > W / 2) x -= W; else if (cx - x > W / 2) x += W;
      const X = sx(x), Y = sy(y);
      if (X < -CELL || Y < -CELL || X > w + CELL || Y > h + CELL) continue;
      pos.set(p, [X, Y]);
      const k = `${Math.floor(X / CELL)},${Math.floor(Y / CELL)}`;
      (by.get(k) ?? by.set(k, []).get(k)!).push(p);
    }
    return [...by.entries()].map(([key, pts]) => {
      const xy = pts.map((p) => pos.get(p)!);
      const names = new Map<string, number>();
      for (const p of pts) if (p.place) names.set(p.place, (names.get(p.place) ?? 0) + 1);
      const label = [...names.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? "";
      return { key, pts, label, x: xy.reduce((a, b) => a + b[0], 0) / xy.length, y: xy.reduce((a, b) => a + b[1], 0) / xy.length };
    });
  });

  // ---- the grid: the chosen cluster's photos, else those in view (newest first) ----
  let chosen = $state<MapPoint[] | null>(null);
  let chosenKey = $state<string | null>(null);
  const LIMIT = 300;
  const inView = $derived(clusters.flatMap((c) => c.pts));
  let shots = $state<Shot[]>([]);
  let loading = $state(false);
  let want = "";
  $effect(() => {
    const pts = (chosen ?? inView).slice().sort((a, b) => b.taken.localeCompare(a.taken)).slice(0, LIMIT);
    const sig = pts.map((p) => p.files[0]).join("|");
    if (sig === want) return;
    want = sig;
    const t = setTimeout(() => {
      loading = true;
      const stamp = marks.stamp();
      commands.mapShots(pts.map((p) => p.files)).then((r) => {
        if (want !== sig) return;
        marks.settle(r, stamp);
        shots = r;
        loading = false;
        if (chosen) { sel.all(); sel.syncDom(false); }
      }).catch((e) => { loading = false; say.fail("show the photos taken there", e); });
    }, chosen ? 0 : 300);
    return () => clearTimeout(t);
  });
  const list = $derived(shots);
  const sel = useSelection(() => list);
  onMount(() => bind(markKeys(targetIn(() => list))));
  /** Clusters holding a selected photo (the grid's selection, the loupe's photo). */
  const ringed = $derived.by(() => {
    const ids = sel.ids;
    return new Set(clusters.filter((c) => c.pts.some((p) => ids.has(p.files[0]))).map((c) => c.key));
  });

  function choose(c: Cluster) {
    if (chosenKey === c.key && c.pts.length > 1) {
      // Second click: zoom in to them.
      const before = zoom;
      fit(c.pts);
      if (zoom <= before) setZoom(before + 2, [c.x, c.y]);
      chosenKey = null;
      return;
    }
    chosen = c.pts;
    chosenKey = c.key;
    announce(`${plural(c.pts.length, "photo")}${c.label ? ` near ${c.label}` : ""} selected`);
  }
  function clearChoice() { chosen = null; chosenKey = null; sel.none(); }

  // ---- place tagging (the selection, else what the grid shows) ----
  let tagging = $state(false);
  async function tagPlaces() {
    const target = (sel.targets().length ? sel.targets() : list);
    if (!target.length) return;
    if (!data?.names) {
      say.offer("Tagging places needs the Place names download.", "Get it", () => app.comp.show());
      return;
    }
    tagging = true;
    try {
      const r = await commands.tagPlaces(target.map((s) => s.thumb), false);
      const parts = [`Tagged ${plural(r.tagged, "photo")} with their place`];
      if (r.kept) parts.push(`${r.kept} kept the place they had`);
      if (r.no_gps) parts.push(`${r.no_gps} without a location`);
      if (r.no_place_near) parts.push(`${r.no_place_near} far from any town`);
      say.note(parts.join("; "));
    } catch (e) { say.fail("tag places", e); }
    tagging = false;
  }
  const credit = (which: "tiles" | "names") => commands.openMapCredit(which).catch((e) => say.fail("open the credit page", e));
</script>

<div class="toolbar">
  <h1>Map</h1>
  {#if data}<span class="meta num" id="map-count">{plural(data.points.length, "photo")} with a location, of {plural(data.shots, "shot")}</span>{/if}
  <span class="spacer"></span>
  {#if chosen}<button type="button" class="btn ghost" id="map-clear" onclick={clearChoice}>Show all in view</button>{/if}
  <button type="button" class="btn" id="map-tag" disabled={tagging || !list.length} onclick={tagPlaces}
    title="Writes each photo's town, state and country (from its GPS) where Lightroom reads them. A place already set is kept.">
    {tagging ? "Tagging…" : sel.targets().length ? `Tag places (${sel.targets().length})` : "Tag places"}</button>
  <Zoom />
</div>
{#if error}<div class="empty"><h2>Can't show the map</h2><p>{error}</p></div>
{:else if !data}<div class="loading"><div class="spinner"></div>Finding where your photos were taken…</div>
{:else}
  <div class="map" id="map" role="region" aria-label="Map of where photos were taken" bind:this={mapEl} bind:clientWidth={w} bind:clientHeight={h}
    class:dragging={!!drag} data-tiles={data.tiles ? "on" : "off"} data-zoom={zoom.toFixed(2)}
    onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up} onwheel={wheel}>
    <svg width={w} height={h} aria-hidden="true">
      <rect class="sea" x="0" y="0" width={w} height={h} />
      <path class="land" d={land} />
      {#each tiles as t (t.key)}
        <image class="tile" href={t.href} x={t.x} y={t.y} width={t.size + 0.5} height={t.size + 0.5} preserveAspectRatio="none"
          onerror={(e) => ((e.currentTarget as SVGImageElement).style.display = "none")} />
      {/each}
    </svg>
    {#each clusters as c (c.key)}
      <button type="button" class="cluster" class:chosen={chosenKey === c.key} class:ringed={ringed.has(c.key)}
        style:left={`${c.x}px`} style:top={`${c.y}px`} style:--d={`${Math.min(48, 26 + Math.log2(c.pts.length) * 5)}px`}
        data-count={c.pts.length} data-place={c.label}
        aria-label={`${plural(c.pts.length, "photo")}${c.label ? ` near ${c.label}` : ""}`} aria-pressed={chosenKey === c.key}
        title={c.label || `${c.pts.length}`}
        onclick={() => choose(c)}>{c.pts.length}</button>
    {/each}
    <div class="zoom-btns">
      <button type="button" class="btn" id="map-zoom-in" aria-label="Zoom in" onclick={() => setZoom(zoom + 1)}>+</button>
      <button type="button" class="btn" id="map-zoom-out" aria-label="Zoom out" onclick={() => setZoom(zoom - 1)}>−</button>
      <button type="button" class="btn" id="map-fit" onclick={() => fit(data?.points ?? [])}>All</button>
    </div>
    <div class="credits" id="map-credits">
      {#if data.tiles}<button type="button" class="link" onclick={() => credit("tiles")}>{data.attribution}</button>
      {:else}<span>Outlines: Natural Earth</span>{/if}
      {#if data.names}<button type="button" class="link" onclick={() => credit("names")}>{data.names_attribution}</button>{/if}
    </div>
    {#if !data.points.length}<p class="none" id="map-none">None of your photos say where they were taken. Cameras and phones with GPS (or Lightroom's Map) add it.</p>{/if}
  </div>
  {#if !data.names && data.points.length}
    <p class="hint" id="map-names-hint">Install <button type="button" class="link" onclick={() => app.comp.show()}>Place names</button> to name towns and tag photos with their place (offline, about 11 MB).</p>
  {/if}
  <div class="days">
    {#if loading && !shots.length}<div class="loading"><div class="spinner"></div>Loading photos…</div>
    {:else if shots.length}
      <p class="scope" id="map-scope">{chosen ? `${plural(chosen.length, "photo")} in this area` : inView.length > LIMIT ? `The newest ${LIMIT} of ${plural(inView.length, "photo")} in view` : `${plural(inView.length, "photo")} in view`}</p>
      <Grid select label="Photos on the map">{#each list as s, i (keyOf(s) + i)}<Tile shot={s} {sel} marks={marks.of(s)} oncontextmenu={(e) => shotMenu(e, s, list)} />{/each}</Grid>
    {/if}
  </div>
{/if}

<style>
  .map { position: relative; height: max(18rem, 52vh); margin: 0 24px; border-radius: var(--r2); overflow: hidden; background: var(--well); touch-action: none; cursor: grab; border: 1px solid var(--line); }
  .map.dragging { cursor: grabbing; }
  svg { display: block; }
  .sea { fill: var(--well); }
  .land { fill: var(--panel); stroke: var(--line); stroke-width: 1; }
  .cluster { position: absolute; width: var(--d); height: var(--d); transform: translate(-50%, -50%); border-radius: 50%; border: 2px solid var(--panel);
    background: var(--fg); color: var(--bg); font: 600 var(--step--2) var(--font-ui, inherit); padding: 0; cursor: pointer; box-shadow: 0 1px 3px oklch(0 0 0 / 0.35);
    transition: transform var(--t-quick) var(--ease-out); }
  /* Clusters are neutral (the violet is your pick, focus and the one primary action); the chosen one inverts. */
  .cluster:hover { transform: translate(-50%, -50%) scale(1.08); }
  .cluster.ringed { outline: 3px solid var(--focus); outline-offset: 1px; }
  .cluster.chosen { background: var(--bg); color: var(--fg); border-color: var(--fg); }
  .cluster:focus-visible { outline: 3px solid var(--focus); outline-offset: 2px; }
  .zoom-btns { position: absolute; top: 10px; right: 10px; display: grid; gap: 4px; }
  .zoom-btns .btn { min-width: 2.25rem; }
  .credits { position: absolute; right: 0; bottom: 0; display: flex; gap: 8px; padding: 2px 8px; background: var(--panel); color: var(--muted); font-size: var(--step--2); border-top-left-radius: var(--r1); }
  .link { background: none; border: 0; padding: 0; color: var(--fg); text-decoration: underline; text-underline-offset: 2px; cursor: pointer; font: inherit; }
  .none { position: absolute; inset: auto 0 40% 0; text-align: center; color: var(--muted); padding: 0 24px; pointer-events: none; }
  .hint, .scope { padding: 0 24px; color: var(--muted); font-size: var(--step--1); }
  .days { padding: 8px 24px 24px; }
  .days .scope { padding: 0 0 6px; }
</style>
