// App-wide state (Svelte 5 runes) and the actions that change it.
import { commands, events } from "./bindings";
import type { OpenRequest, OpenView } from "./bindings";
import { clone, fmtBytes, fmtN, store } from "./format";
import { SyncFeature } from "./sync.svelte";
import type { SettingsTab } from "./settingsTabs";
import { TidyFeature } from "./tidy.svelte";
import { UpdatesFeature } from "./updates.svelte";
import { marks } from "./marks.svelte";
import { announce, announceProgress } from "./announce"; // stream F
import { MAC, keyOf, perform } from "./keys"; // a message action's key chip; stream DESKUI: the menu zooms the loupe
import { say, problemText } from "./messages.svelte"; // ADR 0030
import type {
  AppInfo, AppUpdate, Batch, CardInfo, Cull, TetherInfo, Keep, Role, ServerEvent, SyncDone, SyncProgress, SyncStatus, ComponentProgress, ComponentsDone, ComponentStatus, UpdatesAvailable, ImportDone, ImportPreview, LibDay, MergeDone, MergeSummary, OldImports, Progress, Settings, Shot, Stream,
} from "./types";

export type View =
  | { kind: "library"; stream: Stream; day?: LibDay | null; month?: { key: string; label: string; year: string; days: LibDay[] } | null }
  | { kind: "import"; root: string }
  | { kind: "tidy" }
  | { kind: "sync" }
  | { kind: "search"; query: string }
  | { kind: "people"; person?: number | null } // stream PEOPLE
  // Stream G: photos that look like one photo; smart collections (and libraries not plugged in).
  | { kind: "similar"; path: string; name: string }
  | { kind: "collections"; id?: string | null }
  | { kind: "duplicates" }
  // ADR 0022: the library on a map.
  | { kind: "map" };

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
  /** Stream SAFE-CARD. The card left the reader (J2-03): the page stays, Import can't run. */
  removed: boolean;
  /** Ejected from the window: what was said ("Sony card (S:) ejected. You can take it out."). */
  ejected: string | null;
  /** Groups of other files on the card you said you don't need ("proxy", "ext:WAV"). */
  accepted: string[];
  /** A leftover group was ticked after the import finished: the next preview that lands (whichever
   *  call it is) brings the done panel's verdict up to date. */
  verdictFollows?: boolean;
  /** Ticks changed since the preview or the last import (a choice worth keeping when card B goes in). */
  touched: boolean;
  /** Copy speed (bytes/s), time left (s) and a stall (nothing copied for a while), while copying. */
  speed: { rate: number; left: number | null; stalled: boolean } | null;
  /** Cancel asked for: the file being copied finishes first. */
  stopping: boolean;
  /** Safelight: the import's Moment was closed (Close, Esc, a next step); the next import shows its own. */
  momentClosed?: boolean;
}

/** The same physical card (J2-01): by volume id; by mount path only when the id is unknown. */
export const sameCard = (a: CardInfo, b: CardInfo) => (a.id && b.id ? a.id === b.id : a.root === b.root);

export class AppState {
  info = $state<AppInfo | null>(null);
  settings = $state<Settings | null>(null);
  cards = $state<CardInfo[]>([]);
  lib = $state<{ photos: LibDay[]; videos: LibDay[] }>({ photos: [], videos: [] });
  view = $state<View>({ kind: "library", stream: "photos" });
  imp = $state<ImportState | null>(null);
  /** The import that's copying right now (may not be the one on screen). */
  running = $state<ImportState | null>(null);
  /** The last finished import, whichever card it was (the sidebar's "Last import", J2-11). */
  lastImport = $state<{ card: CardInfo; done: ImportDone } | null>(null);
  tidy = new TidyFeature(this);
  /** The loupe: the list it steps through and where it is (marks come from lib/marks.svelte.ts). */
  viewer = $state<{ list: Shot[]; index: number } | null>(null);
  /** stream E: Compare (C) and Survey (N) over a stack or a selection: the frames, the Select (the one
   *  to beat, left) and the Candidate (right), which frames Survey still shows. */
  compare = $state<{ list: Shot[]; select: number; candidate: number; survey: boolean; dropped: string[] } | null>(null);
  /** stream E: the automatic verdicts of the day on screen (by shot id), for the loupe and Compare. */
  dayCull = $state<Record<string, Cull>>({});
  /** stream E: each day's last verdicts this session, so a revisit groups and marks with them from the first paint. */
  cullCache = new Map<string, Record<string, Cull>>();
  /** Tab: side panels shown. */
  panels = $state(true);
  /** Ctrl/⌘+/: the shortcuts overlay. */
  helpOpen = $state(false);
  /** Settings: "normal" opens the category last shown; a category opens that one (tether bar, phone badge, People); "phone-pair" opens Phone and pairs. */
  settingsOpen = $state<false | "first" | "normal" | "phone-pair" | SettingsTab>(false);
  sync = new SyncFeature(this);
  comp = new UpdatesFeature(this);
  confirm = $state<null | { title: string; body: string; items: { k: string; v: string[] }[]; go: string; onGo: () => void; note?: string; focusGo?: boolean; cancel?: string; onCancel?: () => void }>(null);
  tile = $state<number>(store.get("tile", 168));
  ai = $state<{ available: boolean; indexed: number; progress: [number, number] | null }>({ available: false, indexed: 0, progress: null });
  /** Each library's last good day list is kept while its folder can't be reached: the reason, else null (R16). */
  libError = $state<{ photos: string | null; videos: string | null }>({ photos: null, videos: null });
  /** Days read successfully this session (a failed read is never cached). */
  dayCache = new Map<string, Shot[]>();
  /** A library day changed on disk (a tethered batch landed in it): the day view on it reloads in place. */
  dayChanged = $state<{ path: string; n: number } | null>(null);
  /** stream ONBOARD (J12-05): why Shotseer couldn't start (the whole window says so), else null. */
  bootError = $state<string | null>(null);
  /** stream ONBOARD (J12-04): the Report a Problem sheet. */
  reportOpen = $state(false);
  /** stream PUBLISH: the Publish sheet, with the day's picks and the selection (photos' main files). */
  publishOpen = $state<{ title: string; picks: string[]; selected: string[]; /** stream UICLUB: those with an edit */ edited: string[] } | null>(null);
  /** Stream D: the Export sheet (`current` is the loupe's photo, if any; paths are each shot's `view`). */
  /** Stream G: the keyword sheet's photos (J10-15). */
  keywordsFor = $state<Shot[] | null>(null);
  exportOpen = $state<{ title: string; current: string[]; picks: string[]; selected: string[]; event: string } | null>(null);
  /** stream ONBOARD (J1-07): the first close's explanation (where the icon is), else null. */
  stillRunning = $state<string | null>(null);
  private listening = false;

  // ---------- boot ----------
  async boot() {
    // A slow drive can make the first read fail: try a few times before giving up.
    for (let i = 0; ; i++) {
      try { this.info = await commands.appInfo(); break; } catch (e) {
        if (i >= 4) { this.bootError = problemText(e, "start Shotseer"); return; }
        await new Promise((r) => setTimeout(r, 500 * (i + 1)));
      }
    }
    this.bootError = null;
    this.settings = this.info.settings;
    this.cards = this.info.cards;
    if (this.listening) return this.afterBoot();
    this.listening = true;
    for (const n of this.info.notes) say.note(n); // MOVE: a library that moved and was followed
    events.cards.listen(({ payload: c }) => this.onCards(c));
    // A new card: import it together with any other cards already in (one pass, one set of names).
    events.cardInserted.listen(({ payload: c }) => this.onCardInserted(c));
    events.componentsProgress.listen(({ payload: p }) => { this.comp.progress = { ...this.comp.progress, [p.id]: p }; });
    events.componentsDone.listen(({ payload: d }) => this.comp.onDone(d));
    // Menu bar (Mac) and tray menu items.
    events.menu.listen(({ payload: id }) => this.onMenu(id));
    events.toast.listen(({ payload: msg }) => say.note(msg));
    // MOVE: photos moved outside Shotseer got their edits back: say so quietly, show them as they are now.
    events.reattached.listen(({ payload: msg }) => { say.note(msg); this.dayCache.clear(); this.refreshLibraries(); });
    events.tetherBatch.listen(({ payload: b }) => { this.onTetherBatch(b); this.refreshTether(); });
    events.tetherUsb.listen(() => this.refreshTether());
    events.syncProgress.listen(({ payload: p }) => this.sync.onProgress(p));
    events.syncDone.listen(({ payload: d }) => this.sync.onDone(d));
    events.syncError.listen(({ payload: e }) => say.problem(e));
    events.mainFound.listen(({ payload: name }) => say.offer(`${name} is on this network.`, "Send new shots", () => { this.sync.show(); this.sync.push(); }));
    events.syncServer.listen(({ payload: e }) => this.sync.onServerEvent(e));
    events.appUpdateProgress.listen(({ payload: p }) => { this.comp.appProgress = p; });
    events.appUpdateError.listen(({ payload: e }) => { this.comp.appProgress = null; this.comp.error = e; });
    events.updatesAvailable.listen(({ payload: u }) => {
      // The sidebar keeps showing it (stream ONBOARD, J12-02); the toast is only the echo.
      this.comp.refreshPending();
      const what = [u.app ? `Shotseer ${u.app}` : null, ...u.components].filter(Boolean).join(", ");
      say.offer(`Updates available: ${what}`, "Review", () => this.comp.show());
    });
    events.importProgress.listen(({ payload: p }) => this.onImportProgress(p));
    events.importDone.listen(({ payload: d }) => this.onImportDone(d));
    events.mergeProgress.listen(({ payload: p }) => { if (this.tidy.job) this.tidy.job.progress = p; });
    events.mergeDone.listen(({ payload: d }) => this.tidy.onDone(d));
    events.lightroomHeld.listen(() => this.tidy.onLightroomHeld()); // SAFE-DATA: J6-02
    events.lightroomFailed.listen(({ payload: [p, why] }) => say.problem(`Lightroom won't see this change to ${p.split(/[\\/]/).pop()}: its sidecar couldn't be saved (${why}). It's kept in Shotseer.`)); // SAFE-DATA: J6-03
    // A file/folder/link opened from outside: each one is acted on once, whether it arrives as this
    // event or is waiting at startup (take_pending_open).
    events.openPath.listen(({ payload: r }) => { commands.ackOpen(r.path).catch(() => {}); this.openOnce(r); });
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
    this.compare = null;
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
    return v.kind !== "import" || (this.imp?.card.root === v.root && !this.imp.removed);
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

  // ---------- messages ----------
  // ADR 0030: every toast, confirmation and failure goes through `say` (lib/messages.svelte.ts).
  static { say.keyLabel = (id) => keyOf(id, MAC); }


  /** Safelight: the import that just ended, while its Moment card is up over the card's page (the
   *  Inspector's footer then keeps only what to act on). */
  importMoment(): ImportDone | null {
    const i = this.imp;
    return i && !i.progress && !i.momentClosed && this.view.kind === "import" ? i.done : null;
  }
  closeImportMoment() { if (this.imp) this.imp.momentClosed = true; }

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
      const seg = await commands.tetherNewSegment(null, this.tether.segment?.place ?? null);
      // Space means "new segment" while tethered: say what it did (J7-17).
      if (seg) say.note(`Segment ${String(seg.number).padStart(2, "0")} started`);
    } catch (e) { say.fail("start a new segment", e); }
    await this.refreshTether();
  }
  async nameSegment(name: string | null, place: string | null) {
    try { await commands.tetherNameSegment(name, place); } catch (e) { say.fail("name the segment", e); }
    await this.refreshTether();
    await this.refreshLibraries();
  }
  async endSegments() {
    try { await commands.tetherEndSegments(); } catch (e) { say.fail("go back to the day folder", e); }
    await this.refreshTether();
  }
  async onTetherBatch(b: Batch) {
    if (b.errors.length) say.problem(`From the camera: ${b.errors[0]}`);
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
    say.note(`${b.imported} new from the ${this.tether?.source === "phone" ? "phone" : "camera"}`, day ? { label: "Show", run: () => this.showDay("photos", day) } : undefined);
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
        if (seq === this.libSeq[s]) this.libError[s] = problemText(e);
      }
    }));
    this.tidy.find();
  }
  showLibrary(stream: Stream) {
    say.clear();
    this.navigate({ kind: "library", stream });
  }
  async refreshAi() {
    try { const s = await commands.aiStatus(); this.ai.available = s.available; this.ai.indexed = s.indexed; } catch { /* optional */ }
  }
  search(query: string) {
    if (!query.trim()) return;
    say.clear();
    this.navigate({ kind: "search", query: query.trim() });
  }
  /** Stream G: photos that look like this one (the AI's own vectors; no text encoder needed). */
  findSimilar(shot: Shot) {
    if (!this.ai.available) {
      say.offer("Finding similar photos needs the AI download. Everything else works without it.", "Install…", () => this.comp.show());
      return;
    }
    say.clear();
    this.navigate({ kind: "similar", path: shot.thumb, name: shot.name });
  }
  /** Stream G (J4-11): Ctrl/⌘+F and Edit ▸ Find: the search box, with the sidebar shown if it was hidden. */
  /** F7: the left panel (sidebar) shown. */
  sidebar = $state(store.get("sidebar", true));
  setSidebar(on: boolean) { this.sidebar = on; store.set("sidebar", on); }
  focusSearch() {
    if (!this.sidebar) this.setSidebar(true);
    setTimeout(() => { const el = document.getElementById("search") as HTMLInputElement | null; el?.focus(); el?.select(); });
  }
  /** Stream G: smart collections, and libraries that aren't plugged in. */
  showCollections(id: string | null = null) {
    say.clear();
    this.navigate({ kind: "collections", id });
  }
  /** Stream G (J4-07): the day a photo was shot in, from anywhere (a search result, a collection). */
  showDayOf(shot: Shot) {
    const stream: Stream = shot.kind === "video" ? "videos" : "photos";
    const dir = shot.thumb.replace(/[\\/][^\\/]*$/, "");
    const day = this.lib[stream].find((d) => dir === d.path || dir.startsWith(d.path + "/") || dir.startsWith(d.path + "\\"));
    if (!day) { say.problem("That photo's day isn't in the library list (is its drive plugged in?)"); return; }
    this.showDay(stream, day);
  }
  showDay(stream: Stream, day: LibDay) {
    say.clear();
    this.navigate({ kind: "library", stream, day });
  }
  showMonth(stream: Stream, month: { key: string; label: string; year: string; days: LibDay[] }) {
    say.clear();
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

  // Open a file or folder from Explorer or a shotseer:// link: its day, then the photo in the loupe.
  private lastOpen = { path: "", at: 0 };
  /** Bumped when a link opens the day already on screen: the day reads its folder again (a file
   *  added or a suggestion made outside shows), as a visit from the Library would. */
  dayReload = $state(0);
  /** Bumped after rejects went to the Trash (or came back): months, searches and collections reload. */
  rejectsMoved = $state(0);
  /** Where an open link asked to land, for the loupe to take (null: as it was). */
  openView = $state<"loupe" | "edit" | null>(null);
  /** Open a path from outside, ignoring the same path arriving twice within a second (event + pending). */
  private openOnce(r: OpenRequest) {
    const now = Date.now();
    const key = `${r.path}\n${r.view ?? ""}`;
    if (key === this.lastOpen.path && now - this.lastOpen.at < 1000) return;
    this.lastOpen = { path: key, at: now };
    this.openPath(r.path, r.view);
  }
  /** A file opens in the loupe (`view` "edit": in Edit; "grid": its day, the photo selected), a folder as its day. */
  async openPath(path: string, view: OpenView | null = null) {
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
    const cur = this.view;
    const here = cur.kind === "library" && "day" in cur && !!cur.day && norm(cur.day.path) === norm(day.path);
    this.showDay(stream, day);
    if (here) { this.dayCache.delete(day.path); this.dayReload++; }
    if (isFile) {
      let shots = this.dayCache.get(day.path);
      if (!shots) try { shots = await this.loadDay(day.path); } catch { return; } // the day view says why
      const i = shots.findIndex((s) => s.files.some((f) => norm(f.path) === norm(path)));
      if (i >= 0 && view !== "grid") {
        this.openView = view === "edit" ? "edit" : view === "loupe" ? "loupe" : null;
        this.viewer = { list: shots, index: i };
      }
    }
  }

  /** Every inserted card as one import source (null when there's only one). */
  allCards(): CardInfo | null {
    if (this.cards.length < 2) return null;
    const id = this.cards.every((c) => c.id) ? this.cards.map((c) => c.id).join("|") : "";
    return { root: this.cards.map((c) => c.root).join("|"), label: `All ${this.cards.length} cards`, id };
  }

  // ---------- menus ----------
  async onMenu(id: string) {
    if (id === "settings") this.settingsOpen = "normal";
    else if (id === "trash-rejects") (await import("./rejects.svelte")).trashRejectsHere(); // File › Move Rejects to Trash…
    else if (id === "shortcuts") this.helpOpen = !this.helpOpen;
    else if (id === "updates") this.comp.show();
    // stream ONBOARD: Help › Report a Problem… and Show Logs (the menu items are stream G's).
    else if (id === "report-problem") this.reportOpen = true;
    else if (id === "show-logs") commands.showLogs().catch((e) => say.fail("show the logs", e));
    else if (id === "sync") this.sync.show();
    // Stream DESKUI: the Mac's ⌘= and ⌘− (View menu) zoom the photo while the loupe is open, as Lightroom's.
    else if (id === "bigger") { if (!(this.viewer && perform("zoom-in"))) this.setTile(this.tile + 24); }
    else if (id === "smaller") { if (!(this.viewer && perform("zoom-out"))) this.setTile(this.tile - 24); }
    // The histogram window belongs to the loupe and Edit (⌘0): from the grid, a word on where it is.
    // Stream DUST (ADR 0007): Photo › Find Dust Spots / Visualize Spots act on the photo in Edit.
    else if (id === "find-dust" || id === "dust-visualize") { if (!(this.viewer && perform(id))) say.note("Open a photo in Edit (D) to find its dust spots."); }
    else if (id === "histogram") { if (!(this.viewer && perform("histogram"))) say.note("Open a photo to see its histogram."); }
    else if (id === "view-photos") this.showLibrary("photos");
    else if (id === "view-videos") this.showLibrary("videos");
    else if (id === "back") this.back();
    else if (id === "forward") this.forward();
    else if (id === "find") this.focusSearch(); // stream G (J4-11)
    else if (id === "collections") this.showCollections();
    else if (id === "import") {
      const c = this.allCards() ?? this.cards[0];
      if (c) this.openImport(c);
      else say.note("Insert a camera card to import.");
    } else if (id === "open-folder") {
      const p = await commands.pickFolder("Open a folder in Shotseer", null);
      if (p) this.openPath(p);
    }
  }

  // ---------- import ----------
  // Stream SAFE-CARD: an import's state belongs to the physical card (its volume id), not the
  // reader slot: a pulled card stops the page, the same card back rescans, card B is its own page.
  /** True while the import page holds choices not yet imported (names, unticked shots) or is copying.
   *  A finished import isn't busy (J2-07), nor is a card that's gone. */
  private importBusy() {
    const imp = this.imp;
    if (!imp) return false;
    if (imp.progress) return true;
    if (imp.removed) return false;
    const named = Object.values(imp.names).some((v) => v.trim()) || Object.values(imp.videoNames).some((v) => v.trim());
    return (named && !imp.done) || imp.touched;
  }
  /** Is every card of `card` (one, or "All n cards") in the reader now? */
  private present(card: CardInfo, cards = this.cards) {
    if (!card.id) return card.root.split("|").every((r) => cards.some((c) => c.root === r));
    return card.id.split("|").every((id) => cards.some((c) => c.id === id));
  }
  private onCards(cards: CardInfo[]) {
    this.cards = cards;
    const imp = this.imp;
    // A card that leaves while its page is up: the page says so and Import is off (J2-03). A copy
    // in progress reports the pull itself (B1's stop sentence).
    if (imp && !imp.progress && !imp.removed && !this.present(imp.card, cards)) {
      imp.removed = true;
      say.clear();
    }
  }
  private onCardInserted(c: CardInfo) {
    const card = this.cards.length > 1 ? this.allCards() ?? c : c;
    const imp = this.imp;
    // The same card back (after a pull, or "Insert it again to copy the rest"): rescan it in place.
    if (imp && !imp.progress && (sameCard(imp.card, c) || sameCard(imp.card, card))) {
      if (imp.removed || imp.ejected) {
        // Back after a pull: what's on it now decides (the last result stays as "Last import").
        imp.done = null;
        imp.removed = false;
        imp.ejected = null;
        imp.card = sameCard(imp.card, card) ? card : c;
      }
      this.navigate({ kind: "import", root: imp.card.root });
      this.loadPreview(true);
      return;
    }
    // Never throw away an import in progress or one being set up: offer the new card instead.
    if (this.importBusy()) {
      say.offer(`${c.label} inserted.`, "Import it", () => this.openImport(card), "import");
      return;
    }
    this.openImport(card);
  }
  async openImport(card: CardInfo) {
    if (this.running && !sameCard(this.running.card, card)) {
      say.problem("Another import is copying. Open this card when it finishes.");
      if (this.imp === this.running) this.navigate({ kind: "import", root: this.running.card.root });
      return;
    }
    say.clear();
    this.navigate({ kind: "import", root: card.root });
    // The same card again (sidebar, File → Import, menu): keep its names, picks and progress.
    if (this.imp && sameCard(this.imp.card, card) && !this.imp.removed) return;
    this.imp = {
      card, work: clone(this.settings!), preview: null, remember: false, filter: "all", loading: true,
      progress: null, done: null, error: null, sel: null, seenNew: new Set(), names: {}, videoNames: {},
      removed: false, ejected: null, accepted: [], touched: false, speed: null, stopping: false,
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
      const p = await commands.previewImport(imp.card.root, $state.snapshot(imp.work) as Settings, rescan, [...imp.accepted]);
      if (seq !== this.previewSeq || this.imp !== imp) return;
      imp.preview = p;
      imp.error = null;
      // Every preview carries the accepted groups as they were when it was asked for, and only the
      // newest lands: so the done verdict follows from here, never from a call another superseded.
      if (imp.verdictFollows && imp.done) {
        const was = imp.done;
        imp.done = { ...was, verdict: p.verdict };
        imp.verdictFollows = false;
        // The sidebar's "Last import" row reads `lastImport`: the same import's verdict follows there too.
        if (this.lastImport && this.lastImport.done.root === was.root) this.lastImport = { card: this.lastImport.card, done: imp.done };
      }
      const newIds = p.days.flatMap((d) => d.shots).filter((x) => x.status === "new").map((x) => x.id);
      if (!imp.sel) imp.sel = new Set(newIds);
      else for (const id of newIds) if (!imp.seenNew.has(id)) imp.sel.add(id);
      imp.sel = new Set(imp.sel); // notify
      imp.seenNew = new Set(newIds);
    } catch (e) {
      if (seq === this.previewSeq && this.imp === imp) {
        // The card went between the look and the answer: that's a removal, not an error.
        if (!this.present(imp.card)) imp.removed = true;
        else imp.error = problemText(e, "read the card");
      }
    }
    if (seq === this.previewSeq) imp.loading = false;
  }
  /** "I don't need these": a group of other files on the card stops holding it back (J2-04). */
  async acceptLeftovers(key: string, on: boolean) {
    const imp = this.imp;
    if (!imp) return;
    imp.accepted = on ? [...new Set([...imp.accepted, key])] : imp.accepted.filter((k) => k !== key);
    // A finished import's verdict follows the choice too, from the preview that lands (loadPreview):
    // copying `imp.preview` here would take a stale one when the import's own rescan superseded this call.
    if (imp.done) imp.verdictFollows = true;
    await this.loadPreview(false);
  }
  /** "Leave it out": a file that won't copy (damaged on the card) stays there by your choice and
   *  stops holding the card back (J2-13). Its shot is unticked when nothing else of it is new. */
  async leaveOut(path: string) {
    const imp = this.imp;
    if (!imp) return;
    imp.accepted = [...new Set([...imp.accepted, `file:${path}`])];
    const left = new Set(imp.accepted.filter((k) => k.startsWith("file:")).map((k) => k.slice(5)));
    const shot = imp.preview?.days.flatMap((d) => d.shots).find((x) => x.files.some((f) => f.path === path));
    if (shot && imp.sel?.has(shot.id) && shot.new_files <= shot.files.filter((f) => left.has(f.path)).length) {
      const s = new Set(imp.sel);
      s.delete(shot.id);
      imp.sel = s;
    }
    await this.acceptLeftovers(`file:${path}`, true);
  }
  toggleShot(id: string) {
    const imp = this.imp;
    if (!imp?.sel || imp.progress) return;
    const s = new Set(imp.sel);
    s.has(id) ? s.delete(id) : s.add(id);
    imp.sel = s;
    imp.touched = true;
  }
  setDay(ids: string[], on: boolean) {
    const imp = this.imp;
    if (!imp?.sel || imp.progress) return;
    const s = new Set(imp.sel);
    for (const id of ids) on ? s.add(id) : s.delete(id);
    imp.sel = s;
    imp.touched = true;
  }
  /** Shots that can be ticked: new ones, and ones deleted from the library since (imported again when ticked). */
  static tickable = (x: Shot) => x.status === "new" || x.status === "gone";
  selectedTotals() {
    const imp = this.imp;
    const out = { photos: { files: 0, bytes: 0, shots: 0 }, videos: { files: 0, bytes: 0, shots: 0 } };
    if (!imp?.preview) return out;
    for (const d of imp.preview.days) for (const x of d.shots) {
      if (!AppState.tickable(x) || !imp.sel?.has(x.id) || !imp.work[x.stream].enabled) continue;
      // A shot deleted from the library comes back whole: every file of it.
      out[x.stream].files += x.status === "gone" ? x.files.length : x.new_files;
      out[x.stream].bytes += x.status === "gone" ? x.size : x.new_bytes;
      out[x.stream].shots++;
    }
    return out;
  }
  /** Why Import can't run now, in a sentence (null: it can): the card's gone, a drive isn't
   *  connected, or a disk can't take what the ticked shots need (summed per disk, J2-09). */
  importBlocked(): string | null {
    const imp = this.imp;
    const p = imp?.preview;
    if (!imp || !p) return null;
    if (imp.removed) return imp.ejected ?? "The card was taken out. Insert it again to continue.";
    if (p.problems && /connected/.test(p.problems)) return p.problems;
    const t = this.selectedTotals();
    const disks = new Map<string, { need: number; free: number; who: string[] }>();
    const add = (vol: string | null, free: number | null, need: number, who: string) => {
      if (!vol || free == null || !need) return;
      const d = disks.get(vol) ?? { need: 0, free, who: [] };
      d.need += need;
      d.free = Math.min(d.free, free);
      d.who.push(who);
      disks.set(vol, d);
    };
    for (const st of ["photos", "videos"] as const) {
      const sum = p[st];
      if (!imp.work[st].enabled) continue;
      add(sum.dest_volume, sum.free_bytes, t[st].bytes, sum.dest_drive);
      if (imp.work[st].backup) add(sum.backup_volume, sum.backup_free_bytes, t[st].bytes + sum.backup_repair_bytes, sum.backup_drive);
    }
    const margin = 512 * 1024 * 1024;
    for (const d of disks.values()) {
      if (d.need + margin > d.free) {
        const who = [...new Set(d.who)];
        return `Not enough space on the ${who.join(" and ")}: these shots need ${fmtBytes(d.need + margin)}, ${fmtBytes(d.free)} is free. Untick some, or choose another folder.`;
      }
    }
    return null;
  }
  async runImport() {
    const imp = this.imp!;
    try {
      const ticks = imp.preview!.days.flatMap((d) => d.shots).filter(AppState.tickable);
      const allNew = ticks.filter((x) => x.status === "new");
      // Everything new and nothing else ticked: no list (the backend takes everything new).
      const exact = allNew.every((x) => imp.sel!.has(x.id)) && ticks.every((x) => x.status === "new" || !imp.sel!.has(x.id));
      const selection = exact ? null : [...imp.sel!];
      const dayNames = Object.fromEntries(Object.entries(imp.names).filter(([, v]) => v.trim()));
      // Every day gets an entry (blank = plain date), so a photo folder name never spills onto the videos.
      const videoNames = Object.fromEntries(imp.preview!.days.map((d) => [d.day, (imp.videoNames[d.day] ?? "").trim()]));
      // Running before the call returns: a quick import (or a plan that fails) can report done first.
      imp.progress = { files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, current: "Preparing…" };
      imp.done = null;
      imp.speed = null;
      imp.stopping = false;
      imp.momentClosed = false;
      // Safelight: what was said before ("You're set up…", "card inserted") is over once the copy starts.
      say.clear();
      this.samples = [];
      this.running = imp;
      try {
        await commands.startImport(imp.card.root, $state.snapshot(imp.work) as Settings, imp.remember, selection, dayNames, videoNames,
          imp.card.id || null, [...imp.accepted]);
      } catch (e) {
        if (this.running === imp) { this.running = null; imp.progress = null; }
        throw e;
      }
      imp.touched = false;
      if (imp.remember) this.settings = clone($state.snapshot(imp.work) as Settings);
    } catch (e) { say.fail("start the import", e); }
  }
  /** Cancel, after asking: the file being copied finishes first. */
  cancelImport() {
    const imp = this.running;
    if (!imp) return;
    this.confirm = {
      title: "Stop this import?", body: "The file being copied finishes, then the import stops. What's copied stays in your library; import again to copy the rest.",
      items: [], go: "Stop import", focusGo: false,
      onGo: () => { imp.stopping = true; commands.cancelImport(); },
    };
  }
  /** Progress samples (time, bytes) for speed and time left. */
  private samples: [number, number][] = [];
  private onImportProgress(p: Progress) {
    const imp = this.running;
    if (!imp) return;
    imp.progress = p;
    const now = Date.now();
    const last = this.samples[this.samples.length - 1];
    if (!last || last[1] !== p.bytes_done) this.samples.push([now, p.bytes_done]);
    while (this.samples.length > 2 && now - this.samples[0][0] > 8000) this.samples.shift();
    const [t0, b0] = this.samples[0];
    const [t1, b1] = this.samples[this.samples.length - 1];
    const rate = t1 > t0 ? ((b1 - b0) * 1000) / (t1 - t0) : 0;
    const stalled = p.files_total > 0 && now - t1 > 20000;
    imp.speed = { rate, left: rate > 0 ? (p.bytes_total - p.bytes_done) / rate : null, stalled };
    // Stream F: a screen reader hears the copy now and then (every 15 s), never every file.
    if (p.files_total) announceProgress("import", `Importing: ${fmtN(p.files_done)} of ${fmtN(p.files_total)} files`, p.files_done === 0, 15_000);
  }
  async onImportDone(d: ImportDone) {
    const imp = this.running?.card.root === d.root ? this.running : this.imp?.card.root === d.root ? this.imp : null;
    this.running = null;
    if (imp) { imp.progress = null; imp.done = d; imp.speed = null; imp.stopping = false; this.lastImport = { card: imp.card, done: d }; }
    const trouble = d.stopped ?? (d.failures.length ? `${d.failures.length.toLocaleString()} didn't make it: see the list.` : "");
    const what = shotsWords(d.photos, d.clips);
    // Stream F (J13-11): the card's verdict is said too, at once when it isn't safe to format.
    announce(d.verdict.text, !d.verdict.safe);
    // Safelight: on the card's own page the import ends on its Moment card; the toast is only for
    // someone who is elsewhere (culling another day while it copied).
    const watching = this.view.kind === "import" && this.view.root === d.root;
    if (watching) say.clear(); // the Moment says it: nothing stale under it
    else {
      const text = `Imported ${what}.${trouble ? ` ${trouble}` : ""}`;
      const show = d.days.length ? { label: "Show in library", run: () => this.showImported(d) } : undefined;
      if (trouble) say.problem(text, show);
      else say.note(text, show);
    }
    await this.refreshLibraries();
    // The card looked at again (what's on it now). `imp.done` stays as it is then: a leftover group
    // ticked meanwhile has already brought the verdict up to date (acceptLeftovers).
    if (imp && this.imp === imp && !imp.removed) await this.loadPreview(true);
  }
  /** Open what an import brought in: its first day in the library (the done panel lists every day). */
  showImported(d: ImportDone, i = 0) {
    const day = d.days[i];
    if (!day) return;
    const stream = day.stream;
    const found = this.lib[stream].find((x) => x.path === day.path || x.rel === day.rel);
    this.showDay(stream, found ?? { name: day.name, path: day.path, rel: day.rel, year: day.rel.slice(0, 4), shots: day.shots, cover: null });
  }
  /** Eject a card from the window (J2-10). */
  async ejectCard(card: CardInfo) {
    try {
      const said = await commands.ejectCard(card.root);
      if (this.imp && sameCard(this.imp.card, card)) { this.imp.ejected = said; this.imp.removed = true; }
      say.note(said);
    } catch (e) { say.fail(`eject ${card.label}`, e); }
  }

  // ---------- settings ----------
  /** `said`: the toast afterwards (null: the caller says what happens next, as the first run does). */
  async saveSettings(work: Settings, autostart: boolean, said: string | null = "Settings saved") {
    // Saved as Rust keeps it (stream WATERMARK: watermark pictures become Shotseer's own copies).
    work = (await commands.saveSettings(work)) as Settings;
    if (autostart !== this.info!.autostart) this.info!.autostart = await commands.setAutostart(autostart);
    const before = this.settings;
    this.settings = work;
    this.refreshTether();
    this.info!.first_run = false;
    if (said) say.note(said);
    // The import page follows new settings only if its own choices hadn't been changed for this import.
    const untouched = this.imp && JSON.stringify($state.snapshot(this.imp.work)) === JSON.stringify(before);
    if (this.imp && !this.imp.progress && untouched) { this.imp.work = clone(work); if (this.view.kind === "import") this.loadPreview(false); }
    await this.refreshLibraries();
  }
}

/** Shots in the user's units (D10): "15 photos and 3 clips", "1 photo", "nothing". */
export function shotsWords(photos: number, clips: number) {
  const n = (k: number, w: string) => `${fmtN(k)} ${w}${k === 1 ? "" : "s"}`;
  if (photos && clips) return `${n(photos, "photo")} and ${n(clips, "clip")}`;
  if (clips) return n(clips, "clip");
  if (photos) return n(photos, "photo");
  return "nothing";
}

export const app = new AppState();
