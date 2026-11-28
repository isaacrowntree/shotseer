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
    /// stream ONBOARD: offer the optional downloads at startup (missing, and not put off with "Later").
    pub offer_components: bool,
    /// Siftshot can open at login from where it runs (installed; not a test instance).
    pub autostart_possible: bool,
    /// Where the tray / menu bar icon is, in words for this OS.
    pub tray_hint: String,
    /// The log file (Show Logs), and a crash report from the last run not yet looked at.
    pub log_path: Option<String>,
    pub last_crash: Option<String>,
    /// "Windows 11 (26100)", "macOS 15.3": for the problem report.
    pub os: String,
    /// Things to say once, quietly (a library that moved and was followed).
    pub notes: Vec<String>,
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
pub struct ComponentProblem {
    pub id: String,
    pub title: String,
    pub problem: crate::components::Problem,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct ComponentsDone {
    pub installed: Vec<String>,
    pub error: Option<String>,
    /// Each component that failed, in words (D10).
    pub problems: Vec<ComponentProblem>,
    /// Stopped by Cancel.
    pub cancelled: bool,
    /// The AI runtime changed after it was already loaded: a restart picks it up.
    pub restart: bool,
}

#[derive(Serialize, specta::Type, Debug, Clone)]
#[serde(rename = "Cull")]
/// A shot's automatic verdicts (ADR 0010). Your own marks travel on `Shot`, never here.
pub struct CullDto {
    pub id: String,
    /// The best frame of its stack (or not in one). Stacks themselves travel on `Shot` (`stacks`).
    pub best: bool,
    pub blurry: bool,
    pub misfire: bool,
    /// A main subject is blinking.
    pub eyes_closed: bool,
    /// A main subject's face is soft although the frame is sharp.
    pub soft_face: bool,
    /// Suggested pick (never counted as a Pick: that's only your flag).
    pub suggested: bool,
    /// A good frame the keep-about-N cut dropped by a little (E-A4).
    pub close_call: bool,
    /// Why, for every call (E-A4).
    pub reasons: Vec<String>,
    /// On a group shot stack's best frame: each person's best face and the frames by how many look
    /// good (E-A3).
    pub faces: Option<GroupFaces>,
}

#[derive(Serialize, specta::Type, Debug, Clone, PartialEq)]
pub struct GroupFaces {
    pub people: Vec<PersonFace>,
    pub frames: Vec<FrameGood>,
}

#[derive(Serialize, specta::Type, Debug, Clone, PartialEq)]
pub struct PersonFace {
    /// Their People name, if People knows them.
    pub name: Option<String>,
    /// "Person 2" when there's no name: numbered left to right.
    pub number: u32,
    /// The shot (id) with their best face, and the face's box (fractions of the picture).
    pub shot: String,
    pub rect: [f32; 4],
    pub open: Option<bool>,
}

#[derive(Serialize, specta::Type, Debug, Clone, PartialEq)]
pub struct FrameGood {
    pub shot: String,
    pub good: u32,
    pub of: u32,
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
    /// What the row says: "self-built" | "pending" | "available" | "up-to-date" | "check-failed" |
    /// "not-installed" | "dev" (stream ONBOARD: a failed check never reads "Up to date").
    pub status: String,
    /// The sentence under it (what to do), when there's something to say.
    pub note: Option<String>,
}

#[derive(Serialize, serde::Deserialize, Clone, Default, Debug, PartialEq, specta::Type)]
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
    /// Past tidy-ups of the library (newest first), each with its Undo (from the merge logs).
    pub merges: Vec<crate::merge::MergeLog>,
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
    /// Originals renamed into the library on the same drive (nothing copied, nothing deleted).
    pub moved_in_place: usize,
    /// Originals copied from other drives (those drives' folders), checked by checksum.
    pub cross_drive: usize,
    pub cross_drive_from: Vec<String>,
    /// Those originals are removed from the other drive once the backup copy is checked too;
    /// false: they stay where they are (no backup drive set, or it isn't plugged in).
    pub originals_removed: bool,
    /// The photo backup folder that merged originals are copied to, and whether it's plugged in.
    pub backup: Option<String>,
    pub backup_present: bool,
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
    /// Copied originals left where they were.
    pub kept: usize,
    /// Originals copied to the backup drive.
    pub backed_up: usize,
    /// Day folders the photos went into (library-relative), and the backup folder.
    pub days: Vec<String>,
    pub photo_backup: Option<String>,
    /// The tidy-up stopped before the end (the user pressed Stop).
    pub stopped: bool,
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
    /// Paired computers: the main library (on a travel machine) or the travel computers (on the main one).
    pub peers: Vec<SyncPeer>,
    pub found: Vec<crate::sync::Found>,
    pub keep: crate::config::Keep,
    pub keep_days: u32,
    /// Travel machine: the last send, while its freeing choice is open (kept across restarts).
    pub last: Option<SyncDone>,
    /// Travel machine: files and bytes not yet on the main library (by name and size).
    pub pending_files: usize,
    pub pending_bytes: u64,
    /// Main library: this computer's addresses on the local network (to type on a travel machine).
    pub addresses: Vec<String>,
    /// Main library: its library folders and whether each is plugged in.
    pub folders: Vec<SyncFolder>,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct SyncPeer {
    pub id: String,
    pub name: String,
    pub addr: Option<String>,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct SyncFolder {
    /// "photos" | "videos"
    pub stream: String,
    pub path: String,
    pub present: bool,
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
    /// Files now on the main library (sent, or already there).
    pub files: usize,
    /// Of those, sent this time.
    pub sent: usize,
    pub bytes_sent: u64,
    /// Files this computer has in its libraries.
    pub total: usize,
    /// Not tried yet because the send stopped (`stopped` says why).
    pub remaining: usize,
    pub stopped: Option<String>,
    /// Everything is on the main library: nothing failed, stopped or left.
    pub complete: bool,
    /// What each freeing choice would free: everything sent / keep the last `keep_days` days.
    pub freeable: u64,
    pub freeable_recent: u64,
    pub failed: Vec<(String, String)>,
    /// Photo values the main library kept because they were changed there more recently.
    pub kept_main: usize,
    pub error: Option<String>,
}

impl SyncDone {
    pub fn from_report(rep: &crate::sync::Report, keep_days: u32) -> SyncDone {
        SyncDone {
            main: rep.main.clone(),
            files: rep.sent.len(),
            sent: rep.sent.iter().filter(|x| !x.existed).count(),
            bytes_sent: rep.bytes_sent,
            total: rep.total,
            remaining: rep.remaining,
            stopped: rep.stopped.clone(),
            complete: rep.complete(),
            freeable: rep.freeable(),
            freeable_recent: rep.freeable_by(crate::config::Keep::Recent, keep_days),
            failed: rep.failed.clone(),
            kept_main: rep.kept_main.len(),
            error: None,
        }
    }
    pub fn error(main: String, e: String) -> SyncDone {
        SyncDone {
            main,
            files: 0,
            sent: 0,
            bytes_sent: 0,
            total: 0,
            remaining: 0,
            stopped: None,
            complete: false,
            freeable: 0,
            freeable_recent: 0,
            failed: vec![],
            kept_main: 0,
            error: Some(e),
        }
    }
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
    /// stream ONBOARD (J11-04): ffprobe/ffmpeg aren't installed, so `info` is only a guess from the
    /// file name: the webview tries the file itself, and a clip it can't play offers video support.
    pub unprobed: bool,
    /// ffmpeg is there (the live preview stream for clips the webview can't play).
    pub ffmpeg: bool,
}
