<script lang="ts">
  // stream E (E-A5): your culling profile. Suggestions keep about the share of a day you usually keep,
  // ranked by a model learned from your own picks (Lightroom's too, once read back from sidecars).
  // It is one file: see it, reset it, take it to another computer or share it with a second shooter.
  import { commands } from "../lib/bindings";
  import type { ProfileInfo } from "../lib/bindings";
  import { say, problemText } from "../lib/messages.svelte";

  let info = $state<ProfileInfo | null>(null);
  let none = $state<string | null>(null);
  const load = () => commands.profileInfo().then((i) => { info = i; none = null; }).catch((e) => { none = problemText(e, "read the culling profile"); });
  $effect(() => { load(); });
  async function act(f: () => Promise<unknown>, done?: string) {
    try { const r = await f(); await load(); if (done && r !== null) say.note(done); } catch (e) { say.fail("change the culling profile", e); }
  }
</script>

<h2 id="set-profile">Culling profile</h2>
{#if info}
  <div class="row" id="profile">
    <span class="hint">{#if info.learned}Learned from {info.picks} picks ({info.trained_on} photos){info.from ? `, ${info.from}` : ""}; suggestions keep about {Math.round((info.keep_share ?? 0.15) * 100)}% of a day.
      {:else if info.since_ms != null}Reset: it learns again from the picks you make from now on (about 20 are needed).
      {:else}Nothing learned yet: it learns from your picks (about 20 are needed), Lightroom's included once read back from sidecars.{/if}
      No account: the profile is this file. <span class="mono">{info.path}</span></span>
    <span class="acts">
      <label class="check"><input type="checkbox" id="profile-learning" checked={info.learning} onchange={(e) => act(() => commands.profileLearning((e.currentTarget as HTMLInputElement).checked))} />Learn from my picks</label>
      <button class="btn" type="button" id="profile-export" disabled={!info.learned} onclick={() => act(() => commands.profileExport(), "Profile saved.")}>Save to a file…</button>
      <button class="btn" type="button" id="profile-import" onclick={() => act(() => commands.profileImport(), "Profile in use. It stays as it is until you tick Learn from my picks.")}>Use a profile from a file…</button>
      <button class="btn" type="button" id="profile-reset" onclick={() => act(() => commands.profileReset(), "Profile reset.")}>Reset</button>
    </span>
  </div>
{:else if none}<span class="hint">{none}</span>{/if}

<style>
  .row { display: grid; gap: 5px; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  h2 { margin: 0; font: 600 var(--step-1) var(--font-display); }
</style>
