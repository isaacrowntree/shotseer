// Main library ⇄ travel machine: this computer's role, pairing, sending, freeing space.
import { commands } from "./bindings";
import { say, problemOf, problemText } from "./messages.svelte";
import type { AppState } from "./state.svelte";
import type { Freed, Keep, Role, ServerEvent, SyncDone, SyncProgress, SyncStatus } from "./types";

export class SyncFeature {
  status = $state<SyncStatus | null>(null);
  loading = $state(false);
  code = $state<string | null>(null);
  /** Seconds the shown pairing code still works (0: expired, used or tried five times). */
  codeLeft = $state(0);
  progress = $state<SyncProgress | null>(null);
  /** When the current send started sending bytes (for the rate and time left). */
  started: { at: number; bytes: number } | null = null;
  done = $state<SyncDone | null>(null);
  freed = $state<Freed | null>(null);
  /** "Keep everything" chosen after this push: nothing to delete, nothing to ask the main library. */
  keptAll = $state(false);
  /** A delete pass is running (one at a time). */
  freeing = $state(false);
  /** The "delete these files?" question is showing. */
  confirmFree = $state(false);
  error = $state<string | null>(null);
  pushing = $state(false);
  /** Main library: a travel computer is sending right now. */
  receiving = $state<{ from: string; files: number; current: string } | null>(null);
  received = 0;
  receivingFrom: string | null = null;
  private codeTimer: ReturnType<typeof setInterval> | undefined;
  constructor(private app: AppState) {}

  async show() {
    this.app.navigate({ kind: "sync" });
    await this.refresh();
  }
  async refresh() {
    this.loading = true;
    try {
      this.status = await commands.syncStatus(); this.error = null;
      // The last send's report is kept across restarts: its freeing choice stays open.
      if (!this.done && !this.pushing && this.status.last) this.done = this.status.last as SyncDone;
    } catch (e) { this.error = problemText(e, "read the sync settings"); }
    this.loading = false;
  }
  async setRole(role: Role, name: string | null = null) {
    try { await commands.setSync(role, name, null, null); } catch (e) { say.fail("change this computer's sync role", e); }
    this.code = null;
    await this.refresh();
  }
  async setKeepDays(days: number) {
    if (!this.status || !(days >= 1)) return;
    try { await commands.setSync(this.status.role, null, null, Math.round(days)); } catch (e) { say.fail("change how long travel copies are kept", e); }
    await this.refresh();
  }
  async showPairCode() {
    this.code = await commands.pairCode();
    this.codeLeft = 600;
    clearInterval(this.codeTimer);
    // The main library is the judge (ten minutes, five tries): ask it every second while shown.
    this.codeTimer = setInterval(async () => {
      const left = await commands.pairCodeLeft().catch(() => null);
      this.codeLeft = left ?? 0;
      if (!left) clearInterval(this.codeTimer);
    }, 1000);
  }
  async forget(id: string, name: string) {
    try {
      await commands.syncForget(id);
      say.note(`Forgot ${name}.`);
      this.done = null; this.freed = null;
    } catch (e) { say.fail(`forget ${name}`, e); }
    await this.refresh();
  }
  async pairWith(addr: string, code: string) {
    try {
      const name = await commands.pairWith(addr, code);
      say.note(`Paired with ${name}. This computer sends its shots there.`);
      await this.refresh();
      return true;
    } catch (e) {
      const p = problemOf(e);
      if (/wrong code|expired|five times|no pairing code/i.test(`${p.sentence} ${p.detail}`))
        say.problem("That code didn't work. On the main library, open Sync and press Pair a travel computer for a new one.");
      else say.fail("pair with the main library", e);
      return false;
    }
  }
  async push() {
    if (this.pushing) return;
    this.pushing = true;
    this.done = null; this.freed = null; this.keptAll = false; this.confirmFree = false; this.error = null; this.started = null;
    this.progress = { files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, current: "Finding the main library…" };
    try { await commands.syncPush(); } catch (e) { this.progress = null; this.error = problemText(e, "send to the main library"); this.pushing = false; }
  }
  onProgress(p: SyncProgress) {
    if (!this.started && p.bytes_done > 0) this.started = { at: Date.now(), bytes: p.bytes_done };
    this.progress = p;
  }
  /** "about 25 min left · 28 MB/s", once enough has gone to tell. */
  eta(): string {
    const p = this.progress, s = this.started;
    if (!p || !s || !p.bytes_total) return "";
    const secs = (Date.now() - s.at) / 1000, rate = (p.bytes_done - s.bytes) / Math.max(secs, 0.001);
    if (secs < 3 || rate <= 0) return "";
    const left = (p.bytes_total - p.bytes_done) / rate;
    const t = left < 90 ? "under 2 min" : left < 3600 ? `about ${Math.round(left / 60)} min` : `about ${(left / 3600).toFixed(1)} h`;
    return `${t} left · ${(rate / 1e6).toFixed(0)} MB/s`;
  }
  onDone(d: SyncDone) {
    this.progress = null; this.done = d; this.error = d.error; this.pushing = false;
    this.refresh();
  }
  async free(keep: Keep) {
    this.confirmFree = false;
    if (this.freeing) return;
    if (keep === "all") {
      this.keptAll = true;
      try { await commands.syncFree(keep); } catch { /* the choice is only remembered */ }
      return;
    }
    this.freeing = true;
    try {
      this.freed = await commands.syncFree(keep);
      await this.app.refreshLibraries();
      this.app.dayCache.clear();
      await this.refresh();
    } catch (e) { say.fail("free the travel copies", e); }
    this.freeing = false;
  }
  private receivedTimer: ReturnType<typeof setTimeout> | undefined;
  onServerEvent(e: ServerEvent) {
    if (e.kind === "paired") { say.note(`Paired with ${e.name}.`); this.code = null; clearInterval(this.codeTimer); this.refresh(); }
    else if (e.kind === "receiving") {
      this.receiving = { from: e.from, files: (this.receiving?.from === e.from ? this.receiving.files : 0), current: e.rel };
    } else if (e.kind === "received" && !e.existed) {
      this.received++; this.receivingFrom = e.from;
      this.receiving = { from: e.from, files: (this.receiving?.files ?? 0) + 1, current: e.rel };
      if (e.backup_error) say.problem(`${e.rel} arrived, but wasn't backed up: ${e.backup_error}`);
      clearTimeout(this.receivedTimer);
      // One quiet notice per batch, once arrivals pause.
      this.receivedTimer = setTimeout(() => {
        say.note(`Received ${this.received.toLocaleString()} new shots from ${this.receivingFrom}. In Lightroom Classic, Synchronize Folder to see them.`);
        this.received = 0; this.receiving = null; this.app.refreshLibraries(); this.app.dayCache.clear();
      }, 4000);
    } else if (e.kind === "meta" && e.kept) {
      say.note(`${e.from}: ${e.kept.toLocaleString()} marks were changed more recently here; kept this computer's.`);
    } else if (e.kind === "failed") say.problem(e.rel ? `${e.from}: ${e.rel} failed (${e.error})` : `${e.from} tried to send: ${e.error}`);
  }
}
