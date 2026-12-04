// Tidy up: old camera dumps, messy folders and exports merged into the library (Lightroom kept in sync).
import { commands } from "./bindings";
import { say, problemText } from "./messages.svelte";
import type { AppState } from "./state.svelte";
import type { MergeDone, MergeLog, MergeSummary, OldImports, Progress } from "./types";
import { fmtN } from "./format";

export interface TidyJob {
  picked: Set<string>;
  /** Folders the user added ("Add a folder…"): their days take the folder's name. */
  named: string[];
  exportsPicked: Set<string>;
  lightroom: string | null;
  summary: MergeSummary | null;
  loading: boolean;
  progress: Progress | null;
  done: MergeDone | null;
  error: string | null;
}

export class TidyFeature {
  /** Old imports found on this computer (null until looked for). */
  old = $state<OldImports | null>(null);
  /** The tidy-up in progress, once opened. */
  job = $state<TidyJob | null>(null);
  constructor(private app: AppState) {}

  async find() {
    try { this.old = await commands.findOldImports(); } catch { /* not critical */ }
  }
  /** Past tidy-ups (from their logs, so they survive restarts). */
  get past(): MergeLog[] { return (this.old?.merges ?? []) as MergeLog[]; }
  show() {
    say.clear();
    this.app.navigate({ kind: "tidy" });
    const o = this.old!;
    if (!this.job) this.job = { picked: new Set(o.dumps), named: [], exportsPicked: new Set(o.export_folders), lightroom: o.lightroom, summary: null, loading: false, progress: null, done: null, error: null };
    this.find();
  }
  async addFolder() {
    const t = this.job!;
    const p = await commands.pickFolder("Add a folder to tidy up", null);
    if (!p || t.named.includes(p) || t.picked.has(p)) return;
    t.named = [...t.named, p];
    t.summary = null;
  }
  removeFolder(p: string) {
    const t = this.job!;
    t.named = t.named.filter((x) => x !== p);
    t.summary = null;
  }
  async plan() {
    const t = this.job!, o = this.old!;
    t.loading = true; t.error = null; t.summary = null;
    try {
      t.summary = await commands.planOldImports([...t.picked], t.named, [...t.exportsPicked], o.library!, o.exports!, t.lightroom);
    } catch (e) { t.error = problemText(e, "plan the tidy-up"); }
    t.loading = false;
  }
  async start() {
    const t = this.job!;
    // Set before the call returns: a small merge can report done first.
    t.progress = { files_done: 0, files_total: t.summary!.originals, bytes_done: 0, bytes_total: 0, current: "Starting…" };
    t.done = null;
    try {
      await commands.runMerge();
    } catch (e) {
      if (!t.done) t.progress = null;
      say.fail("start the tidy-up", e);
    }
  }
  /** Stop after the file being moved; Undo puts back what moved. */
  stop() { commands.cancelImport(); }
  async onDone(d: MergeDone) {
    const t = this.job;
    if (!t) return;
    t.progress = null; t.done = d; t.summary = null; t.named = [];
    if (d.failed) say.problem(d.failed);
    else say.note(`${d.stopped ? "Stopped: " : ""}${fmtN(d.moved + d.exports_moved)} files are in the library now.`);
    await this.app.refreshLibraries();
    await this.find();
  }
  /** Ask first: Undo moves every file back. */
  confirmUndo(m: { log: string; files: number; when: string; catalog: string | null }) {
    this.app.confirm = {
      title: `Undo the tidy-up of ${m.when}?`,
      body: `${fmtN(m.files)} files move back to the folders they came from (originals that were copied and kept stay as they are; only their library copies go).${m.catalog ? " Lightroom is pointed back at them; nothing you did in Lightroom since is lost." : ""}`,
      items: m.catalog ? [{ k: "Lightroom catalog", v: [m.catalog] }] : [],
      go: "Undo tidy-up",
      onGo: () => this.undo(m.log),
    };
  }
  async undo(log: string) {
    try {
      const [n, errs] = await commands.undoMerge(log);
      if (errs.length) say.problem(`Moved ${fmtN(n)} files back. ${errs.length} couldn't be: ${errs[0][1]}`);
      else say.note(`Moved ${fmtN(n)} files back.`);
      if (this.job?.done?.log === log) this.job.done = null;
      await this.app.refreshLibraries();
      await this.find();
    } catch (e) { say.fail("undo the tidy-up", e); }
  }
  // ---- Lightroom already has these photos (J6-02): asked once; the choice is saved in Settings.
  private heldAsked = false;
  onLightroomHeld() {
    if (this.heldAsked || this.app.confirm) return;
    this.heldAsked = true;
    this.app.confirm = {
      title: "Lightroom already has these photos",
      body: "Siftshot didn't create a sidecar (.xmp) for them yet: if Lightroom then reads metadata from files, work that lives only in its catalog could be replaced. In Lightroom, first select them and use Metadata › Save Metadata to Files. Your marks are safe in Siftshot either way.",
      items: [],
      go: "Write sidecars anyway",
      onGo: () => this.heldChoice(true),
      cancel: "Only for new photos",
      onCancel: () => this.heldChoice(false),
    };
  }
  private async heldChoice(write: boolean) {
    try {
      const [n, errs] = await commands.lightroomHeldChoice(write);
      if (this.app.settings) this.app.settings.xmp.in_catalog = write ? "write" : "new";
      if (write && errs.length) say.problem(`Wrote ${fmtN(n)} sidecars; ${errs.length} failed: ${errs[0][1]}`);
      else say.note(write ? `Wrote ${fmtN(n)} sidecars. Change this in Settings › Lightroom Classic.` : "Only photos Lightroom doesn't have get a sidecar. Change this in Settings › Lightroom Classic.");
    } catch (e) { say.fail("save the Lightroom choice", e); }
  }
}
