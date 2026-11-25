// Typed bridge to the Rust side.
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";
import type {
  TetherInfo, Segment, AiStatus, AppInfo, AppUpdate, ComponentStatus, PlayerSource, Storyboard, Keep, Role, SyncStatus, Cull, Edit, SearchResult, Settings, TagScore, ImportPreview, LibDay, Shot, Meta, OldImports, MergeSummary,
} from "./types";

export const listen = <T>(ev: string, fn: (p: T) => void) => tauriListen<T>(ev, (e) => fn(e.payload));
export const thumbUrl = (path: string, w = 480) => `${convertFileSrc(path, "thumb")}?w=${w}`;

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  tetherInfo: () => invoke<TetherInfo>("tether_info"),
  tetherNewSegment: (name: string | null, place: string | null) => invoke<Segment | null>("tether_new_segment", { name, place }),
  tetherNameSegment: (name: string | null, place: string | null) => invoke<Segment>("tether_name_segment", { name, place }),
  tetherEndSegments: () => invoke<void>("tether_end_segments"),
  segmentRename: (day: string, number: number, name: string | null, place: string | null) => invoke<string>("segment_rename", { day, number, name, place }),
  setAutostart: (on: boolean) => invoke<boolean>("set_autostart", { on }),
  pickFolder: (title: string, start: string | null) => invoke<string | null>("pick_folder", { title, start }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  openPath: (path: string) => invoke<void>("open_path", { path }),
  exif: (path: string) => invoke<Meta | null>("exif", { path }),
  previewImport: (root: string, settings: Settings, rescan: boolean) => invoke<ImportPreview>("preview_import", { root, settings, rescan }),
  startImport: (root: string, settings: Settings, remember: boolean, selection: string[] | null, dayNames: Record<string, string>, videoNames: Record<string, string>) =>
    invoke<void>("start_import", { root, settings, remember, selection, dayNames, videoNames }),
  syncStatus: () => invoke<SyncStatus>("sync_status"),
  setSync: (role: Role, name: string | null, keep: Keep | null) => invoke<void>("set_sync", { role, name, keep }),
  pairCode: () => invoke<string>("pair_code"),
  pairWith: (addr: string, code: string) => invoke<string>("pair_with", { addr, code }),
  syncPush: () => invoke<void>("sync_push"),
  syncCancel: () => invoke<void>("sync_cancel"),
  syncFree: (keep: Keep) => invoke<[number, number]>("sync_free", { keep }),
  videoSource: (path: string) => invoke<PlayerSource>("video_source", { path }),
  videoStoryboard: (path: string) => invoke<Storyboard>("video_storyboard", { path }),
  componentsCheck: () => invoke<ComponentStatus[]>("components_check"),
  updatesCheck: () => invoke<{ app: AppUpdate; components: ComponentStatus[] }>("updates_check"),
  appUpdateInstall: () => invoke<void>("app_update_install"),
  componentsInstall: () => invoke<void>("components_install"),
  restartApp: () => invoke<void>("restart_app"),
  cancelImport: () => invoke<void>("cancel_import"),
  libraryDays: (root: string) => invoke<LibDay[]>("library_days", { root }),
  libraryDay: (path: string) => invoke<Shot[]>("library_day", { path }),
  findOldImports: () => invoke<OldImports>("find_old_imports"),
  planOldImports: (a: { dumps: string[]; named: string[]; exportFolders: string[]; library: string; exports: string; lightroom: string | null }) =>
    invoke<MergeSummary>("plan_old_imports", a),
  runMerge: () => invoke<void>("run_merge"),
  undoMerge: (log: string) => invoke<[number, [string, string][]]>("undo_merge", { log }),
  takePendingOpen: () => invoke<string | null>("take_pending_open"),
  ackOpen: (path: string) => invoke<void>("ack_open", { path }),
  cullDay: (path: string) => invoke<Cull[]>("cull_day", { path }),
  aiStatus: () => invoke<AiStatus>("ai_status"),
  developPreview: (path: string, edit: Edit, max: number) => invoke<string>("develop_preview", { path, edit, max }),
  getEdit: (path: string) => invoke<Edit>("get_edit", { path }),
  saveEdit: (path: string, edit: Edit) => invoke<void>("save_edit", { path, edit }),
  autoStraighten: (path: string) => invoke<number | null>("auto_straighten", { path }),
  exportPhotos: (paths: string[], quality: number) => invoke<string[]>("export_photos", { paths, quality }),
  shotTags: (path: string) => invoke<TagScore[]>("shot_tags", { path }),
  searchTag: (query: string) => invoke<SearchResult>("search_tag", { query }),
  setFlag: (path: string, flag: "pick" | "reject" | null) => invoke<void>("set_flag", { path, flag }),
  setRating: (path: string, stars: number) => invoke<void>("set_rating", { path, stars }),
  setLabel: (path: string, label: string | null) => invoke<void>("set_label", { path, label }),
};
