<script lang="ts">
  // Pairing: the code from the QR code's address (filled in), or typed from Settings › Phone.
  import * as api from "./api";
  import { announce } from "../lib/announce";

  let { code: initial = "", note = "", onpaired }: { code?: string; note?: string; onpaired: () => void } = $props();
  let code = $state("");
  let busy = $state(false);
  let error = $state("");

  $effect(() => {
    if (initial) {
      code = initial;
      void go();
    }
  });

  function phoneName(): string {
    const ua = navigator.userAgent;
    if (/iPhone/.test(ua)) return "iPhone";
    if (/iPad/.test(ua)) return "iPad";
    if (/Android/.test(ua)) return "Android phone";
    return "Phone";
  }

  async function go(e?: Event) {
    e?.preventDefault();
    if (!code.trim() || busy) return;
    busy = true;
    error = "";
    try {
      await api.pair(code, phoneName());
      announce("Paired");
      onpaired();
    } catch (err) {
      error = (err as Error).message;
      announce(error, true);
    } finally {
      busy = false;
    }
  }
</script>

<main class="pair">
  <img src="/icon-192.png" alt="" width="72" height="72" />
  <h1>Siftshot on this phone</h1>
  {#if note}<p class="note">{note}</p>{/if}
  <p>On the computer, open Siftshot › Settings › Phone and choose <strong>Pair a phone</strong>. Scan its QR code with the camera, or type the code here.</p>
  <form onsubmit={go}>
    <label for="code">Pairing code</label>
    <input id="code" bind:value={code} autocomplete="one-time-code" autocapitalize="characters" spellcheck="false" placeholder="7KQ2M-X9D4R" inputmode="text" />
    <button class="primary" type="submit" disabled={busy || !code.trim()}>{busy ? "Pairing…" : "Pair"}</button>
  </form>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <p class="small">Only phones you pair can see your library. You can revoke this phone from the computer at any time.</p>
</main>

<style>
  .pair { max-width: 28rem; margin: 0 auto; padding: calc(env(safe-area-inset-top) + 32px) 20px 32px; text-align: center; }
  h1 { font-size: var(--step-3); margin: 12px 0; }
  p { color: var(--stage-muted); }
  form { display: grid; gap: 10px; margin: 24px 0; text-align: left; }
  label { font-size: var(--step-0); color: var(--stage-muted); }
  input { min-height: 52px; font-size: var(--step-3); letter-spacing: 0.08em; text-align: center; background: var(--stage-well); border: 1px solid var(--stage-line); border-radius: var(--r2); text-transform: uppercase; }
  input:focus-visible { outline: 2px solid var(--focus); }
  .error { color: var(--danger); }
  .note { color: var(--warn); }
  .small { font-size: var(--step-0); }
  img { border-radius: var(--r3); }
</style>
