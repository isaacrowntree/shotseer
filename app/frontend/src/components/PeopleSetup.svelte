<script lang="ts">
  // Settings › People (ADR 0018): the opt-in, the one question that picks the model, the
  // licence line for ArcFace, and "Forget all faces". Edits the settings being saved (`value`);
  // forgetting acts at once.
  import { app } from "../lib/state.svelte";
  import { people } from "../lib/people.svelte";
  import { say } from "../lib/messages.svelte";
  import type { PeopleSettings_Serialize as PeopleSettings } from "../lib/bindings";
  let { value }: { value: PeopleSettings } = $props();
  people.init();
  // The answer as the radio shows it: No unless they said Yes.
  let commercial = $state(false);
  $effect.pre(() => { commercial = value.commercial === true; });
  const terms = $derived(people.status?.terms ?? "");
  $effect(() => {
    if (!value.enabled) return;
    value.commercial = commercial;
    // Answering No accepts InsightFace's terms (the summary shown here), recorded with its version and when.
    if (commercial) value.arcface_terms = null;
    else if (people.status && !value.arcface_terms?.startsWith(people.status.terms_version))
      value.arcface_terms = `${people.status.terms_version} @ ${new Date().toISOString().slice(0, 19)}Z`;
  });
  function forget() {
    app.confirm = {
      title: "Forget all faces?",
      body: "Every face Siftshot found, its identity data and every name you gave are deleted from this library, and People is switched off. Your photos aren't touched.",
      items: [],
      go: "Forget all faces",
      onGo: async () => {
        try {
          await people.forgetAll();
          value.enabled = false;
          say.note("Every face and name is forgotten.");
        } catch (e) { say.fail("forget the faces", e); }
      },
    };
  }
</script>

<section class="people" id="set-people">
  <h2>People</h2>
  <label class="check"><input type="checkbox" id="set-people-on" bind:checked={value.enabled} />Recognise the people in my photos</label>
  <span class="hint">Finds faces and groups them by person, so you can show only the shots with someone in them. Everything stays on this
    computer: faces and names are never uploaded, and sync sends them only to your own main library when you let it (below). Off until you switch it on.</span>
  {#if value.enabled}
    <fieldset class="q">
      <legend>Do you use Siftshot for paid or commercial work?</legend>
      <label class="check"><input type="radio" name="people-commercial" id="set-people-no" checked={!commercial} onchange={() => (commercial = false)} />No</label>
      <label class="check"><input type="radio" name="people-commercial" id="set-people-yes" checked={commercial} onchange={() => (commercial = true)} />Yes</label>
      {#if !commercial}
        <span class="hint" id="set-people-terms">Uses ArcFace, the more accurate model. {terms} It's downloaded from InsightFace when you install components.</span>
      {:else}
        <span class="hint">Uses SFace (OpenCV, Apache-2.0), which is free for any use.</span>
      {/if}
    </fieldset>
    <label class="check"><input type="checkbox" id="set-people-xmp" bind:checked={value.xmp_names} />Write names as Lightroom keywords (under "People")</label>
    <label class="check"><input type="checkbox" id="set-people-sync" bind:checked={value.sync_names} />Sync faces and names between my computers</label>
    <span class="hint">With this on here and on your other computer, sync brings the faces it found and the names you gave along with the photos. Off by default. Copying photos into another library always brings them.</span>
    {#if people.status?.enabled && people.status.note}<span class="hint" id="people-note">{people.status.note}</span>{/if}
  {/if}
  {#if people.status?.faces}
    <div class="row"><button class="btn" type="button" id="people-forget-all" onclick={forget}>Forget all faces…</button>
      <span class="hint">{people.status.faces} faces and {people.status.persons} people in this library.</span></div>
  {/if}
</section>

<style>
  .people { display: grid; gap: 10px; }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
  .q { display: grid; gap: 6px; margin: 0; padding: 8px 12px 10px; border: 1px solid var(--line); border-radius: var(--r2); }
  .q legend { padding: 0 4px; color: var(--fg); }
  .row { display: grid; gap: 5px; justify-items: start; }
</style>
