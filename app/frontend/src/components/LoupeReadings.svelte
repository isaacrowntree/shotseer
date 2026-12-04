<script module lang="ts">
  /** One verdict as a reading: its number (only one the cull's reason carries, never made up) and how
   *  full its meter is (none without a number). */
  export type Reading = { label: string; value: string; fill: number | null; tone: "ok" | "best" | "bad" | "neutral"; why: string; detail: string };

  /** The reason less the words its label already says: "soft: 62% as sharp…" under "Soft" is
   *  "62% as sharp…" (the readings here, Compare's reasons: "Soft · 62% as sharp…"). */
  export function leadless(c: { text: string; why: string }): string {
    const w = c.why ?? "";
    return w.slice(0, c.text.length).toLowerCase() === c.text.toLowerCase() ? w.slice(c.text.length).replace(/^[\s:·-]+/, "") : w;
  }

  export function reading(c: { text: string; why: string; bad: boolean }): Reading {
    const w = c.why;
    const lead = leadless(c);
    const base = { label: c.text, why: w, detail: lead };
    const tone = c.bad ? "bad" : "neutral";
    let m: RegExpExecArray | null;
    // cull.rs: "best of 6 in its burst: …"
    if ((m = /best of (\d+)/.exec(w))) return { ...base, value: `1 of ${m[1]}`, fill: 1, tone: "best" };
    // "eyes closed (2 of 3 faces)", "frame 2 of 6: …"
    if ((m = /\b(\d+) of (\d+)\b/.exec(w)) && +m[2] > 0) return { ...base, value: `${m[1]} of ${m[2]}`, fill: Math.min(1, +m[1] / +m[2]), tone };
    // "soft: 62% as sharp as …", "blown out (91% of the frame is white)"
    if ((m = /(\d+(?:\.\d+)?)%/.exec(w))) return { ...base, value: `${m[1]}%`, fill: Math.min(1, +m[1] / 100), tone: c.bad ? "bad" : "ok" };
    // cullday.rs: "close call: number 14 of the day's good frames, just below the cut of about 12"
    if ((m = /number (\d+)\b.*?about (\d+)/.exec(w))) return { ...base, value: `#${m[1]} · cut ${m[2]}`, fill: Math.min(1, +m[2] / Math.max(1, +m[1])), tone: "neutral" };
    // "among the day's best 12 by your taste"
    if ((m = /best (\d+)\b/.exec(w))) return { ...base, value: `top ${m[1]}`, fill: null, tone: "ok" };
    return { ...base, value: "", fill: null, tone };
  }
</script>

<script lang="ts">
  // Safelight: "why" as readings: each verdict a row (label left, its number right in mono) over a 4 px
  // meter that fills from empty when the photo changes (the parent keys it on the photo).
  let { chips, id = undefined }: { chips: { text: string; why: string; bad: boolean }[]; id?: string } = $props();
  const rows = $derived(chips.map(reading));
</script>

<ul class="readings" {id} aria-label="Why">
  {#each rows as r (r.label)}
    <li class="reading {r.tone}" title={r.why}>
      <span class="row"><b>{r.label}</b>{#if r.value}<span class="val">{r.value}</span>{/if}</span>
      {#if r.detail}<span class="detail">{r.detail}</span>{/if}
      {#if r.fill !== null}<span class="meter" aria-hidden="true"><i style:--f={r.fill.toFixed(3)}></i></span>{/if}
    </li>
  {/each}
</ul>

<style>
  .readings { list-style: none; margin: 0; padding: 0; display: flex; flex-wrap: wrap; gap: 6px 16px; min-width: 0; }
  .reading { display: grid; gap: 3px; min-width: 9rem; max-width: 18rem; font-size: var(--step--1); }
  .row { display: flex; justify-content: space-between; align-items: baseline; gap: 12px; }
  .row b { font-weight: 600; color: var(--stage-fg); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .val { font-family: var(--font-mono); font-variant-numeric: tabular-nums; color: var(--stage-muted); white-space: nowrap; }
  .meter { display: block; height: 4px; border-radius: var(--r1); background: var(--stage-well); overflow: hidden; }
  .meter i { display: block; height: 100%; background: var(--stage-muted); transform-origin: left; transform: scaleX(var(--f)); animation: fill var(--t-glide) var(--ease-out); }
  .ok .meter i { background: var(--ok); }
  .best .meter i { background: var(--accent); }
  .bad .meter i { background: var(--warn); }
  @keyframes fill { from { transform: scaleX(0); } }
  .detail { color: var(--stage-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  @media (forced-colors: active) { .meter { border: 1px solid CanvasText; } .meter i { background: CanvasText; } }
</style>
