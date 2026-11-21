// Shapes returned by the Rust commands (app/src/main.rs).
export interface Preset {
  enabled: boolean;
  dest: string | null;
  layout: string;
  keep_companions: boolean;
  backup: string | null;
}
export interface Settings {
  photos: Preset;
  videos: Preset;
  day_starts_at_hour: number;
  confirm: boolean;
  verify: boolean;
  eject: boolean;
  exports: string | null;
  lightroom: string | null;
}
export interface CardInfo { root: string; label: string }
export interface AppInfo {
  settings: Settings;
  first_run: boolean;
  defaults: Settings;
  cards: CardInfo[];
  importing: boolean;
  autostart: boolean;
  settings_path: string;
  version: string;
  needs_components: boolean;
}
export interface FileDto { path: string; name: string; kind: string; size: number }
export interface Shot {
  id: string;
  name: string;
  taken: string;
  kind: "raw" | "raw+jpeg" | "jpeg" | "video";
  stream: "photos" | "videos";
  files: FileDto[];
  thumb: string;
  view: string;
  size: number;
  aspect: number;
  status: string; // import view: new | imported | duplicate | off
  target: string | null;
  new_files: number;
  new_bytes: number;
}
export interface DayGroup { day: string; label: string; shots: Shot[]; folder: string | null; folder_exists: boolean; video_folder: string | null; video_folder_exists: boolean }
export interface ComponentStatus { id: string; title: string; purpose: string; installed: string | null; latest: string | null; size: number; action: "ok" | "install" | "update" | "system" | "error"; note: string | null }
export interface AppUpdate { current: string; available: string | null; installed: boolean; pending: string | null; error: string | null }
export interface UpdatesAvailable { app: string | null; components: string[] }
export type Role = "standalone" | "main" | "travel";
export type Keep = "free" | "recent" | "all";
export interface Found { id: string; name: string; addr: string }
export interface SyncStatus { role: Role; name: string; peers: [string, string | null][]; found: Found[]; keep: Keep; keep_days: number }
export interface SyncProgress { files_done: number; files_total: number; bytes_done: number; bytes_total: number; current: string }
export interface SyncDone { main: string; files: number; sent: number; bytes_sent: number; freeable: number; failed: [string, string][]; error: string | null }
export type ServerEvent =
  | { kind: "paired"; name: string }
  | { kind: "receiving"; from: string; rel: string; size: number }
  | { kind: "received"; from: string; rel: string; existed: boolean }
  | { kind: "failed"; from: string; rel: string; error: string }
  | { kind: "meta"; from: string; flags: number; edits: number };
export interface ComponentProgress { id: string; got: number; total: number; what: string }
export interface ComponentsDone { installed: string[]; error: string | null; restart: boolean }
export interface StreamSum {
  found: number;
  new_files: number;
  new_bytes: number;
  skipped: number;
  dest: string | null;
  free_bytes: number | null;
  backup: string | null;
  backup_free_bytes: number | null;
  fits: boolean;
  days: string[];
}
export interface ImportPreview { card: CardInfo; days: DayGroup[]; photos: StreamSum; videos: StreamSum; new_shots: number; total_shots: number }
export interface Progress { files_done: number; files_total: number; bytes_done: number; bytes_total: number; current: string }
export interface ImportDone {
  root: string; copied: number; bytes: number; verified: number; backed_up: number; ejected: boolean; eject_note: string | null;
  cancelled: boolean; errors: [string, string][]; folders: string[];
}
export interface LibDay { name: string; rel: string; path: string; year: string; shots: number; cover: string | null; outside?: boolean }
export interface Meta {
  taken: string | null; orientation: number; make: string | null; model: string | null; lens: string | null;
  iso: number | null; aperture: number | null; shutter: number | null; focal: number | null;
}
export interface OldImports { library: string | null; exports: string | null; dumps: string[]; export_folders: string[]; catalogs: string[]; lightroom: string | null }
export interface DumpSummary { path: string; originals: number; original_bytes: number; exports: number; duplicates: number; videos_left: number }
export interface MergeSummary {
  library: string; exports_root: string; dumps: DumpSummary[]; originals: number; original_bytes: number; days: number;
  exports: number; export_bytes: number; duplicates: number; duplicate_bytes: number; videos_left: number;
  cross_drive_bytes: number; library_free: number | null; lightroom: string | null; lightroom_total: number;
  lightroom_tracked: number; lightroom_open: boolean; sample: [string, string][];
}
export interface MergeDone { moved: number; exports_moved: number; errors: [string, string][]; log: string | null; relinked: number | null; backup: string | null; failed: string | null }
export type Stream = "photos" | "videos";
export interface Cull {
  id: string; stack: number | null; stack_size: number; best: boolean; blurry: boolean; misfire: boolean;
  pick: boolean; reasons: string[]; flag: "pick" | "reject" | null; exported: boolean; path: string;
}
export interface TagScore { tag: string; group: string; p: number }
export interface AiStatus { available: boolean; indexed: number; models_dir: string; taste: [number, number] | null }
export interface SearchResult { tag: string | null; shots: Shot[] }
export interface Edit {
  angle: number; crop: [number, number, number, number] | null; exposure: number; contrast: number;
  highlights: number; shadows: number; temp: number; tint: number; vibrance: number; saturation: number;
}
export const NO_EDIT: Edit = { angle: 0, crop: null, exposure: 0, contrast: 0, highlights: 0, shadows: 0, temp: 0, tint: 0, vibrance: 0, saturation: 0 };
