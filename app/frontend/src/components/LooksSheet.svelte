<script lang="ts">
  // Stream UICLUB (ADR 0028): apply a look to the selected photos. Choose the look and its Amount;
  // it runs in the background, one photo at a time (closing the sheet keeps it going), as one undo
  // step. Looks that follow the people are made per photo with the keep-out and lift checks: the
  // photos whose check isn't ok are listed with the reason, each one a click away.
  import { onMount } from "svelte";
  import { app } from "../lib/state.svelte";
  import { commands, type LookInfo } from "../lib/bindings";
  import { looks } from "../lib/looks.svelte";
  import { plural } from "../lib/format";
  import { problemText } from "../lib/messages.svelte";

  const src = looks.open!;
  let dlg: HTMLDialogElement;
  let list = $state<LookInfo[]>([]);
  let chosen = $state(looks.last);
  let amount = $state(100);
  let problem = $state<string | null>(null);
  const job = $derived(looks.job);
  const running = $derived(!!job && !job.finished);
  const flagged = $derived(looks.flagged());
  const pct = $derived(job && job.total ? Math.round((job.done / job.total) * 100) : 0);
  const look = $derived(list.find((l) => l.id === chosen) ?? null);

  onMount(() => {
    dlg.showModal();
    commands.looksList().then((l) => { list = l; if (!l.some((x) => x.id === chosen)) chosen = l[0]?.id ?? ""; }).catch((e) => (problem = problemText(e, "read the looks")));
  });
  function close() { dlg.close(); looks.open = null; }
  function go() {
    if (!look || running) return;
    problem = null;
    looks.start(src.shots, look.id, look.name, Math.min(200, Math.max(0, amount)));
  }
  const name = (p: string) => p.split(/[\\/]/).pop() ?? p;
  function openPhoto(path: string) {
    const all = flagged.map((r) => looks.shots.get(r.file)).filter((s) => !!s);
    const i = all.findIndex((s) => s.view === path);
    if (i < 0) return;
    close();
    app.viewer = { list: all, index: i };
  }
</script>

<dialog id="looks-sheet" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); close(); }}>
  <header>
    <h1>Apply a look</h1>
    <p>{plural(src.shots.length, "photo")} · one at a time in the background; one Undo takes them all back</p>
  </header>
  <div class="body">
    {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
    <fieldset disabled={running}>
      <legend>Look</legend>
      {#each list as l (l.id)}
        <label class="look"><input type="radio" name="looks-choice" value={l.id} bind:group={chosen} data-look={l.id} />
          <span><b>{l.name}</b>{l.favourite ? " ★" : ""}{l.group === "yours" ? " · yours" : ""}<br /><span class="muted small">{l.about}{l.adaptive ? " · made per photo, checked" : ""}</span></span></label>
      {/each}
      <label class="inline" for="looks-amount">Amount
        <input id="looks-amount" type="number" min="0" max="200" step="5" bind:value={amount} onkeydown={(e) => e.stopPropagation()} /> %</label>
      <p class="muted small">Your crops and straightening stay. 100% is the look as made; less eases it from each photo's edit, more pushes it further.</p>
    </fieldset>
    {#if job}
      <div class="progress" id="looks-progress">
        <div class="bar"><span style:--f={(pct / 100).toFixed(3)}></span></div>
        <p>{job.look}: {job.done} of {job.total}{job.current ? ` · ${name(job.current)}` : ""}{job.finished ? (job.cancelled ? " · stopped" : " · done") : ""}</p>
        {#if running}<button class="btn small" type="button" id="looks-cancel" onclick={() => looks.cancel()}>Stop after this photo</button>{/if}
      </div>
      {#if flagged.length}
        <section id="looks-flagged" aria-label="Photos that need a look">
          <h2>{plural(flagged.length, "photo")} to look at</h2>
          <ul>
            {#each flagged as r (r.file)}
              <li data-file={r.file}><button class="link" type="button" onclick={() => openPhoto(r.file)}>{name(r.file)}</button>: {r.ok ? r.why : `not applied, ${r.why}`}</li>
            {/each}
          </ul>
        </section>
      {:else if job.finished}
        <p class="muted" id="looks-all-ok">Every check passed.</p>
      {/if}
    {/if}
  </div>
  <footer>
    <button class="btn" type="button" id="looks-close" onclick={close}>{running ? "Hide" : "Close"}</button>
    <button class="btn primary" type="button" id="looks-go" disabled={running || !look} onclick={go}>Apply {look?.name ?? ""} to {plural(src.shots.length, "photo")}</button>
  </footer>
</dialog>

<style>
  .sheet { width: min(560px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; }
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  h2 { margin: 0 0 4px; font: 600 var(--step-0) var(--font-ui); }
  header p { margin: 0; color: var(--muted); }
  .body { overflow: auto; padding: 10px 24px 14px; display: grid; gap: 10px; align-content: start; }
  fieldset { border: 1px solid var(--line); border-radius: var(--r2); padding: 8px 12px 10px; margin: 0; display: grid; gap: 6px; }
  legend { color: var(--muted); font-size: var(--step--1); padding: 0 4px; }
  .look { display: flex; gap: 8px; align-items: flex-start; }
  .inline { display: flex; gap: 6px; align-items: center; }
  .inline input { width: 4.5em; padding: 4px 6px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
  .muted { color: var(--muted); margin: 0; }
  .small { font-size: var(--step--1); }
  .problem { margin: 0; color: var(--danger); }
  .progress { display: grid; gap: 6px; }
  .progress p { margin: 0; color: var(--muted); font-size: var(--step--1); }
  .bar { height: 6px; border-radius: var(--r1); background: var(--well); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--fg); transform: scaleX(var(--f, 0)); transform-origin: left; transition: transform var(--t-glide) linear; }
  ul { margin: 0; padding-left: 18px; font-size: var(--step--1); display: grid; gap: 2px; }
  .link { border: 0; background: none; padding: 0; color: var(--fg); font: inherit; text-decoration: underline; cursor: pointer; }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
</style>
