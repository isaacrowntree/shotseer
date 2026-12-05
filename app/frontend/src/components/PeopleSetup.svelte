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
      body: "Every face Shotseer found, its identity data and every name you gave are deleted from this library, and People is switched off. Your photos aren't touched.",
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

<div class="people" id="set-people">
  <div class="sgroup">
    <div class="srow">
      <div class="stext"><label for="set-people-on">Recognise the people in my photos</label>
        <span class="hint">Faces and names are never uploaded, and sync sends them only to your own main library when you let it (below). Off until you switch it on.</span></div>
      <span class="switch"><input type="checkbox" id="set-people-on" bind:checked={value.enabled} /></span>
    </div>
    {#if value.enabled}
      <div class="srow stack q" role="radiogroup" aria-labelledby="set-people-q">
        <span class="legend" id="set-people-q">Do you use Shotseer for paid or commercial work?</span>
        <span class="answers">
          <label class="check"><input type="radio" name="people-commercial" id="set-people-no" checked={!commercial} onchange={() => (commercial = false)} />No</label>
          <label class="check"><input type="radio" name="people-commercial" id="set-people-yes" checked={commercial} onchange={() => (commercial = true)} />Yes</label>
        </span>
        {#if !commercial}
          <span class="hint" id="set-people-terms">Uses ArcFace, the more accurate model. {terms} It's downloaded from InsightFace when you install components.</span>
        {:else}
          <span class="hint">Uses SFace (OpenCV, Apache-2.0), which is free for any use.</span>
        {/if}
      </div>
      <div class="srow">
        <div class="stext"><label for="set-people-xmp">Write names as Lightroom keywords</label><span class="hint">Under the keyword "People".</span></div>
        <span class="switch"><input type="checkbox" id="set-people-xmp" bind:checked={value.xmp_names} /></span>
      </div>
      <div class="srow">
        <div class="stext"><label for="set-people-sync">Sync faces and names between my computers</label>
          <span class="hint">With this on here and on your other computer, sync brings the faces it found and the names you gave along with the photos. Off by default. Copying photos into another library always brings them.</span></div>
        <span class="switch"><input type="checkbox" id="set-people-sync" bind:checked={value.sync_names} /></span>
      </div>
      {#if people.status?.enabled && people.status.note}<p class="srow hint" id="people-note">{people.status.note}</p>{/if}
    {/if}
  </div>
  {#if people.status?.faces}
    <div class="sgroup">
      <div class="srow">
        <div class="stext"><span class="label">Faces in this library</span><span class="hint">{people.status.faces} faces and {people.status.persons} people.</span></div>
        <button class="btn" type="button" id="people-forget-all" onclick={forget}>Forget all faces…</button>
      </div>
    </div>
  {/if}
</div>

<style>
  .people { display: grid; gap: 14px; }
  .q { gap: 8px; }
  .q .legend { color: var(--fg); }
  .answers { display: flex; gap: 18px; }
</style>
