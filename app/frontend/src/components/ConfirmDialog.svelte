<script lang="ts">
  import { app } from "../lib/state.svelte";
  const c = $derived(app.confirm!);
  let dlg: HTMLDialogElement;
  $effect(() => { dlg.showModal(); });
  function close(go: boolean) {
    const fn = c.onGo, other = c.onCancel; // onCancel: a real second choice (SAFE-DATA), not Escape
    dlg.close();
    app.confirm = null;
    if (go) fn();
    else other?.();
  }
</script>

<dialog id="confirm" class="sheet" bind:this={dlg} oncancel={() => (app.confirm = null)}>
  <form method="dialog" onsubmit={(e) => { e.preventDefault(); close((e.submitter as HTMLButtonElement)?.value === "go"); }}>
    <header><h1>{c.title}</h1><p>{c.body}</p></header>
    <div class="body">
      <ul>{#each c.items as it (it.k)}<li><span class="k">{it.k}</span>{#each it.v as v (v)}<span class="v"><bdi>{v}</bdi></span>{/each}</li>{/each}</ul>
    </div>
    <footer><button class="btn" value="cancel" type="submit">{c.cancel ?? "Cancel"}</button><button class="btn primary" value="go" type="submit">{c.go}</button></footer>
  </form>
</dialog>

<style>
  .sheet { width: min(470px, calc(100vw - 32px)); padding: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); color: var(--fg); box-shadow: 0 30px 80px oklch(0 0 0 / 0.45); }
  .sheet::backdrop { background: oklch(0.1 0 0 / 0.55); backdrop-filter: blur(3px); }
  header { padding: 20px 24px 6px; }
  h1 { margin: 0 0 4px; font: 600 var(--step-3)/1.2 var(--font-display); }
  p { margin: 0; color: var(--muted); }
  .body { padding: 14px 24px; }
  ul { display: grid; gap: 10px; margin: 0; padding: 0; list-style: none; }
  li { display: grid; gap: 2px; padding: 10px 12px; background: var(--well); border-radius: 8px; min-width: 0; }
  .k { font-weight: 600; }
  .v { font: 400 var(--step--1) var(--font-mono); color: var(--muted); direction: rtl; text-align: left; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .v bdi { direction: ltr; }
  footer { display: flex; justify-content: flex-end; gap: 10px; padding: 14px 24px 18px; border-top: 1px solid var(--line); }
</style>
