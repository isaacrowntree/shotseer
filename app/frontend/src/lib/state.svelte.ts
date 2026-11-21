// App-wide state (Svelte 5 runes) and the actions that change it.
import { api, listen } from "./api";
import { clone, store } from "./format";
import type {
  AppInfo, AppUpdate, CardInfo, Keep, Role, ServerEvent, SyncDone, SyncProgress, SyncStatus, ComponentProgress, ComponentsDone, ComponentStatus, UpdatesAvailable, ImportDone, ImportPreview, LibDay, MergeDone, MergeSummary, OldImports, Progress, Settings, Shot, Stream,
} from "./types";

export type View =
  | { kind: "library"; stream: Stream; day?: LibDay | null; month?: { key: string; label: string; year: string; days: LibDay[] } | null }
  | { kind: "import"; root: string }
  | { kind: "tidy" }
  | { kind: "sync" }
  | { kind: "search"; query: string };

export interface ImportState {
  card: CardInfo;
  work: Settings;
  preview: ImportPreview | null;
  remember: boolean;
  filter: "all" | "new" | "imported";
  loading: boolean;
  progress: Progress | null;
  done: ImportDone | null;
  error: string | null;
  sel: Set<string> | null;
  seenNew: Set<string>;
  names: Record<string, string>;
  /** Event names for the day's VIDEO folder ("Grace City Church Baptisms - Malabar Beach"). */
  videoNames: Record<string, string>;
}

export interface TidyState {
  picked: Set<string>;
  exportsPicked: Set<string>;
  lightroom: string | null;
  summary: MergeSummary | null;
  loading: boolean;
  progress: Progress | null;
  done: MergeDone | null;
  error: string | null;
}

class AppState {
  info = $state<AppInfo | null>(null);
  settings = $state<Settings | null>(null);
  cards = $state<CardInfo[]>([]);
  lib = $state<{ photos: LibDay[]; videos: LibDay[] }>({ photos: [], videos: [] });
  view = $state<View>({ kind: "library", stream: "photos" });
  imp = $state<ImportState | null>(null);
  old = $state<OldImports | null>(null);
  tidy = $state<TidyState | null>(null);
  viewer = $state<{ list: Shot[]; index: number } | null>(null);
  settingsOpen = $state<false | "first" | "normal">(false);
  sync = $state<{ status: SyncStatus | null; loading: boolean; code: string | null; progress: SyncProgress | null; done: SyncDone | null; freed: [number, number] | null; error: string | null; received: number; receivingFrom: string | null }>({
    status: null, loading: false, code: null, progress: null, done: null, freed: null, error: null, received: 0, receivingFrom: null,
  });
  comp = $state<{ app: AppUpdate | null; appProgress: number | null; open: boolean; rows: ComponentStatus[] | null; checking: boolean; installing: boolean; progress: Record<string, ComponentProgress>; error: string | null; restart: boolean; done: boolean }>({
    app: null, appProgress: null, open: false, rows: null, checking: false, installing: false, progress: {}, error: null, restart: false, done: false,
  });
  confirm = $state<null | { title: string; body: string; items: { k: string; v: string[] }[]; go: string; onGo: () => void }>(null);
  toast = $state<null | { msg: string; err: boolean; action?: [string, () => void] }>(null);
  tile = $state<number>(store.get("tile", 168));
  ai = $state<{ available: boolean; indexed: number; progress: [number, number] | null }>({ available: false, indexed: 0, progress: null });
  dayCache = new Map<string, Shot[]>();
  private toastTimer: ReturnType<typeof setTimeout> | undefined;

  // ---------- boot ----------
  async boot() {
    this.info = await api.appInfo();
    this.settings = this.info.settings;
    this.cards = this.info.cards;
    listen<CardInfo[]>("cards", (c) => (this.cards = c));
    // A new card: import it together with any other cards already in (one pass, one set of names).
    listen<CardInfo>("card-inserted", (c) => this.openImport(this.cards.length > 1 ? this.allCards() ?? c : c));
    listen<ComponentProgress>("components-progress", (p) => { this.comp.progress = { ...this.comp.progress, [p.id]: p }; });
    listen<ComponentsDone>("components-done", (d) => this.onComponentsDone(d));
    // Menu bar (Mac) and tray menu items.
    listen<string>("menu", (id) => this.onMenu(id));
    listen<SyncProgress>("sync-progress", (p) => { this.sync.progress = p; });
    listen<SyncDone>("sync-done", (d) => { this.sync.progress = null; this.sync.done = d; this.sync.error = d.error; });
    listen<string>("sync-error", (e) => this.showToast(e, true));
    listen<string>("main-found", (name) => this.showToast(`${name} is on this network.`, false, ["Send new shots", () => { this.showSync(); this.syncPush(); }]));
    listen<ServerEvent>("sync-server", (e) => this.onServerEvent(e));
    listen<number>("app-update-progress", (p) => { this.comp.appProgress = p; });
    listen<string>("app-update-error", (e) => { this.comp.appProgress = null; this.comp.error = e; });
    listen<UpdatesAvailable>("updates-available", (u) => {
      const what = [u.app ? `Siftshot ${u.app}` : null, ...u.components].filter(Boolean).join(", ");
      this.showToast(`Updates available: ${what}`, false, ["Review", () => this.openComponents()]);
    });
    listen<Progress>("import-progress", (p) => { if (this.imp) this.imp.progress = p; });
    listen<ImportDone>("import-done", (d) => this.onImportDone(d));
    listen<Progress>("merge-progress", (p) => { if (this.tidy) this.tidy.progress = p; });
    listen<MergeDone>("merge-done", (d) => this.onMergeDone(d));
    listen<string>("open-path", (p) => this.openPath(p));
    listen<[number, number]>("ai-progress", (p) => { this.ai.progress = p[1] ? p : null; if (!p[1]) this.refreshAi(); });
    this.refreshAi();
    this.refreshSync(); // the sidebar shows this computer's role
    if (this.cards.length) this.openImport(this.allCards() ?? this.cards[0]);
    await this.refreshLibraries();
    if (this.info.first_run) this.settingsOpen = "first";
    else if (this.info.needs_components) this.openComponents();
    const pending = await api.takePendingOpen().catch(() => null);
    if (pending) this.openPath(pending);
  }

  // ---------- navigation history (mouse back/forward, Alt+←/→, Backspace) ----------
  private past: View[] = [];
  private future: View[] = [];
  navigate(v: View) {
    this.viewer = null; // a new page starts in the grid
    const cur = this.view;
    const same = JSON.stringify($state.snapshot(cur)) === JSON.stringify(v);
    if (!same) {
      this.past.push($state.snapshot(cur) as View);
      if (this.past.length > 200) this.past.shift();
      this.future = [];
    }
    this.view = v;
  }
  back() {
    if (this.viewer) { this.viewer = null; return; }
    const p = this.past.pop();
    if (!p) return;
    this.future.push($state.snapshot(this.view) as View);
    this.view = p;
  }
  forward() {
    const f = this.future.pop();
    if (!f) return;
    this.past.push($state.snapshot(this.view) as View);
    this.view = f;
  }

  setTile(px: number) {
    this.tile = Math.max(96, Math.min(360, px));
    store.set("tile", this.tile);
  }

  // ---------- toast ----------
  showToast(msg: string, err = false, action?: [string, () => void]) {
    this.toast = { msg, err, action };
    clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => (this.toast = null), action ? 9000 : 3500);
  }
  hideToast() { this.toast = null; }

  // ---------- library ----------
  async refreshLibraries() {
    for (const s of ["photos", "videos"] as Stream[]) {
      const dest = this.settings?.[s]?.dest;
      this.lib[s] = dest ? await api.libraryDays(dest).catch(() => []) : [];
    }
    this.findOldImports();
  }
  async findOldImports() {
    try { this.old = await api.findOldImports(); } catch { /* not critical */ }
  }
  showLibrary(stream: Stream) {
    this.hideToast();
    this.navigate({ kind: "library", stream });
  }
  async refreshAi() {
    try { const s = await api.aiStatus(); this.ai.available = s.available; this.ai.indexed = s.indexed; } catch { /* optional */ }
  }
  search(query: string) {
    if (!query.trim()) return;
    this.hideToast();
    this.navigate({ kind: "search", query: query.trim() });
  }
  showDay(stream: Stream, day: LibDay) {
    this.hideToast();
    this.navigate({ kind: "library", stream, day });
  }
  showMonth(stream: Stream, month: { key: string; label: string; year: string; days: LibDay[] }) {
    this.hideToast();
    this.navigate({ kind: "library", stream, month });
  }
  async loadDay(path: string): Promise<Shot[]> {
    const shots = await api.libraryDay(path).catch((e) => { this.showToast(String(e), true); return [] as Shot[]; });
    this.dayCache.set(path, shots);
    return shots;
  }

  // Open a file or folder from Explorer or a siftshot:// link: its day, then the photo in the loupe.
  async openPath(path: string) {
    await api.takePendingOpen().catch(() => null);
    const isFile = /\.[A-Za-z0-9]{2,5}$/.test(path);
    const dir = isFile ? path.replace(/[\\/][^\\/]+$/, "") : path;
    const norm = (p: string) => p.replace(/[\\/]+$/, "").toLowerCase();
    if (!this.lib.photos.length && !this.lib.videos.length) await this.refreshLibraries();
    let stream: Stream = "photos";
    let day: LibDay | undefined;
    for (const st of ["photos", "videos"] as Stream[]) {
      const d = this.lib[st].find((x) => norm(x.path) === norm(dir));
      if (d) { stream = st; day = d; break; }
    }
    if (!day) day = { name: dir.split(/[\\/]/).pop() || dir, path: dir, rel: "", year: "", shots: 0, cover: null, outside: true };
    this.showDay(stream, day);
    if (isFile) {
      const shots = this.dayCache.get(day.path) || (await this.loadDay(day.path));
      const i = shots.findIndex((s) => s.files.some((f) => norm(f.path) === norm(path)));
      if (i >= 0) this.viewer = { list: shots, index: i };
    }
  }

  /** Every inserted card as one import source (null when there's only one). */
  allCards(): CardInfo | null {
    if (this.cards.length < 2) return null;
    return { root: this.cards.map((c) => c.root).join("|"), label: `All ${this.cards.length} cards` };
  }

  // ---------- menus ----------
  async onMenu(id: string) {
    if (id === "settings") this.settingsOpen = "normal";
    else if (id === "updates") this.openComponents();
    else if (id === "sync") this.showSync();
    else if (id === "bigger") this.setTile(this.tile + 24);
    else if (id === "smaller") this.setTile(this.tile - 24);
    else if (id === "view-photos") this.showLibrary("photos");
    else if (id === "view-videos") this.showLibrary("videos");
    else if (id === "back") this.back();
    else if (id === "forward") this.forward();
    else if (id === "import") {
      const c = this.allCards() ?? this.cards[0];
      if (c) this.openImport(c);
      else this.showToast("Insert a camera card to import.");
    } else if (id === "open-folder") {
      const p = await api.pickFolder("Open a folder in Siftshot", null);
      if (p) this.openPath(p);
    }
  }

  // ---------- main library ⇄ travel machine ----------
  async showSync() {
    this.navigate({ kind: "sync" });
    await this.refreshSync();
  }
  async refreshSync() {
    this.sync.loading = true;
    try { this.sync.status = await api.syncStatus(); } catch (e) { this.sync.error = String(e); }
    this.sync.loading = false;
  }
  async setRole(role: Role, name: string | null = null) {
    try { await api.setSync(role, name, null); } catch (e) { this.showToast(String(e), true); }
    this.sync.code = null;
    await this.refreshSync();
  }
  async showPairCode() { this.sync.code = await api.pairCode(); }
  async pairWith(addr: string, code: string) {
    try {
      const name = await api.pairWith(addr, code);
      this.showToast(`Paired with ${name}. This computer sends its shots there.`);
      await this.refreshSync();
      return true;
    } catch (e) { this.showToast(String(e), true); return false; }
  }
  async syncPush() {
    this.sync.done = null; this.sync.freed = null; this.sync.error = null;
    this.sync.progress = { files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, current: "Finding the main library…" };
    try { await api.syncPush(); } catch (e) { this.sync.progress = null; this.sync.error = String(e); }
  }
  async syncFree(keep: Keep) {
    try {
      this.sync.freed = await api.syncFree(keep);
      await this.refreshLibraries();
      this.dayCache.clear();
    } catch (e) { this.showToast(String(e), true); }
  }
  private receivedTimer: ReturnType<typeof setTimeout> | undefined;
  onServerEvent(e: ServerEvent) {
    if (e.kind === "paired") { this.showToast(`Paired with ${e.name}.`); this.sync.code = null; this.refreshSync(); }
    else if (e.kind === "received" && !e.existed) {
      this.sync.received++; this.sync.receivingFrom = e.from;
      clearTimeout(this.receivedTimer);
      // One quiet notice per batch, once arrivals pause.
      this.receivedTimer = setTimeout(() => {
        this.showToast(`Received ${this.sync.received.toLocaleString()} new shots from ${this.sync.receivingFrom}.`);
        this.sync.received = 0; this.refreshLibraries(); this.dayCache.clear();
      }, 4000);
    } else if (e.kind === "failed") this.showToast(`${e.from}: ${e.rel} failed (${e.error})`, true);
  }

  // ---------- components (ffmpeg, AI runtime, model) ----------
  async openComponents() {
    this.comp.open = true;
    if (this.comp.installing) return;
    this.comp.checking = true;
    this.comp.error = null;
    try { const u = await api.updatesCheck(); this.comp.app = u.app; this.comp.rows = u.components; } catch (e) { this.comp.error = String(e); }
    this.comp.checking = false;
  }
  async installComponents() {
    this.comp.installing = true;
    this.comp.done = false;
    this.comp.error = null;
    this.comp.progress = {};
    try { await api.componentsInstall(); } catch (e) { this.comp.installing = false; this.comp.error = String(e); }
  }
  async updateApp() {
    this.comp.error = null;
    this.comp.appProgress = 0;
    try { await api.appUpdateInstall(); } catch (e) { this.comp.appProgress = null; this.comp.error = String(e); }
  }
  async onComponentsDone(d: ComponentsDone) {
    this.comp.installing = false;
    this.comp.error = d.error;
    this.comp.restart = d.restart;
    this.comp.done = !d.error;
    try { this.comp.rows = await api.componentsCheck(); } catch { /* keep the old list */ }
    this.info = await api.appInfo();
    this.refreshAi();
    this.dayCache.clear();
  }

  // ---------- import ----------
  async openImport(card: CardInfo) {
    this.hideToast();
    this.navigate({ kind: "import", root: card.root });
    if (this.imp && this.imp.card.root === card.root && this.imp.progress) return;
    this.imp = {
      card, work: clone(this.settings!), preview: null, remember: true, filter: "all", loading: true,
      progress: null, done: null, error: null, sel: null, seenNew: new Set(), names: {}, videoNames: {},
    };
    await this.loadPreview(true);
  }
  private previewSeq = 0;
  async loadPreview(rescan = false) {
    const imp = this.imp;
    if (!imp) return;
    const seq = ++this.previewSeq;
    imp.loading = true;
    try {
      const p = await api.previewImport(imp.card.root, $state.snapshot(imp.work) as Settings, rescan);
      if (seq !== this.previewSeq || this.imp !== imp) return;
      imp.preview = p;
      imp.error = null;
      const newIds = p.days.flatMap((d) => d.shots).filter((x) => x.status === "new").map((x) => x.id);
      if (!imp.sel) imp.sel = new Set(newIds);
      else for (const id of newIds) if (!imp.seenNew.has(id)) imp.sel.add(id);
      imp.sel = new Set(imp.sel); // notify
      imp.seenNew = new Set(newIds);
    } catch (e) {
      if (seq === this.previewSeq) imp.error = String(e);
    }
    imp.loading = false;
  }
  toggleShot(id: string) {
    const imp = this.imp;
    if (!imp?.sel || imp.progress) return;
    const s = new Set(imp.sel);
    s.has(id) ? s.delete(id) : s.add(id);
    imp.sel = s;
  }
  setDay(ids: string[], on: boolean) {
    const imp = this.imp;
    if (!imp?.sel || imp.progress) return;
    const s = new Set(imp.sel);
    for (const id of ids) on ? s.add(id) : s.delete(id);
    imp.sel = s;
  }
  selectedTotals() {
    const imp = this.imp;
    const out = { photos: { files: 0, bytes: 0, shots: 0 }, videos: { files: 0, bytes: 0, shots: 0 } };
    if (!imp?.preview) return out;
    for (const d of imp.preview.days) for (const x of d.shots) {
      if (x.status !== "new" || !imp.sel?.has(x.id) || !imp.work[x.stream].enabled) continue;
      out[x.stream].files += x.new_files;
      out[x.stream].bytes += x.new_bytes;
      out[x.stream].shots++;
    }
    return out;
  }
  async runImport() {
    const imp = this.imp!;
    try {
      const allNew = imp.preview!.days.flatMap((d) => d.shots).filter((x) => x.status === "new");
      const selection = allNew.every((x) => imp.sel!.has(x.id)) ? null : [...imp.sel!];
      const dayNames = Object.fromEntries(Object.entries(imp.names).filter(([, v]) => v.trim()));
      // Every day gets an entry (blank = plain date), so a photo folder name never spills onto the videos.
      const videoNames = Object.fromEntries(imp.preview!.days.map((d) => [d.day, (imp.videoNames[d.day] ?? "").trim()]));
      await api.startImport(imp.card.root, $state.snapshot(imp.work) as Settings, imp.remember, selection, dayNames, videoNames);
      if (imp.remember) this.settings = clone($state.snapshot(imp.work) as Settings);
      imp.progress = { files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, current: "Preparing…" };
      imp.done = null;
    } catch (e) { this.showToast(String(e), true); }
  }
  async onImportDone(d: ImportDone) {
    const imp = this.imp;
    if (imp && imp.card.root === d.root) { imp.progress = null; imp.done = d; }
    this.showToast(
      d.errors.length ? `Imported ${d.copied.toLocaleString()} files. ${d.errors.length} failed.` : `Imported ${d.copied.toLocaleString()} files.`,
      !!d.errors.length,
      d.folders.length ? ["Open folder", () => api.openPath(d.folders[0])] : undefined,
    );
    await this.refreshLibraries();
    if (imp && this.imp === imp) { await this.loadPreview(false); imp.done = d; }
  }

  // ---------- tidy up ----------
  showTidy() {
    this.hideToast();
    this.navigate({ kind: "tidy" });
    const o = this.old!;
    if (!this.tidy) this.tidy = { picked: new Set(o.dumps), exportsPicked: new Set(o.export_folders), lightroom: o.lightroom, summary: null, loading: false, progress: null, done: null, error: null };
    this.findOldImports();
  }
  async planTidy() {
    const t = this.tidy!, o = this.old!;
    t.loading = true; t.error = null; t.summary = null;
    try {
      t.summary = await api.planOldImports({ dumps: [...t.picked], named: [], exportFolders: [...t.exportsPicked], library: o.library!, exports: o.exports!, lightroom: t.lightroom });
    } catch (e) { t.error = String(e); }
    t.loading = false;
  }
  async startMerge() {
    try {
      await api.runMerge();
      this.tidy!.progress = { files_done: 0, files_total: this.tidy!.summary!.originals, bytes_done: 0, bytes_total: 0, current: "Starting…" };
    } catch (e) { this.showToast(String(e), true); }
  }
  async onMergeDone(d: MergeDone) {
    const t = this.tidy;
    if (!t) return;
    t.progress = null; t.done = d; t.summary = null;
    this.showToast(d.failed ? d.failed : `Merged ${(d.moved + d.exports_moved).toLocaleString()} files.`, !!d.failed);
    await this.refreshLibraries();
  }
  async undoMerge() {
    const d = this.tidy!.done!;
    try {
      const [n, errs] = await api.undoMerge(d.log!);
      this.showToast(errs.length ? `Moved ${n.toLocaleString()} files back. ${errs.length} could not be moved.` : `Moved ${n.toLocaleString()} files back and restored Lightroom.`, !!errs.length);
      this.tidy!.done = null;
      await this.refreshLibraries();
    } catch (e) { this.showToast(String(e), true); }
  }

  // ---------- settings ----------
  async saveSettings(work: Settings, autostart: boolean) {
    await api.saveSettings(work);
    if (autostart !== this.info!.autostart) this.info!.autostart = await api.setAutostart(autostart);
    this.settings = work;
    this.info!.first_run = false;
    this.showToast("Settings saved");
    if (this.imp && !this.imp.progress) { this.imp.work = clone(work); if (this.view.kind === "import") this.loadPreview(false); }
    await this.refreshLibraries();
  }
}

export const app = new AppState();
