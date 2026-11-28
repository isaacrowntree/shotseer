// App-wide state (Svelte 5 runes) and the actions that change it.
import { commands, events } from "./bindings";
import { clone, store } from "./format";
import { SyncFeature } from "./sync.svelte";
import { TidyFeature } from "./tidy.svelte";
import { UpdatesFeature } from "./updates.svelte";
import { marks } from "./marks.svelte";
import type {
  AppInfo, AppUpdate, Batch, CardInfo, TetherInfo, Keep, Role, ServerEvent, SyncDone, SyncProgress, SyncStatus, ComponentProgress, ComponentsDone, ComponentStatus, UpdatesAvailable, ImportDone, ImportPreview, LibDay, MergeDone, MergeSummary, OldImports, Progress, Settings, Shot, Stream,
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
  /** Event names for the day's VIDEO folder ("Beach Wedding - Byron Bay"). */
  videoNames: Record<string, string>;
}

export class AppState {
  info = $state<AppInfo | null>(null);
  settings = $state<Settings | null>(null);
  cards = $state<CardInfo[]>([]);
  lib = $state<{ photos: LibDay[]; videos: LibDay[] }>({ photos: [], videos: [] });
  view = $state<View>({ kind: "library", stream: "photos" });
  imp = $state<ImportState | null>(null);
  /** The import that's copying right now (may not be the one on screen). */
  running: ImportState | null = null;
  tidy = new TidyFeature(this);
  /** The loupe: the list it steps through and where it is (marks come from lib/marks.svelte.ts). */
  viewer = $state<{ list: Shot[]; index: number } | null>(null);
  /** Tab: side panels shown. */
  panels = $state(true);
  /** Ctrl/⌘+/: the shortcuts overlay. */
  helpOpen = $state(false);
  settingsOpen = $state<false | "first" | "normal">(false);
  sync = new SyncFeature(this);
  comp = new UpdatesFeature(this);
  confirm = $state<null | { title: string; body: string; items: { k: string; v: string[] }[]; go: string; onGo: () => void }>(null);
  toast = $state<null | { msg: string; err: boolean; action?: [string, () => void] }>(null);
  tile = $state<number>(store.get("tile", 168));
  ai = $state<{ available: boolean; indexed: number; progress: [number, number] | null }>({ available: false, indexed: 0, progress: null });
  /** Each library's last good day list is kept while its folder can't be reached: the reason, else null (R16). */
  libError = $state<{ photos: string | null; videos: string | null }>({ photos: null, videos: null });
  /** Days read successfully this session (a failed read is never cached). */
  dayCache = new Map<string, Shot[]>();
  /** A library day changed on disk (a tethered batch landed in it): the day view on it reloads in place. */
  dayChanged = $state<{ path: string; n: number } | null>(null);
  private toastTimer: ReturnType<typeof setTimeout> | undefined;
  /** stream ONBOARD (J12-05): why Siftshot couldn't start (the whole window says so), else null. */
  bootError = $state<string | null>(null);
  /** stream ONBOARD (J12-04): the Report a Problem sheet. */
  reportOpen = $state(false);
  /** stream ONBOARD (J1-07): the first close's explanation (where the icon is), else null. */
  stillRunning = $state<string | null>(null);
  private listening = false;

  // ---------- boot ----------
  async boot() {
    // A slow drive can make the first read fail: try a few times before giving up.
    for (let i = 0; ; i++) {
      try { this.info = await commands.appInfo(); break; } catch (e) {
        if (i >= 4) { this.bootError = String(e); return; }
        await new Promise((r) => setTimeout(r, 500 * (i + 1)));
      }
    }
    this.bootError = null;
    this.settings = this.info.settings;
    this.cards = this.info.cards;
    if (this.listening) return this.afterBoot();
    this.listening = true;
    events.cards.listen(({ payload: c }) => (this.cards = c));
    // A new card: import it together with any other cards already in (one pass, one set of names).
    events.cardInserted.listen(({ payload: c }) => this.onCardInserted(c));
    events.componentsProgress.listen(({ payload: p }) => { this.comp.progress = { ...this.comp.progress, [p.id]: p }; });
    events.componentsDone.listen(({ payload: d }) => this.comp.onDone(d));
    // Menu bar (Mac) and tray menu items.
    events.menu.listen(({ payload: id }) => this.onMenu(id));
    events.toast.listen(({ payload: msg }) => this.showToast(msg));
    events.tetherBatch.listen(({ payload: b }) => { this.onTetherBatch(b); this.refreshTether(); });
    events.tetherUsb.listen(() => this.refreshTether());
    events.syncProgress.listen(({ payload: p }) => { this.sync.progress = p; });
    events.syncDone.listen(({ payload: d }) => this.sync.onDone(d));
    events.syncError.listen(({ payload: e }) => this.showToast(e, true));
    events.mainFound.listen(({ payload: name }) => this.showToast(`${name} is on this network.`, false, ["Send new shots", () => { this.sync.show(); this.sync.push(); }]));
    events.syncServer.listen(({ payload: e }) => this.sync.onServerEvent(e));
    events.appUpdateProgress.listen(({ payload: p }) => { this.comp.appProgress = p; });
    events.appUpdateError.listen(({ payload: e }) => { this.comp.appProgress = null; this.comp.error = e; });
    events.updatesAvailable.listen(({ payload: u }) => {
      // The sidebar keeps showing it (stream ONBOARD, J12-02); the toast is only the echo.
      this.comp.refreshPending();
      const what = [u.app ? `Siftshot ${u.app}` : null, ...u.components].filter(Boolean).join(", ");
      this.showToast(`Updates available: ${what}`, false, ["Review", () => this.comp.show()]);
    });
    events.importProgress.listen(({ payload: p }) => { if (this.running) this.running.progress = p; });
    events.importDone.listen(({ payload: d }) => this.onImportDone(d));
    events.mergeProgress.listen(({ payload: p }) => { if (this.tidy.job) this.tidy.job.progress = p; });
    events.mergeDone.listen(({ payload: d }) => this.tidy.onDone(d));
    // A file/folder/link opened from outside: each one is acted on once, whether it arrives as this
    // event or is waiting at startup (take_pending_open).
    events.openPath.listen(({ payload: p }) => { commands.ackOpen(p).catch(() => {}); this.openOnce(p); });
    events.firstClose.listen(({ payload: hint }) => (this.stillRunning = hint));
    events.aiProgress.listen(({ payload: p }) => { this.ai.progress = p[1] ? p : null; if (!p[1]) this.refreshAi(); });
    // stream ONBOARD (J12-09): an unreachable library is read again when the window comes back to the
    // front and every few seconds while it's unreachable, so a drive that wakes or returns shows up.
    window.addEventListener("focus", () => { if (this.libError.photos || this.libError.videos) this.refreshLibraries(); });
    setInterval(() => { if (this.libError.photos || this.libError.videos) this.refreshLibraries(); }, 4000);
    return this.afterBoot();
  }

  private async afterBoot() {
    const info = this.info!;
    this.refreshAi();
    this.comp.refreshPending();
    this.refreshTether();
    this.sync.refresh(); // the sidebar shows this computer's role
    if (this.cards.length && !this.imp) this.openImport(this.allCards() ?? this.cards[0]);
    await this.refreshLibraries();
    if (info.first_run) this.settingsOpen = "first";
    else if (info.offer_components) this.comp.show(); // until the user says Later (J1-06)
    const pending = await commands.takePendingOpen().catch(() => null);
    if (pending) this.openOnce(pending);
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
  /** An import page in the history is only worth returning to while that card's import is still here. */
  private reachable(v: View) {
    return v.kind !== "import" || this.imp?.card.root === v.root;
  }
  back() {
    if (this.viewer) { this.viewer = null; return; }
    let p = this.past.pop();
    while (p && !this.reachable(p)) p = this.past.pop();
    if (!p) return;
    this.future.push($state.snapshot(this.view) as View);
    this.view = p;
  }
  forward() {
    let f = this.future.pop();
    while (f && !this.reachable(f)) f = this.future.pop();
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
  // Shots from the camera's FTP transfer were filed: refresh the library and the open day.
  // ---------- tethered shooting: where new shots go, and segments (Space / Ctrl+Shift+T) ----------
  tether = $state<TetherInfo | null>(null);
  async refreshTether() {
    try { this.tether = await commands.tetherInfo(); } catch { /* the receiver is optional */ }
  }
  /** Start the next segment. Non-blocking: the name can be typed in the tether bar, or later. */
  async newSegment() {
    if (!this.tether?.running) return;
    try {
      // The place usually stays the same from one part of a shoot to the next.
      await commands.tetherNewSegment(null, this.tether.segment?.place ?? null);
    } catch (e) { this.showToast(String(e), true); }
    await this.refreshTether();
  }
  async nameSegment(name: string | null, place: string | null) {
    try { await commands.tetherNameSegment(name, place); } catch (e) { this.showToast(String(e), true); }
    await this.refreshTether();
    await this.refreshLibraries();
  }
  async endSegments() {
    try { await commands.tetherEndSegments(); } catch (e) { this.showToast(String(e), true); }
    await this.refreshTether();
  }
  async onTetherBatch(b: Batch) {
    if (b.errors.length) this.showToast(`From the camera: ${b.errors[0]}`, true);
    if (!b.imported) return;
    await this.refreshLibraries();
    const v = this.view;
    if (v.kind === "library" && v.day && b.days.includes(v.day.rel)) {
      // The same page stays (scroll, filter, bursts, selection): its day reloads in place (R7).
      const fresh = this.lib[v.stream].find((d) => d.path === v.day!.path);
      if (fresh) { v.day.shots = fresh.shots; v.day.cover = fresh.cover; }
      this.dayChanged = { path: v.day.path, n: (this.dayChanged?.n ?? 0) + 1 };
      return;
    }
    const day = this.lib.photos.find((d) => d.rel === b.days[b.days.length - 1]);
    this.showToast(`${b.imported} new from the camera`, false, day ? ["Show", () => this.showDay("photos", day)] : undefined);
  }
  private libSeq = { photos: 0, videos: 0 };
  async refreshLibraries() {
    await Promise.all((["photos", "videos"] as Stream[]).map(async (s) => {
      const dest = this.settings?.[s]?.dest;
      const seq = ++this.libSeq[s];
      if (!dest) { this.lib[s] = []; this.libError[s] = null; return; }
      try {
        const days = await commands.libraryDays(dest);
        if (seq !== this.libSeq[s] || this.settings?.[s]?.dest !== dest) return; // a newer refresh answers
        this.lib[s] = days;
        this.libError[s] = null;
      } catch (e) {
        // Unreachable (a drive asleep or unplugged): keep the days we last saw (R16).
        if (seq === this.libSeq[s]) this.libError[s] = String(e);
      }
    }));
    this.tidy.find();
  }
  showLibrary(stream: Stream) {
    this.hideToast();
    this.navigate({ kind: "library", stream });
  }
  async refreshAi() {
    try { const s = await commands.aiStatus(); this.ai.available = s.available; this.ai.indexed = s.indexed; } catch { /* optional */ }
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
  private daySeq = new Map<string, number>();
  /** A day's shots from disk (with your marks). Throws when the folder can't be read: a failure is
   *  never cached, so the day reads again next time (R16). */
  async loadDay(path: string): Promise<Shot[]> {
    const seq = (this.daySeq.get(path) ?? 0) + 1;
    this.daySeq.set(path, seq);
    const stamp = marks.stamp();
    const shots = await commands.libraryDay(path);
    marks.settle(shots, stamp);
    if (this.daySeq.get(path) === seq) this.dayCache.set(path, shots); // only the newest read is kept
    return shots;
  }

  // Open a file or folder from Explorer or a siftshot:// link: its day, then the photo in the loupe.
  private lastOpen = { path: "", at: 0 };
  /** Open a path from outside, ignoring the same path arriving twice within a second (event + pending). */
  private openOnce(path: string) {
    const now = Date.now();
    if (path === this.lastOpen.path && now - this.lastOpen.at < 1000) return;
    this.lastOpen = { path, at: now };
    this.openPath(path);
  }
  async openPath(path: string) {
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
      let shots = this.dayCache.get(day.path);
      if (!shots) try { shots = await this.loadDay(day.path); } catch { return; } // the day view says why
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
    else if (id === "shortcuts") this.helpOpen = !this.helpOpen;
    else if (id === "updates") this.comp.show();
    // stream ONBOARD: Help › Report a Problem… and Show Logs (the menu items are stream G's).
    else if (id === "report-problem") this.reportOpen = true;
    else if (id === "show-logs") commands.showLogs().catch((e) => this.showToast(String(e), true));
    else if (id === "sync") this.sync.show();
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
      const p = await commands.pickFolder("Open a folder in Siftshot", null);
      if (p) this.openPath(p);
    }
  }

  // ---------- import ----------
  /** True while the import page holds choices the user made (names, deselected shots) or is copying. */
  private importBusy() {
    const imp = this.imp;
    if (!imp) return false;
    if (imp.progress) return true;
    const named = Object.values(imp.names).some((v) => v.trim()) || Object.values(imp.videoNames).some((v) => v.trim());
    return named || (!!imp.sel && imp.sel.size !== imp.seenNew.size);
  }
  private onCardInserted(c: CardInfo) {
    const card = this.cards.length > 1 ? this.allCards() ?? c : c;
    // Never throw away an import in progress or one being set up: offer the new card instead.
    if (this.importBusy() && this.imp?.card.root !== card.root) {
      this.showToast(`${c.label} inserted.`, false, ["Import it", () => this.openImport(card)]);
      return;
    }
    this.openImport(card);
  }
  async openImport(card: CardInfo) {
    if (this.running && this.running.card.root !== card.root) {
      this.showToast("Another import is copying. Open this card when it finishes.", true);
      if (this.imp === this.running) this.navigate({ kind: "import", root: this.running.card.root });
      return;
    }
    this.hideToast();
    this.navigate({ kind: "import", root: card.root });
    // The same card again (sidebar, File → Import, menu): keep its names, picks and progress.
    if (this.imp && this.imp.card.root === card.root) return;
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
      const p = await commands.previewImport(imp.card.root, $state.snapshot(imp.work) as Settings, rescan);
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
      // Running before the call returns: a quick import (or a plan that fails) can report done first.
      imp.progress = { files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, current: "Preparing…" };
      imp.done = null;
      this.running = imp;
      try {
        await commands.startImport(imp.card.root, $state.snapshot(imp.work) as Settings, imp.remember, selection, dayNames, videoNames);
      } catch (e) {
        if (this.running === imp) { this.running = null; imp.progress = null; }
        throw e;
      }
      if (imp.remember) this.settings = clone($state.snapshot(imp.work) as Settings);
    } catch (e) { this.showToast(String(e), true); }
  }
  async onImportDone(d: ImportDone) {
    const imp = this.running?.card.root === d.root ? this.running : this.imp?.card.root === d.root ? this.imp : null;
    this.running = null;
    if (imp) { imp.progress = null; imp.done = d; }
    const trouble = d.stopped ?? (d.failures.length ? `${d.failures.length.toLocaleString()} didn't make it: see the list.` : "");
    this.showToast(
      `Imported ${d.copied.toLocaleString()} ${d.copied === 1 ? "file" : "files"}.${trouble ? ` ${trouble}` : ""}`,
      !!trouble,
      d.folders.length ? ["Open folder", () => commands.openPath(d.folders[0])] : undefined,
    );
    await this.refreshLibraries();
    if (imp && this.imp === imp) { await this.loadPreview(false); imp.done = d; }
  }

  // ---------- settings ----------
  async saveSettings(work: Settings, autostart: boolean) {
    await commands.saveSettings(work);
    if (autostart !== this.info!.autostart) this.info!.autostart = await commands.setAutostart(autostart);
    const before = this.settings;
    this.settings = work;
    this.refreshTether();
    this.info!.first_run = false;
    this.showToast("Settings saved");
    // The import page follows new settings only if its own choices hadn't been changed for this import.
    const untouched = this.imp && JSON.stringify($state.snapshot(this.imp.work)) === JSON.stringify(before);
    if (this.imp && !this.imp.progress && untouched) { this.imp.work = clone(work); if (this.view.kind === "import") this.loadPreview(false); }
    await this.refreshLibraries();
  }
}

export const app = new AppState();
