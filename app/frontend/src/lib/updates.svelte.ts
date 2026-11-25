// Updates: Siftshot itself (Velopack) and its components (ffmpeg, AI runtime, model).
import { commands } from "./bindings";
import type { AppState } from "./state.svelte";
import type { AppUpdate, ComponentProgress, ComponentsDone, ComponentStatus } from "./types";

export class UpdatesFeature {
  /** Siftshot's own version and update (null until checked). */
  app = $state<AppUpdate | null>(null);
  appProgress = $state<number | null>(null);
  open = $state(false);
  rows = $state<ComponentStatus[] | null>(null);
  checking = $state(false);
  installing = $state(false);
  progress = $state<Record<string, ComponentProgress>>({});
  error = $state<string | null>(null);
  restart = $state(false);
  done = $state(false);
  constructor(private root: AppState) {}

  async show() {
    this.open = true;
    if (this.installing) return;
    this.checking = true;
    this.error = null;
    try { const u = await commands.updatesCheck(); this.app = u.app; this.rows = u.components; } catch (e) { this.error = String(e); }
    this.checking = false;
  }
  async install() {
    this.installing = true;
    this.done = false;
    this.error = null;
    this.progress = {};
    try { await commands.componentsInstall(); } catch (e) { this.installing = false; this.error = String(e); }
  }
  async updateApp() {
    this.error = null;
    this.appProgress = 0;
    try { await commands.appUpdateInstall(); } catch (e) { this.appProgress = null; this.error = String(e); }
  }
  async onDone(d: ComponentsDone) {
    this.installing = false;
    this.error = d.error;
    this.restart = d.restart;
    this.done = !d.error;
    try { this.rows = await commands.componentsCheck(); } catch { /* keep the old list */ }
    this.root.info = await commands.appInfo();
    this.root.refreshAi();
    this.root.dayCache.clear();
  }
}
