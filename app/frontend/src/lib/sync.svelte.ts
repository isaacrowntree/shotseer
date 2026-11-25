// Main library ⇄ travel machine: this computer's role, pairing, sending, freeing space.
import { commands } from "./bindings";
import type { AppState } from "./state.svelte";
import type { Keep, Role, ServerEvent, SyncDone, SyncProgress, SyncStatus } from "./types";

export class SyncFeature {
  status = $state<SyncStatus | null>(null);
  loading = $state(false);
  code = $state<string | null>(null);
  progress = $state<SyncProgress | null>(null);
  done = $state<SyncDone | null>(null);
  freed = $state<[number, number] | null>(null);
  /** "Keep everything" chosen after this push: nothing to delete, nothing to ask the main library. */
  keptAll = $state(false);
  /** A delete pass is running (one at a time). */
  freeing = $state(false);
  /** The "delete these files?" question is showing. */
  confirmFree = $state(false);
  error = $state<string | null>(null);
  pushing = $state(false);
  received = 0;
  receivingFrom: string | null = null;
  constructor(private app: AppState) {}

  async show() {
    this.app.navigate({ kind: "sync" });
    await this.refresh();
  }
  async refresh() {
    this.loading = true;
    try { this.status = await commands.syncStatus(); this.error = null; } catch (e) { this.error = String(e); }
    this.loading = false;
  }
  async setRole(role: Role, name: string | null = null) {
    try { await commands.setSync(role, name, null); } catch (e) { this.app.showToast(String(e), true); }
    this.code = null;
    await this.refresh();
  }
  async showPairCode() { this.code = await commands.pairCode(); }
  async pairWith(addr: string, code: string) {
    try {
      const name = await commands.pairWith(addr, code);
      this.app.showToast(`Paired with ${name}. This computer sends its shots there.`);
      await this.refresh();
      return true;
    } catch (e) { this.app.showToast(String(e), true); return false; }
  }
  async push() {
    if (this.pushing) return;
    this.pushing = true;
    this.done = null; this.freed = null; this.keptAll = false; this.confirmFree = false; this.error = null;
    this.progress = { files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, current: "Finding the main library…" };
    try { await commands.syncPush(); } catch (e) { this.progress = null; this.error = String(e); this.pushing = false; }
  }
  onDone(d: SyncDone) {
    this.progress = null; this.done = d; this.error = d.error; this.pushing = false;
  }
  async free(keep: Keep) {
    this.confirmFree = false;
    if (keep === "all") { this.keptAll = true; return; } // nothing to delete
    if (this.freeing) return;
    this.freeing = true;
    try {
      this.freed = await commands.syncFree(keep);
      await this.app.refreshLibraries();
      this.app.dayCache.clear();
    } catch (e) { this.app.showToast(String(e), true); }
    this.freeing = false;
  }
  private receivedTimer: ReturnType<typeof setTimeout> | undefined;
  onServerEvent(e: ServerEvent) {
    if (e.kind === "paired") { this.app.showToast(`Paired with ${e.name}.`); this.code = null; this.refresh(); }
    else if (e.kind === "received" && !e.existed) {
      this.received++; this.receivingFrom = e.from;
      clearTimeout(this.receivedTimer);
      // One quiet notice per batch, once arrivals pause.
      this.receivedTimer = setTimeout(() => {
        this.app.showToast(`Received ${this.received.toLocaleString()} new shots from ${this.receivingFrom}.`);
        this.received = 0; this.app.refreshLibraries(); this.app.dayCache.clear();
      }, 4000);
    } else if (e.kind === "failed") this.app.showToast(`${e.from}: ${e.rel} failed (${e.error})`, true);
  }
}
