// The shapes Rust sends the UI. Generated from the Rust types (src/api.rs, browse.rs, config.rs …) by
// `cargo test` via ts-rs into ./bindings: change the Rust type, not these. CI fails if they drift.
export type { AiStatus } from "./bindings/AiStatus";
export type { AppInfo } from "./bindings/AppInfo";
export type { AppUpdate } from "./bindings/AppUpdate";
export type { Batch } from "./bindings/Batch";
export type { CardInfo } from "./bindings/CardInfo";
export type { ComponentProgress } from "./bindings/ComponentProgress";
export type { ComponentStatus } from "./bindings/ComponentStatus";
export type { ComponentsDone } from "./bindings/ComponentsDone";
export type { Cull } from "./bindings/Cull";
export type { DayGroup } from "./bindings/DayGroup";
export type { DumpSummary } from "./bindings/DumpSummary";
export type { Edit } from "./bindings/Edit";
export type { FileDto } from "./bindings/FileDto";
export type { Found } from "./bindings/Found";
export type { TetherInfo } from "./bindings/TetherInfo";
export type { Segment } from "./bindings/Segment";
export type { ImportDone } from "./bindings/ImportDone";
export type { ImportPreview } from "./bindings/ImportPreview";
export type { Keep } from "./bindings/Keep";
export type { MergeDone } from "./bindings/MergeDone";
export type { MergeSummary } from "./bindings/MergeSummary";
export type { Meta } from "./bindings/Meta";
export type { OldImports } from "./bindings/OldImports";
export type { Peer } from "./bindings/Peer";
export type { PlayerSource } from "./bindings/PlayerSource";
export type { Preset } from "./bindings/Preset";
export type { Progress } from "./bindings/Progress";
export type { Role } from "./bindings/Role";
export type { SearchResult } from "./bindings/SearchResult";
export type { ServerEvent } from "./bindings/ServerEvent";
export type { Settings } from "./bindings/Settings";
export type { Shot } from "./bindings/Shot";
export type { Storyboard } from "./bindings/Storyboard";
export type { Stream } from "./bindings/Stream";
export type { StreamSum } from "./bindings/StreamSum";
export type { SyncDone } from "./bindings/SyncDone";
export type { SyncProgress } from "./bindings/SyncProgress";
export type { SyncSettings } from "./bindings/SyncSettings";
export type { SyncStatus } from "./bindings/SyncStatus";
export type { TagScore } from "./bindings/TagScore";
export type { UpdatesAvailable } from "./bindings/UpdatesAvailable";
export type { UpdatesDto } from "./bindings/UpdatesDto";
export type { VideoInfo } from "./bindings/VideoInfo";
import type { LibDay as LibDayWire } from "./bindings/LibDay";
import type { Edit } from "./bindings/Edit";

/** A library day; `outside` marks days the UI adds from folders outside the library. */
export type LibDay = LibDayWire & { outside?: boolean };

export const NO_EDIT: Edit = { angle: 0, crop: null, exposure: 0, contrast: 0, highlights: 0, shadows: 0, temp: 0, tint: 0, vibrance: 0, saturation: 0 };
