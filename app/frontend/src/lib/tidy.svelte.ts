// Tidy up: old camera dumps and exports merged into the library (Lightroom kept in sync).
import { api } from "./api";
import type { AppState } from "./state.svelte";
import type { MergeDone, MergeSummary, OldImports, Progress } from "./types";

export interface TidyJob {
  picked: Set<string>;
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
    try { this.old = await api.findOldImports(); } catch { /* not critical */ }
  }
  show() {
    this.app.hideToast();
    this.app.navigate({ kind: "tidy" });
    const o = this.old!;
    if (!this.job) this.job = { picked: new Set(o.dumps), exportsPicked: new Set(o.export_folders), lightroom: o.lightroom, summary: null, loading: false, progress: null, done: null, error: null };
    this.find();
  }
  async plan() {
    const t = this.job!, o = this.old!;
    t.loading = true; t.error = null; t.summary = null;
    try {
      t.summary = await api.planOldImports({ dumps: [...t.picked], named: [], exportFolders: [...t.exportsPicked], library: o.library!, exports: o.exports!, lightroom: t.lightroom });
    } catch (e) { t.error = String(e); }
    t.loading = false;
  }
  async start() {
    const t = this.job!;
    // Set before the call returns: a small merge can report done first.
    t.progress = { files_done: 0, files_total: t.summary!.originals, bytes_done: 0, bytes_total: 0, current: "Starting…" };
    t.done = null;
    try {
      await api.runMerge();
    } catch (e) {
      if (!t.done) t.progress = null;
      this.app.showToast(String(e), true);
    }
  }
  async onDone(d: MergeDone) {
    const t = this.job;
    if (!t) return;
    t.progress = null; t.done = d; t.summary = null;
    this.app.showToast(d.failed ? d.failed : `Merged ${(d.moved + d.exports_moved).toLocaleString()} files.`, !!d.failed);
    await this.app.refreshLibraries();
  }
  async undo() {
    const d = this.job!.done!;
    try {
      const [n, errs] = await api.undoMerge(d.log!);
      this.app.showToast(errs.length ? `Moved ${n.toLocaleString()} files back. ${errs.length} could not be moved.` : `Moved ${n.toLocaleString()} files back and restored Lightroom.`, !!errs.length);
      this.job!.done = null;
      await this.app.refreshLibraries();
    } catch (e) { this.app.showToast(String(e), true); }
  }
}
