<script lang="ts">
  // stream PUBLISH (ADR 0021 §3): Publish to Nexxara. Sign in with a code approved on Nexxara (the
  // token stays in the OS keychain), choose company › event › gallery, what goes (picks or the
  // selection; the original or a rendered JPEG) and which metadata is shared, then progress, each
  // photo's result, Resume for what didn't make it, and Open in Nexxara.
  import { onMount, tick, untrack } from "svelte";
  import { app } from "../lib/state.svelte";
  import { say, problemText } from "../lib/messages.svelte";
  import { commands, events } from "../lib/bindings";
  import type { Account, Destination, PublishProgress as Progress, PublishReport as Report, SendAs, Share, PublishJobInfo, PublishPlanView } from "../lib/bindings";
  import { fmtN, plural } from "../lib/format";
  import { announce, announceProgress } from "../lib/announce";
  import Moment, { type MomentStat } from "./Moment.svelte"; // Safelight: a finished send is a moment

  const src = app.publishOpen!;
  let dlg: HTMLDialogElement;
  let loading = $state(true);
  let problem = $state<string | null>(null);
  // stream UICLUB: the bracket (free text; the ones sent to this gallery before offered, the last one
  // chosen), replacing changed photos (on when the gallery already has photos from Shotseer), and the
  // summary before sending (new / replace / unchanged, as `upload --dry-run`).
  let brackets = $state<Record<string, string[]>>({});
  let bracket = $state("");
  let replace = $state(true);
  let replaceTouched = false;
  let plan = $state<PublishPlanView | null>(null);
  let planning = $state(false);
  let planFor = "";
  // Bumped when a send ends: the gallery changed, so the summary is read again.
  let sends = $state(0);
  // What the last send left out as unchanged (the report's count; the summary moves on).
  let skipped = $state(0);
  let nothingToSend = $state<string | null>(null);
  let server = $state("");
  let account = $state<Account | null>(null);
  let code = $state<{ user_code: string; verification_uri_complete: string } | null>(null);
  let dests = $state<Destination[]>([]);
  let dest = $state("");
  let what = $state<"picks" | "selected">(src.selected.length > 1 || !src.picks.length ? "selected" : "picks");
  let send = $state<SendAs>("original");
  let share = $state<Share>({ capture_time: true, keywords: true, names: false, quality: true, faces: true, captions: true, ai: true });
  let jobs = $state<PublishJobInfo[]>([]);
  // stream WATERMARK: your watermarks that are on (Settings › Watermarks), on the JPEGs Shotseer renders.
  let marksOn = $state<string[]>([]);
  let useMarks = $state(false);
  let running = $state(false);
  let progress = $state<Progress | null>(null);
  let report = $state<Report | null>(null);
  /** The gallery the last send went to (the choice can move on while it runs). */
  let sentTo = $state<Destination | null>(null);
  let body = $state<HTMLDivElement>();

  const photos = $derived(what === "picks" ? src.picks : src.selected);
  const chosen = $derived(dests.find((d) => d.id === dest) ?? null);
  const groups = $derived.by(() => {
    const m = new Map<string, Destination[]>();
    for (const d of dests) { const k = `${d.group} › ${d.subgroup}`; m.set(k, [...(m.get(k) ?? []), d]); }
    return [...m.entries()];
  });

  /** Brackets sent to the chosen gallery before, the last one first. */
  const known = $derived(chosen ? brackets[chosen.id] ?? [] : []);
  // A gallery chosen: its last bracket; replacing as the plan says, until switched by hand.
  $effect(() => { const d = chosen?.id; if (d) { bracket = untrack(() => brackets[d]?.[0] ?? ""); replaceTouched = false; } });
  // The summary: planned against the gallery (read, nothing sent), again when the choices change.
  $effect(() => {
    const d = chosen?.id, list = photos, s = send, m = useMarks && marksOn.length > 0, r = replace, n = sends;
    if (!d || !list.length || !account) { plan = null; return; }
    const key = JSON.stringify([d, list, s, m, r, n]);
    const t = setTimeout(() => {
      planFor = key; planning = true;
      commands.publishPlan(d, list, s, m, r).then((p) => {
        if (planFor !== key) return;
        plan = p;
        if (!running) announce(planWords(p));
        if (!replaceTouched && p.from_shotseer !== r) replace = p.from_shotseer;
      }).catch((e) => { if (planFor === key) { plan = null; problem = problemText(e, "read the gallery"); } }).finally(() => { if (planFor === key) planning = false; });
    }, 350);
    return () => clearTimeout(t);
  });

  async function refresh() {
    loading = true;
    problem = null;
    try {
      const s = await commands.publishStatus();
      server = s.server; account = s.account; jobs = s.jobs; running = s.running;
      send = s.send; share = s.share; brackets = s.brackets;
      // stream UICLUB: a photo with an edit goes as a JPEG with it unless chosen otherwise here.
      if (photos.some((p) => src.edited.includes(p))) send = "full";
      marksOn = s.watermarks.filter((m) => m.on).map((m) => m.name); useMarks = marksOn.length > 0;
      if (account) {
        dests = await commands.publishDestinations();
        dest = dests.find((d) => d.id === s.last_destination)?.id ?? dests[0]?.id ?? "";
      }
    } catch (e) { problem = problemText(e, "connect to Nexxara"); } finally { loading = false; }
  }

  onMount(() => {
    dlg.showModal();
    refresh();
    const offs = [
      events.publishSignIn.listen(({ payload: p }) => {
        code = null;
        if (p.account) { account = p.account; refresh(); }
        else if (p.error) problem = p.error;
      }),
      events.publishProgress.listen(({ payload: p }) => {
        progress = p; running = true;
        announceProgress("publish", `Sending: ${p.done} of ${p.total}`, p.done === 0, 15_000);
      }),
      events.publishDone.listen(({ payload: r }) => {
        report = r; running = false; progress = null; sends += 1;
        commands.publishStatus().then((s) => (jobs = s.jobs)).catch(() => {});
        // The result shows at the top of the sheet (it used to land below the fold).
        tick().then(() => body?.scrollTo({ top: 0, behavior: "smooth" }));
        if (!isLive(r)) announce(resultWords(r), !!(r.failed || r.problem));
      }),
    ];
    return () => { offs.forEach((o) => o.then((f) => f())); };
  });

  function close() {
    if (code) commands.publishSignInCancel();
    dlg.close();
    app.publishOpen = null;
  }
  async function signIn() {
    problem = null;
    try { code = await commands.publishSignIn(); } catch (e) { problem = problemText(e, "start signing in"); }
  }
  function cancelSignIn() { commands.publishSignInCancel(); code = null; }
  async function signOut() {
    try { await commands.publishSignOut(); } catch (e) { problem = problemText(e, "sign out"); }
    account = null; dests = []; dest = "";
  }
  async function go() {
    if (!chosen || !photos.length) return;
    problem = null; report = null; nothingToSend = null; sentTo = chosen;
    try {
      const b = bracket.trim();
      const st = await commands.publishStart(chosen, photos, send, share, useMarks && marksOn.length > 0, b || null, replace);
      plan = st.plan;
      skipped = st.plan.unchanged;
      if (b && chosen) brackets = { ...brackets, [chosen.id]: [b, ...(brackets[chosen.id] ?? []).filter((x) => x.toLowerCase() !== b.toLowerCase())].slice(0, 12) };
      if (st.job) running = true;
      else nothingToSend = `Nothing to send: ${plural(st.plan.unchanged, "photo")} ${st.plan.unchanged === 1 ? "is" : "are"} in the gallery as ${st.plan.unchanged === 1 ? "it is" : "they are"} now.`;
    } catch (e) { problem = problemText(e, "send the photos"); }
  }
  async function resume(id: string) {
    problem = null; report = null; skipped = 0;
    sentTo = jobs.find((j) => j.id === id)?.destination ?? sentTo;
    try { await commands.publishResume(id); running = true; } catch (e) { problem = problemText(e, "resume sending"); }
  }
  async function forget(id: string) { await commands.publishForget(id); jobs = jobs.filter((j) => j.id !== id); }
  function openGallery(url: string) { commands.publishOpen(url).catch((e) => (problem = problemText(e, "open the gallery"))); }
  const name = (p: string) => p.split(/[\\/]/).pop() ?? p;
  /** Everything this run meant to send went (a gallery to show off, not a list of problems). */
  const isLive = (r: Report) => !r.cancelled && !r.failed && !r.pending && !r.problem && r.sent + r.replaced > 0;
  const resultWords = (r: Report) => `${r.cancelled ? "Cancelled: " : ""}${r.sent} sent${r.replaced ? `, ${r.replaced} replaced` : ""}${skipped ? `, ${skipped} unchanged (not sent)` : ""}${r.duplicates ? `, ${r.duplicates} already there` : ""}${r.failed ? `, ${r.failed} failed` : ""}${r.pending ? `, ${r.pending} not sent yet` : ""}.`;
  const planWords = (p: PublishPlanView) => `${p.new} new${p.replace ? `, ${p.replace} to replace` : ""}${p.unchanged ? `, ${p.unchanged} already there as they are (not sent)` : ""}${p.changed && !replace ? `; ${p.changed} changed since sent would go as new copies` : ""}.`;
  const liveStats = (r: Report): MomentStat[] => [
    { value: fmtN(r.sent), label: "sent", tone: "ok" },
    ...(r.replaced ? [{ value: fmtN(r.replaced), label: "replaced" }] : []),
    ...(skipped ? [{ value: fmtN(skipped), label: "unchanged", tone: "muted" as const }] : []),
    ...(r.duplicates ? [{ value: fmtN(r.duplicates), label: "already there", tone: "muted" as const }] : []),
  ];
  async function copyLink(url: string) {
    try { await navigator.clipboard.writeText(url); say.note("Link copied."); }
    catch (e) { say.fail("copy the link", e); }
  }
  const pct = $derived(progress && progress.total ? Math.round(((progress.done + (progress.file_bytes ? progress.bytes / progress.file_bytes : 0)) / progress.total) * 100) : 0);
</script>

<dialog id="publish" class="sheet" bind:this={dlg} oncancel={(e) => { e.preventDefault(); close(); }}>
  <header>
    <h1>Publish to Nexxara</h1>
    <p>{src.title}</p>
  </header>
  {#if account && report && isLive(report)}
    {@const r = report}
    <!-- Safelight: the gallery is live. The Moment replaces the form and its footer (nothing left to
         send from here); Send more… brings the form back. -->
    <div class="body live" id="publish-result">
      {#if problem}<p class="problem" id="publish-problem" role="alert">{problem}</p>{/if}
      <Moment id="publish-live" icon="live" headline="The gallery is live."
        body={sentTo ? `In ${sentTo.subgroup} › ${sentTo.name}, ready for its guests.` : "Ready for its guests."} stats={liveStats(r)}>
        <button class="btn primary big" type="button" id="publish-done" onclick={close}>Done</button>
        {#if r.url}<button class="btn big" type="button" id="publish-open-gallery" onclick={() => openGallery(r.url!)}>Open gallery</button>
          <button class="btn big" type="button" id="publish-copy-link" onclick={() => copyLink(r.url!)}>Copy link</button>{/if}
        <button class="btn ghost big" type="button" id="publish-send-more" onclick={() => { report = null; }}>Send more…</button>
      </Moment>
    </div>
  {:else}
  <div class="body" bind:this={body}>
    {#if problem}<p class="problem" id="publish-problem" role="alert">{problem}</p>{/if}
    {#if loading}
      <p class="muted">Checking your Nexxara sign-in…</p>
    {:else if !account}
      <section id="publish-signin-box">
        {#if code}
          <p>Approve this code on the Nexxara page that opened in your browser (sign in there first if it asks):</p>
          <p class="code" id="publish-code">{code.user_code}</p>
          <p class="row">
            <button class="link" type="button" onclick={() => openGallery(code!.verification_uri_complete)}>Open the page again</button>
            <button class="link" type="button" id="publish-signin-cancel" onclick={cancelSignIn}>Cancel</button>
          </p>
          <p class="muted">Waiting for approval…</p>
        {:else}
          <p>Sign in to let Shotseer upload to the Nexxara galleries you can upload to. Shotseer gets a token that only uploads; it's kept in this computer's keychain, and you can revoke it in your Nexxara profile under Connected apps.</p>
          <button class="btn primary" type="button" id="publish-signin" onclick={signIn}>Sign in to Nexxara</button>
          <p class="muted small">{server}</p>
        {/if}
      </section>
    {:else}
      {#if report}
        <div class="result" id="publish-result">
          <p><b>{resultWords(report)}</b></p>
          {#if report.problem}<p class="problem">{report.problem}</p>{/if}
          {#if report.failed}<ul class="failures">{#each report.results.filter((r) => !r.ok) as r (r.photo)}<li>{name(r.photo)}: {r.error}</li>{/each}</ul>{/if}
          <p class="row">
            {#if report.url}<button class="btn" type="button" id="publish-open-gallery" onclick={() => openGallery(report!.url!)}>Open in Nexxara</button>{/if}
            {#if report.failed || report.pending}<button class="btn" type="button" id="publish-resume-now" onclick={() => resume(report!.job)}>Resume</button>{/if}
          </p>
        </div>
      {/if}
      <p class="who" id="publish-account">Signed in as <b>{account.name ?? account.email}</b>{account.name ? ` (${account.email})` : ""}{account.stored === "file" ? " · token in a private file (no keychain here)" : ""}
        <button class="link" type="button" id="publish-signout" onclick={signOut} disabled={running}>Sign out</button></p>

      {#each jobs as j (j.id)}
        <p class="resume" data-job={j.id}>An earlier publish to {j.destination.subgroup} › {j.destination.name} didn't finish: {j.left} of {plural(j.total, "photo")} left.
          <button class="btn small" type="button" id="publish-resume" disabled={running} onclick={() => resume(j.id)}>Resume</button>
          <button class="link" type="button" disabled={running} onclick={() => forget(j.id)}>Forget it</button></p>
      {/each}

      <label for="publish-dest">Gallery</label>
      {#if dests.length}
        <select id="publish-dest" bind:value={dest} disabled={running}>
          {#each groups as [g, ds] (g)}<optgroup label={g}>{#each ds as d (d.id)}<option value={d.id}>{d.name}{d.date ? ` (${d.date})` : ""}</option>{/each}</optgroup>{/each}
        </select>
        {#if chosen?.protected}<p class="muted small" id="publish-protected">This gallery has a password: Nexxara won't run its AI on it, so what Shotseer sends is all it gets.</p>{/if}
      {:else}
        <p class="muted" id="publish-no-dest">There's no gallery you can upload to. Ask the event's organiser for access in Nexxara.</p>
      {/if}

      <fieldset disabled={running}>
        <legend>What to send</legend>
        <label><input type="radio" name="publish-what" id="publish-what-picks" value="picks" bind:group={what} disabled={!src.picks.length} /> Picks in this day ({src.picks.length})</label>
        <label><input type="radio" name="publish-what" id="publish-what-selected" value="selected" bind:group={what} disabled={!src.selected.length} /> Selected photos ({src.selected.length})</label>
        <label for="publish-send" class="inline">As
          <select id="publish-send" bind:value={send}>
            <option value="original">The original (a RAW goes as its JPEG)</option>
            <option value="full">Full-size JPEG with your edits</option>
            <option value="web">Web size, 2560 px, with your edits</option>
          </select></label>
        {#if marksOn.length}
          <label><input type="checkbox" id="publish-watermarks" bind:checked={useMarks} /> Your watermarks ({marksOn.join(", ")})</label>
          {#if useMarks && send === "original"}<p class="muted small" id="publish-watermarks-original">They go on the JPEGs Shotseer makes; an original goes as it is. Choose a JPEG with your edits to put them on every photo.</p>{/if}
        {/if}
      </fieldset>

      <fieldset disabled={running || !chosen}>
        <legend>In the gallery</legend>
        <label for="publish-bracket">Bracket <span class="muted small">(a group in the gallery, such as "First dance"; empty: Nexxara groups them)</span></label>
        <input id="publish-bracket" type="text" list="publish-brackets" maxlength="200" bind:value={bracket} placeholder="None" onkeydown={(e) => e.stopPropagation()} />
        <datalist id="publish-brackets">{#each known as b (b)}<option value={b}></option>{/each}</datalist>
        {#if known.length}<p class="muted small" id="publish-bracket-known">Sent to this gallery before: {known.join(", ")}. (Nexxara doesn't list a gallery's brackets to apps, so only Shotseer's own are offered.)</p>{/if}
        <label class="switch"><input type="checkbox" id="publish-replace" bind:checked={replace} onchange={() => (replaceTouched = true)} /> Replace photos already in the gallery that changed <span class="muted small">(re-edited since they were sent: the gallery keeps their place, brackets and favourites)</span></label>
        <!-- Not the global `.summary` grid: it put each text run on its own row (a stray "." on a line). -->
        <p class="plan num" id="publish-plan">
          {#if planning && !plan}Reading the gallery…{:else if plan}
            <b>{plan.new} new</b>{planWords(plan).slice(`${plan.new} new`.length)}
            <span class="muted small">The gallery has {plural(plan.gallery_photos, "photo")}{plan.from_shotseer ? ", some from Shotseer" : ""}.</span>
          {/if}
        </p>
      </fieldset>

      <fieldset disabled={running}>
        <legend>What Shotseer tells Nexxara</legend>
        <label><input type="checkbox" id="publish-share-time" bind:checked={share.capture_time} /> When each photo was taken</label>
        <label><input type="checkbox" id="publish-share-keywords" bind:checked={share.keywords} /> Keywords</label>
        <label><input type="checkbox" id="publish-share-captions" bind:checked={share.captions} /> Titles and captions</label>
        <label><input type="checkbox" id="publish-share-quality" bind:checked={share.quality} /> Quality scores</label>
        <label><input type="checkbox" id="publish-share-faces" bind:checked={share.faces} /> Faces (how many, and where)</label>
        <label><input type="checkbox" id="publish-share-names" bind:checked={share.names} /> People's names <span class="muted small">only with their agreement: the gallery's viewers may see them</span></label>
        <label><input type="checkbox" id="publish-share-ai" bind:checked={share.ai} /> Let Nexxara's AI describe what Shotseer doesn't send</label>
      </fieldset>

      {#if running}
        <div class="progress" id="publish-progress">
          <div class="bar" role="progressbar" aria-label="Publishing" aria-valuemin="0" aria-valuemax="100" aria-valuenow={pct}><span style:width={`${pct}%`}></span></div>
          <p class="num">{progress ? `${progress.stage || "Sending"} · ${progress.done} of ${progress.total}${progress.current ? ` · ${progress.current}` : ""}` : "Starting…"}</p>
          <button class="btn small" type="button" id="publish-cancel" onclick={() => commands.publishCancel()}>Cancel</button>
        </div>
      {/if}
      {#if nothingToSend}<p class="muted" id="publish-nothing">{nothingToSend}</p>{/if}
    {/if}
  </div>
  <footer>
    <button class="btn" type="button" id="publish-close" onclick={close}>{running ? "Hide" : "Close"}</button>
    {#if account}<button class="btn primary" type="button" id="publish-go" disabled={running || !chosen || !photos.length} onclick={go}>Publish {plural(photos.length, "photo")}</button>{/if}
  </footer>
  {/if}
</dialog>

<style>
  .sheet { width: min(620px, calc(100vw - 32px)); max-height: calc(100vh - 48px); padding: 0; border: 1px solid var(--line); border-radius: var(--r3); background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  .sheet[open] { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; overflow: hidden; } /* stream F: one scroller, the body */
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  header p { margin: 0; color: var(--muted); }
  .body { overflow: auto; padding: 10px 24px 14px; display: grid; gap: 8px; align-content: start; }
  label { display: block; }
  label.inline { margin-top: 6px; }
  fieldset { border: 1px solid var(--line); border-radius: var(--r2); padding: 8px 12px 10px; margin: 4px 0 0; display: grid; gap: 4px; }
  legend { color: var(--muted); font-size: var(--step--1); padding: 0 4px; }
  #publish-bracket { padding: 6px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; }
  .plan { margin: 2px 0 0; }
  select { padding: 6px 8px; border-radius: var(--r2); border: 1px solid var(--line); background: var(--well); color: var(--fg); font: inherit; max-width: 100%; }
  .muted { color: var(--muted); margin: 0; }
  .small { font-size: var(--step--1); }
  .code { font: 600 var(--step-3)/1.2 var(--font-mono); letter-spacing: 0.12em; margin: 4px 0; }
  .row { display: flex; gap: 14px; align-items: center; margin: 0; }
  .who { margin: 0; }
  .resume { margin: 0; padding: 8px 10px; border-radius: var(--r2); background: var(--well); }
  .problem { margin: 0; color: var(--danger, oklch(0.65 0.2 25)); }
  .progress { display: grid; gap: 6px; }
  .progress p { margin: 0; color: var(--muted); font-size: var(--step--1); }
  .bar { height: 6px; border-radius: var(--r1); background: var(--well); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--accent); transition: width var(--t-glide); }
  .result p { margin: 0 0 6px; }
  .failures { margin: 0 0 6px; padding-left: 18px; font-size: var(--step--1); }
  /* A primary that can't act reads as neutral, never as washed-out violet. */
  footer .btn.primary:disabled { background: var(--well); color: var(--muted); border-color: var(--control-border); opacity: 1; }
  .body.live { padding: 14px 24px 24px; }
  .body.live :global(.moment) { box-shadow: none; padding: 8px 0 0; background: none; }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
</style>
