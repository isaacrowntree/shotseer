//! The shapes the desktop app sends its UI (Tauri command results and events), beside the ones
//! in [`crate::browse`]. TypeScript definitions are generated from these (`specta::Type`, with the
//! app's commands and events, by its `cargo test`) into `app/frontend/src/lib/bindings.ts`, so the
//! frontend can't drift from the Rust side.

use crate::browse::{CardInfo, Shot};
use crate::config::Settings;
use serde::Serialize;

#[derive(Serialize, specta::Type)]
pub struct AppInfo {
    pub settings: Settings,
    pub first_run: bool,
    pub defaults: Settings,
    pub cards: Vec<CardInfo>,
    pub importing: bool,
    pub autostart: bool,
    /// The login item's state in words when it needs the user (macOS: waiting for approval).
    pub autostart_note: Option<String>,
    pub settings_path: String,
    pub version: String,
    /// ffmpeg or the AI runtime/model isn't installed yet: offer the components setup.
    pub needs_components: bool,
}

#[derive(Serialize, Clone, specta::Type)]
#[serde(rename = "Progress")]
pub struct ProgressDto {
    pub files_done: u64,
    pub files_total: u64,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
}

#[derive(Serialize, Clone, specta::Type)]
#[serde(rename = "ImportDone")]
pub struct DoneDto {
    pub root: String,
    pub copied: usize,
    pub bytes: u64,
    pub verified: usize,
    pub backed_up: usize,
    pub ejected: bool,
    /// Set when an eject was asked for but the system refused it: what happened and what to do.
    pub eject_note: Option<String>,
    pub cancelled: bool,
    /// Why the import ended early by itself, in a sentence ("The card was removed after 412 of
    /// 2,000 files. Insert it again to copy the rest.").
    pub stopped: Option<String>,
    /// Every file that didn't make it (the UI groups them: not copied / copied, backup failed).
    pub failures: Vec<FailedFile>,
    /// Safe to format the card now, or what's still only on it.
    pub verdict: crate::browse::Verdict,
    /// Every day folder that received files (photos first, then clips): "Show in library" opens them all.
    pub days: Vec<ImportedDay>,
    /// Shots copied, in the user's units (D10): photos (a RAW with its JPEG twin is one) and clips.
    pub photos: usize,
    pub clips: usize,
}

/// A day folder an import put files into.
#[derive(Serialize, Clone, specta::Type)]
pub struct ImportedDay {
    #[specta(type = crate::sync::Stream)]
    pub stream: &'static str,
    /// The folder (absolute) and its name ("2026-11-08 Fiesta del Sol").
    pub path: String,
    pub name: String,
    /// Its path relative to the library (as the library's day list has it).
    pub rel: String,
    /// Shots that landed in it.
    pub shots: usize,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct FailedFile {
    /// The file on the card.
    pub path: String,
    pub name: String,
    pub stage: crate::plan::Stage,
    /// What happened and what to do, in a sentence.
    pub reason: String,
    /// The raw error.
    pub detail: String,
}

impl From<&crate::plan::Failure> for FailedFile {
    fn from(f: &crate::plan::Failure) -> Self {
        FailedFile {
            path: f.item.path.display().to_string(),
            name: f.item.name.clone(),
            stage: f.stage,
            reason: f.cause.sentence(&f.drive),
            detail: f.detail.clone(),
        }
    }
}

#[derive(Serialize, specta::Type)]
pub struct UpdatesDto {
    pub app: AppUpdate,
    pub components: Vec<crate::components::Status>,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct ComponentProgress {
    pub id: String,
    pub got: u64,
    pub total: u64,
    pub what: String,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct ComponentsDone {
    pub installed: Vec<String>,
    pub error: Option<String>,
    /// The AI runtime changed after it was already loaded: a restart picks it up.
    pub restart: bool,
}

#[derive(Serialize, specta::Type)]
#[serde(rename = "Cull")]
/// A shot's automatic verdicts (ADR 0010). Your own marks travel on `Shot`, never here.
pub struct CullDto {
    pub id: String,
    pub stack: Option<usize>,
    pub stack_size: usize,
    pub best: bool,
    pub blurry: bool,
    pub misfire: bool,
    /// A main subject is blinking.
    pub eyes_closed: bool,
    /// A main subject's face is soft although the frame is sharp.
    pub soft_face: bool,
    /// Suggested pick (never counted as a Pick: that's only your flag).
    pub suggested: bool,
    pub reasons: Vec<String>,
}

#[derive(Serialize, specta::Type)]
pub struct AiStatus {
    pub available: bool,
    pub indexed: usize,
    pub models_dir: String,
    pub taste: Option<(usize, usize)>,
}

#[derive(Serialize, specta::Type)]
pub struct SearchResult {
    pub tag: Option<String>,
    pub shots: Vec<Shot>,
    /// Ranked by the phrase itself (SigLIP 2 text encoder), not a tag.
    pub by_text: bool,
}

#[derive(Serialize, Clone, Default, specta::Type)]
pub struct AppUpdate {
    pub current: String,
    /// Newer version on the feed, if any.
    pub available: Option<String>,
    /// Installed by the Siftshot installer (so it can update itself).
    pub installed: bool,
    /// Downloaded and waiting for a restart.
    pub pending: Option<String>,
    pub error: Option<String>,
    /// Built on this Mac with `./build-mac.sh`: never offered the release feed's build; rebuilt from source instead.
    pub self_built: bool,
}

#[derive(Serialize, Clone, specta::Type)]
#[serde(rename = "UpdatesAvailable")]
pub struct Available {
    pub app: Option<String>,
    pub components: Vec<String>,
}

#[derive(Serialize, specta::Type)]
pub struct OldImports {
    pub library: Option<String>,
    pub exports: Option<String>,
    pub dumps: Vec<String>,
    pub export_folders: Vec<String>,
    pub catalogs: Vec<String>,
    pub lightroom: Option<String>,
}

#[derive(Serialize, specta::Type)]
pub struct DumpSummary {
    pub path: String,
    pub originals: usize,
    pub original_bytes: u64,
    pub exports: usize,
    pub duplicates: usize,
    pub videos_left: usize,
}

#[derive(Serialize, specta::Type)]
pub struct MergeSummary {
    pub library: String,
    pub exports_root: String,
    pub dumps: Vec<DumpSummary>,
    pub originals: usize,
    pub original_bytes: u64,
    pub days: usize,
    pub exports: usize,
    pub export_bytes: u64,
    pub duplicates: usize,
    pub duplicate_bytes: u64,
    pub videos_left: usize,
    pub cross_drive_bytes: u64,
    pub library_free: Option<u64>,
    pub lightroom: Option<String>,
    pub lightroom_total: usize,
    pub lightroom_tracked: usize,
    pub lightroom_open: bool,
    pub sample: Vec<(String, String)>,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct MergeDone {
    pub moved: usize,
    pub exports_moved: usize,
    pub errors: Vec<(String, String)>,
    pub log: Option<String>,
    pub relinked: Option<usize>,
    pub backup: Option<String>,
    pub failed: Option<String>,
}

#[derive(Serialize, specta::Type)]
pub struct SyncStatus {
    pub role: crate::config::Role,
    pub name: String,
    pub peers: Vec<(String, Option<String>)>,
    pub found: Vec<crate::sync::Found>,
    pub keep: crate::config::Keep,
    pub keep_days: u32,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct SyncProgress {
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: String,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct SyncDone {
    pub main: String,
    pub files: usize,
    pub sent: usize,
    pub bytes_sent: u64,
    pub freeable: u64,
    pub failed: Vec<(String, String)>,
    pub error: Option<String>,
}

/// The player's view of a clip: how to play it and where from.
#[derive(Serialize, specta::Type)]
pub struct PlayerSource {
    pub info: crate::video::VideoInfo,
    /// The clip itself (range requests), for codecs the webview plays.
    pub file_url: String,
    /// The live preview stream; append `&s=<seconds>`.
    pub live_url: String,
    /// Scrub storyboard sprite (made on first request).
    pub story_url: String,
}
