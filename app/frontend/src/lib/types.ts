// The shapes Rust sends the UI, generated with the commands and events into ./bindings.ts by `cargo test`
// (tauri-specta, see app/src/main.rs): change the Rust type, not these. CI fails if they drift.
// A type that reads differently in each direction (optional fields when deserialised) is generated as
// `X_Serialize` / `X_Deserialize`; the UI works with what Rust sends, `X_Serialize`.
export type {
  AiStatus_Serialize as AiStatus, AppInfo_Serialize as AppInfo, AppUpdate_Serialize as AppUpdate, Batch_Serialize as Batch, CardInfo, ComponentProgress, ComponentsDone_Serialize as ComponentsDone, ComponentStatus_Serialize as ComponentStatus, Cull_Serialize as Cull, DayGroup_Serialize as DayGroup, DumpSummary, Edit_Serialize as Edit, FailedFile, FileDto, Found, ImportDone_Serialize as ImportDone, ImportPreview_Serialize as ImportPreview, Keep, MergeDone_Serialize as MergeDone, MergeSummary_Serialize as MergeSummary, Meta_Serialize as Meta, OldImports_Serialize as OldImports, Peer_Serialize as Peer, PlayerSource_Serialize as PlayerSource, Preset_Serialize as Preset, Progress, Role, SearchResult_Serialize as SearchResult, Segment_Serialize as Segment, ServerEvent, Settings_Serialize as Settings, Shot_Serialize as Shot, Storyboard, Stream, StreamSum_Serialize as StreamSum, SyncDone_Serialize as SyncDone, SyncProgress, SyncSettings_Serialize as SyncSettings, SyncStatus, TagScore, TetherInfo_Serialize as TetherInfo, UpdatesAvailable_Serialize as UpdatesAvailable, UpdatesDto_Serialize as UpdatesDto, VideoInfo_Serialize as VideoInfo,
} from "./bindings";
// stream SAFE-DATA: sync freeing and peers.
export type { Freed, MergeLog_Serialize as MergeLog, SyncFolder, SyncPeer_Serialize as SyncPeer } from "./bindings";
// stream LIB: collections, offline libraries, keywords/IPTC, near-duplicates.
export type {
  Collection_Serialize as Collection, Query_Serialize as CollectionQuery, DupGroup, Iptc_Serialize as Iptc, LensUse_Serialize as LensUse, OfflineDay_Serialize as OfflineDay, OfflineLibrary_Serialize as OfflineLibrary, OfflineShot_Serialize as OfflineShot, PhotoInfo_Serialize as PhotoInfo,
} from "./bindings";
// stream G: the search box, duplicates, keywords, copy.
export type { Searched_Serialize as Searched, FoundShot_Serialize as FoundShot, Duplicates_Serialize as Duplicates, KeywordSheet } from "./bindings";
// stream MAP (ADR 0022): photos on the map, place names, tagging.
export type { MapPoint, MapPoints_Serialize as MapPoints, TagSummary_Serialize as TagSummary, Tagging_Serialize as Tagging, Place_Serialize as Place } from "./bindings";
// stream SAFE-CARD: what's left on a card, the graded verdict, the days an import filled.
export type { ImportedDay, LeftoverGroup, Verdict, VerdictLevel } from "./bindings";
export type { Installed, Editor } from "./bindings"; // ADR 0019: Open in Lightroom Classic / LightCraft
import { PROCESS, type LibDay_Serialize as LibDayWire, type Edit_Serialize as Edit } from "./bindings";

/** A library day; `outside` marks days the UI adds from folders outside the library. */
export type LibDay = LibDayWire & { outside?: boolean };

/** No edit, made with today's develop process version (a new edit: develop::PROCESS). */
export const NO_EDIT: Edit = { angle: 0, crop: null, exposure: 0, contrast: 0, highlights: 0, shadows: 0, temp: 0, tint: 0, vibrance: 0, saturation: 0, process: PROCESS };
// stream ONBOARD: first run, components health, problem reports.
export type { ComponentProblem, LibraryFound_Serialize as LibraryFound, LightroomLibrary, Problem, ProblemReport_Serialize as ProblemReport } from "./bindings";
export type { SavedWatermark_Serialize as SavedWatermark } from "./bindings"; // stream WATERMARK
