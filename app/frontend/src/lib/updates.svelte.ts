// Updates & components: Siftshot itself (Velopack) and its downloads (ffmpeg, AI runtime, model…).
// stream ONBOARD: installs run in the background (the sheet can close; the sidebar shows progress),
// Cancel, per-row Reinstall / Remove, plain sentences with the raw detail behind "Details", a
// persistent "updates available" state, and "Later" remembered.
import { commands } from "./bindings";
import { say, problemText } from "./messages.svelte";
import type { AppState } from "./state.svelte";
import type { AppUpdate, ComponentProblem, ComponentProgress, ComponentsDone, ComponentStatus, UpdatesAvailable } from "./types";

export class UpdatesFeature {
  /** Siftshot's own version and update (null until checked). */
  app = $state<AppUpdate | null>(null);
  appProgress = $state<number | null>(null);
  open = $state(false);
  rows = $state<ComponentStatus[] | null>(null);
  checking = $state(false);
  installing = $state(false);
  /** Which rows the running install is for (the sidebar names them). */
  installingIds = $state<string[]>([]);
  progress = $state<Record<string, ComponentProgress>>({});
  error = $state<string | null>(null);
  problems = $state<ComponentProblem[]>([]);
  cancelled = $state(false);
  restart = $state(false);
  done = $state(false);
  /** What the last check found waiting (kept between checks: the badge). */
  pending = $state<UpdatesAvailable>({ app: null, components: [] });
  constructor(private root: AppState) {}

  get waiting() { return !!this.pending.app || this.pending.components.length > 0; }

  async refreshPending() {
    try { this.pending = await commands.updatesPending(); } catch { /* keep what we had */ }
  }
  async show() {
    this.open = true;
    if (this.installing) return;
    await this.check();
  }
  async check() {
    this.checking = true;
    this.error = null;
    try { const u = await commands.updatesCheck(); this.app = u.app; this.rows = u.components; } catch (e) { this.error = problemText(e, "check for updates"); }
    this.checking = false;
    this.refreshPending();
  }
  /** Install `ids` (null: everything missing or out of date) in the background. */
  async install(ids: string[] | null = null) {
    this.installing = true;
    this.installingIds = ids ?? (this.rows ?? []).filter((r) => r.action === "install" || r.action === "update").map((r) => r.id);
    this.done = false;
    this.error = null;
    this.problems = [];
    this.cancelled = false;
    this.progress = {};
    try { await commands.componentsInstall(ids); } catch (e) { this.installing = false; this.error = problemText(e, "start the download"); }
  }
  cancel() { commands.componentsCancel().catch(() => {}); }
  async remove(r: ComponentStatus) {
    try { await commands.componentsRemove(r.id); } catch (e) { this.error = problemText(e, `remove ${r.title}`); return; }
    say.note(`${r.title} removed. Install it again any time from here.`);
    await this.afterChange();
  }
  /** "Later": don't offer the downloads at startup again (features that need one still offer it). */
  later() { commands.componentsLater().catch(() => {}); }
  async updateApp() {
    this.error = null;
    this.appProgress = 0;
    try { await commands.appUpdateInstall(); } catch (e) { this.appProgress = null; this.error = problemText(e, "update Siftshot"); }
  }
  /** Overall progress of the running install, 0–100, and what it's on. */
  get overall(): { pct: number; what: string } {
    const ps = Object.values(this.progress);
    const got = ps.reduce((a, p) => a + p.got, 0), total = ps.reduce((a, p) => a + p.total, 0);
    const cur = ps[ps.length - 1];
    const title = cur ? (this.rows?.find((r) => r.id === cur.id)?.title ?? cur.id) : "";
    return { pct: total ? Math.min(100, Math.round((100 * got) / total)) : 0, what: title };
  }
  private async afterChange() {
    try { this.rows = await commands.componentsCheck(); } catch { /* keep the old list */ }
    this.root.info = await commands.appInfo();
    this.root.refreshAi();
    this.root.dayCache.clear();
    this.refreshPending();
  }
  async onDone(d: ComponentsDone) {
    this.installing = false;
    this.installingIds = [];
    this.error = d.cancelled ? null : d.error;
    this.problems = d.cancelled ? [] : d.problems;
    this.cancelled = d.cancelled;
    this.restart = d.restart;
    this.done = !d.error;
    if (!this.open) {
      // Finished in the background: say so once, with the way back to the details.
      if (d.cancelled) say.note("Download cancelled. What was installed still works.");
      else if (d.error) say.problem(`${d.problems[0]?.title ?? "A download"} didn't install: ${d.problems[0]?.problem.sentence ?? ""}`, { label: "Details", run: () => this.show() });
      else if (d.installed.length) say.note(d.restart ? "Downloaded. Restart Siftshot to finish." : "Downloads installed.", d.restart ? { label: "Details", run: () => this.show() } : undefined);
    }
    await this.afterChange();
  }
}
