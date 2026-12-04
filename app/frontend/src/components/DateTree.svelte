<script lang="ts">
  // Year ▸ Month ▸ Day under the library it belongs to. Built once per library; clicks only move the highlight.
  import { app } from "../lib/state.svelte";
  import { MONTHS, dayName, fmtN, groupBy, store } from "../lib/format";
  import type { LibDay, Stream } from "../lib/types";

  let { stream }: { stream: Stream } = $props();
  const days = $derived(app.lib[stream]);
  const tree = $derived.by(() => {
    const years = [...groupBy(days, (d) => d.year).entries()];
    return years.map(([y, ydays]) => ({
      y,
      total: ydays.reduce((a, d) => a + d.shots, 0),
      months: [...groupBy(ydays, (d) => /^(\d{4}-\d{2})-/.exec(d.name)?.[1] ?? `${d.year}-??`).entries()].map(([key, mdays]) => {
        const mm = +key.slice(5, 7);
        return { key, label: mm ? MONTHS[mm - 1] : "Other", days: mdays, total: mdays.reduce((a, d) => a + d.shots, 0) };
      }),
    }));
  });
  let open = $state(new Set(store.get<string[]>("openNodes", [])));
  function toggle(key: string, e: Event) {
    const det = e.currentTarget as HTMLDetailsElement;
    const o = new Set(open);
    det.open ? o.add(key) : o.delete(key);
    open = o;
    store.set("openNodes", [...o]);
  }
  const v = $derived(app.view);
  const curDay = $derived(v.kind === "library" && v.stream === stream ? v.day?.path : undefined);
  const curMonth = $derived(v.kind === "library" && v.stream === stream ? v.month?.key : undefined);
  function dayLabel(d: LibDay) {
    const n = dayName(d.name, false);
    return n.event ? `${n.date.split(",")[0]} · ${n.event}` : n.date;
  }
</script>

<div class="tree" aria-label={`${stream === "photos" ? "Photos" : "Videos"} by date`}>
  {#each tree as yr, i (yr.y)}
    {@const yKey = `${stream}:${yr.y}`}
    <details class="year" open={open.has(yKey) || (!open.size && i === 0) || (curDay?.includes(yr.y) ?? false)} ontoggle={(e) => toggle(yKey, e)}>
      <summary>{yr.y}<span class="n">{fmtN(yr.total)}</span></summary>
      {#each yr.months as m (m.key)}
        {@const mKey = `${stream}:${m.key}`}
        <details class="month" open={open.has(mKey) || m.days.some((d) => d.path === curDay)} ontoggle={(e) => toggle(mKey, e)}>
          <summary aria-current={curMonth === m.key ? "true" : undefined} data-month={m.key}>
            <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (a mouse shortcut for the "Whole month" button below) -->
            <span class="ml" title="Show the whole month"
              onclick={(e) => { e.preventDefault(); app.showMonth(stream, { key: m.key, label: m.label, year: yr.y, days: m.days }); }}>{m.label}</span>
            <span class="n">{fmtN(m.total)}</span>
          </summary>
          <!-- Stream F: the month view by keyboard and screen reader (a link inside the summary would be a
               control inside a control). -->
          <button class="day-row month-all" type="button" data-month-all={m.key} onclick={() => app.showMonth(stream, { key: m.key, label: m.label, year: yr.y, days: m.days })}>
            <span class="label">Whole month</span><span class="n">{fmtN(m.total)}</span>
          </button>
          {#each m.days as d (d.path)}
            <button class="day" type="button" title={d.name} data-day={d.path} aria-current={curDay === d.path ? "true" : undefined}
              onclick={() => app.showDay(stream, d)}>
              <span class="label">{dayLabel(d)}</span><span class="n">{fmtN(d.shots)}</span>
            </button>
          {/each}
        </details>
      {/each}
    </details>
  {/each}
</div>

<style>
  .tree { display: grid; grid-template-columns: minmax(0, 1fr); margin: 2px 0 4px 10px; padding-left: 6px; border-left: 1px solid var(--line); }
  details { min-width: 0; }
  summary { list-style: none; display: flex; align-items: center; min-height: var(--target); gap: 6px; padding: 3px 8px; border-radius: var(--r2); cursor: default; font-variant-numeric: tabular-nums; }
  summary::-webkit-details-marker { display: none; }
  summary::before { content: "›"; display: inline-block; width: 10px; transition: transform var(--t-quick) var(--ease-out); color: var(--faint); }
  details[open] > summary::before { transform: rotate(90deg); }
  summary:hover { background: var(--raised); }
  .year > summary { color: var(--muted); font-weight: 600; }
  .month > summary { padding-left: 18px; color: var(--fg); }
  .ml { flex: 1; }
  .ml:hover { text-decoration: underline; text-underline-offset: 3px; }
  summary[aria-current="true"], .day[aria-current="true"] { background: var(--raised); box-shadow: inset 2px 0 0 var(--fg); }
  .n { margin-left: auto; color: var(--muted); font-size: var(--step--1); }
  .day, .day-row { display: flex; align-items: center; width: 100%; min-height: var(--target); gap: 8px; padding: 4px 8px 4px 36px; border: 0; border-radius: var(--r2); background: none; text-align: left; cursor: default; font-size: var(--step--1); }
  .day:hover, .day-row:hover { background: var(--raised); }
  .month-all { color: var(--muted); }
  .day .label, .day-row .label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
