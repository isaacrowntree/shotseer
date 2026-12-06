//! Deciding what goes where, then doing it.

use crate::config::{Preset, Settings};
use crate::library::Library;
use crate::media::{Item, Kind};
use anyhow::{Context, Result, bail};
use chrono::{Datelike, Duration, NaiveDateTime};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stream {
    Photos,
    Videos,
}

impl Stream {
    pub fn of(kind: Kind) -> Stream {
        if kind.is_video() { Stream::Videos } else { Stream::Photos }
    }
    pub fn label(self) -> &'static str {
        match self {
            Stream::Photos => "Photos",
            Stream::Videos => "Videos",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Copy; the source is never touched (cards).
    Copy,
    /// Move; for reorganising folders that are already on disk.
    Move,
}

#[derive(Debug, Clone)]
pub struct StreamOptions {
    pub dest: PathBuf,
    pub layout: String,
    pub keep_companions: bool,
    /// Mirror every copied file to this root, same relative path.
    pub backup: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct PlanOptions {
    /// `None` = this stream is switched off (or has no destination yet).
    pub photos: Option<StreamOptions>,
    pub videos: Option<StreamOptions>,
    pub day_starts_at_hour: u32,
    pub mode: Mode,
    /// Only import these shots (group keys); `None` = everything new.
    pub only_groups: Option<HashSet<String>>,
    /// Event names for new day folders, keyed by "YYYY-MM-DD": 2026-11-08 → "2026-11-08 Fiesta del Sol".
    pub day_names: HashMap<String, String>,
    /// Event names for new VIDEO day folders only (photos keep `day_names`), same keys plus
    /// "*" for every day: 2026-11-21 → "2026-11-21 Beach Wedding - Byron Bay".
    pub video_names: HashMap<String, String>,
    /// File everything into this segment of its day: a numbered sub-folder (`<day>/02 Portraits`),
    /// found by number even after a rename (see `segments`). `None`: the day folder itself.
    pub segment: Option<crate::segments::Segment>,
    /// Re-read and checksum every copy.
    pub verify: bool,
}

impl PlanOptions {
    pub fn from_settings(s: &Settings) -> Self {
        let conv = |p: &Preset| {
            p.dest.clone().filter(|_| p.enabled).map(|dest| StreamOptions {
                dest,
                layout: p.layout.clone(),
                keep_companions: p.keep_companions,
                backup: p.backup.clone(),
            })
        };
        PlanOptions {
            photos: conv(&s.photos),
            videos: conv(&s.videos),
            day_starts_at_hour: s.day_starts_at_hour,
            mode: Mode::Copy,
            only_groups: None,
            day_names: HashMap::new(),
            video_names: HashMap::new(),
            segment: None,
            verify: s.verify,
        }
    }
    fn stream(&self, s: Stream) -> Option<&StreamOptions> {
        match s {
            Stream::Photos => self.photos.as_ref(),
            Stream::Videos => self.videos.as_ref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// This file was imported before (by name+size+shot time).
    AlreadyImported,
    /// Identical content already exists in the library at this path.
    Duplicate(PathBuf),
    /// JPEG next to a RAW (photos), or XML sidecar (videos), with companions off.
    CompanionOff,
    /// Stream switched off or has no destination.
    StreamOff,
    /// Left unticked in the import view.
    NotSelected,
    /// Imported before, but its library copy isn't there any more (deleted or moved out of the
    /// library since): only on the card now. Ticking it imports it again.
    Gone,
}

#[derive(Debug, Clone)]
pub struct Copy {
    pub item: Item,
    pub stream: Stream,
    pub target: PathBuf,
    /// Second copy (mirror on the backup drive), if a backup is set.
    pub backup: Option<PathBuf>,
    /// Already in the library, but its backup copy is missing (an earlier backup failed):
    /// only mirror `target` to `backup`.
    pub backup_only: bool,
}

#[derive(Debug, Default, Clone)]
pub struct StreamSummary {
    pub found: usize,
    pub new_files: usize,
    pub new_bytes: u64,
    pub skipped: usize,
    pub dest: Option<PathBuf>,
    /// Free space at dest, if known.
    pub free_bytes: Option<u64>,
    pub backup: Option<PathBuf>,
    pub backup_free_bytes: Option<u64>,
    /// Bytes written to the backup drive: the new files' mirrors plus repairs of missing mirrors.
    pub backup_bytes: u64,
    /// Day folders that will receive files (relative to dest).
    pub days: Vec<String>,
    /// Which disk `dest` / `backup` are on ([`volume_key`]): streams and backups sharing a disk
    /// share its free space.
    pub dest_volume: Option<String>,
    pub backup_volume: Option<String>,
    /// The drive `dest` / `backup` live on isn't connected (its mount point is missing).
    pub dest_missing: Option<PathBuf>,
    pub backup_missing: Option<PathBuf>,
}

impl StreamSummary {
    pub fn fits(&self) -> bool {
        let ok = |free: Option<u64>, need: u64| free.is_none_or(|f| f > need + 512 * 1024 * 1024);
        (self.new_bytes == 0 || ok(self.free_bytes, self.new_bytes))
            && (self.backup.is_none() || self.backup_bytes == 0 || ok(self.backup_free_bytes, self.backup_bytes))
    }
    /// Anything to write at all (new files, or backup repairs)?
    pub fn has_work(&self) -> bool {
        self.new_files > 0 || self.backup_bytes > 0
    }
}

pub struct Plan {
    pub source: PathBuf,
    pub mode: Mode,
    pub verify: bool,
    pub copies: Vec<Copy>,
    pub skipped: Vec<(Item, Skip)>,
    pub summary: BTreeMap<Stream, StreamSummary>,
    libs: HashMap<Stream, Library>,
    /// Move mode: append "from\tto" here as each file lands (the merge's undo log).
    pub move_log: Option<PathBuf>,
    /// Move mode, a file copied from another drive: remove the original once the library copy
    /// (always checksum-verified, whatever `verify` says) and the backup copy (when the plan has
    /// one) are verified. Off: copied originals stay where they were.
    pub delete_copied_sources: bool,
}

/// Live progress, shared with a UI thread.
#[derive(Default)]
pub struct Progress {
    pub files_done: AtomicU64,
    pub files_total: AtomicU64,
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
    pub current: Mutex<String>,
    /// Stop after the file being copied.
    pub cancel: AtomicBool,
    /// Stop now, mid-file: the file being copied is abandoned (its hidden part file deleted,
    /// nothing reaches the ledger). Only for quitting when the current file would take too long.
    pub abort: AtomicBool,
    /// Called with each file's library path once it has landed (copied, recorded, backed up).
    pub landed: Option<Landed>,
}

/// See [`Progress::landed`].
pub type Landed = Box<dyn Fn(&Path) + Send + Sync>;

impl Progress {
    /// The app is quitting (its Quit, ⌘Q, Dock › Quit, logout, restart, shutdown): stop after the
    /// file being copied; if that isn't done within `grace` (a long clip on a slow card), abandon
    /// it cleanly. Waits until `finished()` (the run is over) or `limit`; returns `finished()`.
    pub fn stop_for_exit(&self, grace: std::time::Duration, limit: std::time::Duration, finished: impl Fn() -> bool) -> bool {
        let t = std::time::Instant::now();
        self.cancel.store(true, Ordering::Relaxed);
        while !finished() && t.elapsed() < limit {
            if t.elapsed() >= grace {
                self.abort.store(true, Ordering::Relaxed);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        finished()
    }
}

/// Which drive a failed operation was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drive {
    /// The card (or folder) being imported from.
    Card,
    /// The library drive (Photos or Videos destination).
    Library,
    /// The backup drive.
    Backup,
}

/// Why a file failed, in the user's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type)]
pub enum Cause {
    CardRemoved,
    LibraryFull,
    LibraryRemoved,
    BackupFull,
    BackupRemoved,
    /// The card is there but this file couldn't be read from it: maybe damaged (J2-13).
    CardRead,
    /// The copy, read back, didn't match what was read from the card (or the library, for a backup).
    Mismatch,
    /// Anything else (a name clash, a permission): this file only.
    Other,
}

impl Cause {
    /// The cause as a plain sentence (what happened, then what to do). `drive` names the drive
    /// it happened on ([`drive_words`]: "videos drive (T7)").
    pub fn sentence(self, drive: &str) -> String {
        match self {
            Cause::CardRemoved => "The card was removed. Insert it again to copy the rest.".into(),
            Cause::LibraryFull => format!("The {drive} is full. Free some space or choose another folder, then import again."),
            Cause::LibraryRemoved => format!("The {drive} was disconnected. Connect it again, then import again."),
            Cause::BackupFull => format!("The {drive} is full. Free some space or choose another backup folder, then import again."),
            Cause::BackupRemoved => format!("The {drive} was disconnected. Connect it again, then import again."),
            Cause::CardRead => {
                "Couldn't read this file from the card. It may be damaged. Don't format the card yet: try another card reader, then import again.".into()
            }
            Cause::Mismatch => format!(
                "The copy on the {drive} didn't match when it was read back. Import again to retry it; if it happens again, try another cable or card reader."
            ),
            Cause::Other => "This file couldn't be copied. Import again to retry it.".into(),
        }
    }
    /// Affects every file after it too (stop the import rather than fail them one by one).
    fn drive_wide(self) -> bool {
        !matches!(self, Cause::Other | Cause::CardRead | Cause::Mismatch)
    }
}

/// Classify a failed read or write by its `io::ErrorKind` and whether its drive has gone (a
/// pulled card or unplugged drive shows as all sorts of kinds: not found, I/O error, device not
/// configured; its folder no longer existing is what's certain).
pub fn cause_of(kind: std::io::ErrorKind, drive: Drive, drive_gone: bool) -> Cause {
    use std::io::ErrorKind as K;
    let full = matches!(kind, K::StorageFull | K::QuotaExceeded | K::FileTooLarge);
    match drive {
        _ if full && drive == Drive::Library => Cause::LibraryFull,
        _ if full && drive == Drive::Backup => Cause::BackupFull,
        Drive::Card if drive_gone => Cause::CardRemoved,
        Drive::Library if drive_gone => Cause::LibraryRemoved,
        Drive::Backup if drive_gone => Cause::BackupRemoved,
        _ => Cause::Other,
    }
}

/// Which end of a copy an error came from (attached as context, read back by `classify`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Source,
    Dest,
}

impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            End::Source => "reading",
            End::Dest => "writing",
        })
    }
}

/// The copy was abandoned mid-file (`Progress::abort`).
#[derive(Debug)]
struct Aborted;

impl std::fmt::Display for Aborted {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("stopped for quitting")
    }
}

impl std::error::Error for Aborted {}

/// A copy that, read back, isn't what was read (size or checksum).
#[derive(Debug)]
struct Mismatch(String);

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Mismatch {}

/// Classify a copy's error: `from` is the drive it reads, `to` the one it writes; `gone` says
/// whether a drive's folder has disappeared.
fn classify(e: &anyhow::Error, from: Drive, to: Drive, gone: impl Fn(Drive) -> bool) -> Cause {
    let drive = match e.downcast_ref::<End>() {
        Some(End::Source) => from,
        _ => to,
    };
    let kind = e.downcast_ref::<std::io::Error>().map(|e| e.kind()).unwrap_or(std::io::ErrorKind::Other);
    match cause_of(kind, drive, gone(drive)) {
        Cause::Other if e.downcast_ref::<Mismatch>().is_some() => Cause::Mismatch,
        Cause::Other if drive == Drive::Card && from == Drive::Card => Cause::CardRead,
        c => c,
    }
}

/// What happened to a file that didn't make it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type)]
pub enum Stage {
    /// Not in the library: only on the card.
    NotCopied,
    /// In the library, but its backup copy wasn't made.
    BackupFailed,
}

#[derive(Debug, Clone)]
pub struct Failure {
    /// The file on the card.
    pub item: Item,
    pub stage: Stage,
    pub cause: Cause,
    /// The drive it happened on, in words ("videos drive (T7)", "backup drive", "card").
    pub drive: String,
    /// The raw error.
    pub detail: String,
}

/// The import stopped by itself: every file after this would fail the same way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub cause: Cause,
    /// The drive, in words ("videos drive (T7)"): see [`drive_words`].
    pub drive: String,
    /// Files that landed before it stopped, and how many there were to copy.
    pub done: usize,
    pub total: usize,
}

impl Stopped {
    /// "The card was removed after 412 of 2,000 files. Insert it again to copy the rest."
    pub fn sentence(&self) -> String {
        let (done, total, drive) = (thousands(self.done), thousands(self.total), &self.drive);
        match self.cause {
            Cause::CardRemoved => format!("The card was removed after {done} of {total} files. Insert it again to copy the rest."),
            Cause::LibraryFull => format!(
                "The {drive} is full: {done} of {total} files copied. Free some space or choose another folder, then import again to copy the rest."
            ),
            Cause::LibraryRemoved => {
                format!("The {drive} was disconnected after {done} of {total} files. Connect it again, then import again to copy the rest.")
            }
            Cause::BackupFull => format!(
                "The {drive} is full: {done} of {total} files copied. Free some space or choose another backup folder, then import again to copy the rest."
            ),
            Cause::BackupRemoved => {
                format!("The {drive} was disconnected after {done} of {total} files. Connect it again, then import again to copy the rest.")
            }
            Cause::Other | Cause::CardRead | Cause::Mismatch => {
                format!("The import stopped after {done} of {total} files. Import again to copy the rest.")
            }
        }
    }
}

/// 2000 → "2,000".
pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Errors of one drive-wide cause in a row before an import stops (a pulled card or an unplugged
/// drive stops at once: its folder is gone).
const STOP_AFTER: usize = 3;

/// The stop rule: failures of one drive-wide cause in a row.
#[derive(Default)]
struct Streak(Option<(Cause, usize)>);

impl Streak {
    /// A file failed for `cause`: stop now?
    fn failed(&mut self, cause: Cause) -> bool {
        let n = match self.0 {
            Some((was, n)) if was == cause => n + 1,
            _ => 1,
        };
        self.0 = Some((cause, n));
        let removed = matches!(cause, Cause::CardRemoved | Cause::LibraryRemoved | Cause::BackupRemoved);
        cause.drive_wide() && (removed || n >= STOP_AFTER)
    }
    fn landed(&mut self) {
        self.0 = None;
    }
}

pub fn render_layout(layout: &str, day: NaiveDateTime) -> PathBuf {
    let s = layout
        .replace("{date}", &day.format("%Y-%m-%d").to_string())
        .replace("{year}", &format!("{:04}", day.year()))
        .replace("{month}", &format!("{:02}", day.month()))
        .replace("{day}", &format!("{:02}", day.day()));
    s.split(['/', '\\']).filter(|c| !c.is_empty()).collect()
}

/// Build a plan for importing `source` (a card root or any folder).
pub fn build(source: &Path, opts: &PlanOptions) -> Result<Plan> {
    let items = crate::card::scan(source);
    build_from_items(source, items, opts)
}

pub fn build_from_items(source: &Path, items: Vec<Item>, opts: &PlanOptions) -> Result<Plan> {
    let exclude = if opts.mode == Mode::Move { vec![source.to_path_buf()] } else { vec![] };
    let mut libs: HashMap<Stream, Library> = HashMap::new();
    let mut summary: BTreeMap<Stream, StreamSummary> = BTreeMap::new();
    for s in [Stream::Photos, Stream::Videos] {
        let sum = summary.entry(s).or_default();
        if let Some(so) = opts.stream(s) {
            sum.dest = Some(so.dest.clone());
            // A drive that isn't connected: never its parent's (the system disk's) free space.
            sum.dest_missing = missing_drive(&so.dest);
            // A move within the same drive is a rename and needs no space.
            let same_drive_move = opts.mode == Mode::Move && same_volume(source, &so.dest);
            if !same_drive_move && sum.dest_missing.is_none() {
                sum.free_bytes = free_space(&so.dest);
                sum.dest_volume = volume_key(&so.dest);
            }
            if let Some(b) = &so.backup {
                sum.backup = Some(b.clone());
                sum.backup_missing = missing_drive(b);
                if sum.backup_missing.is_none() {
                    sum.backup_free_bytes = free_space(b);
                    sum.backup_volume = volume_key(b);
                }
            }
        }
    }
    for i in &items {
        summary.entry(Stream::of(i.kind)).or_default().found += 1;
    }
    let stream_present = |s: Stream| items.iter().any(|i| Stream::of(i.kind) == s);
    for s in [Stream::Photos, Stream::Videos] {
        if let (Some(so), true) = (opts.stream(s), stream_present(s)) {
            libs.insert(s, Library::open(&so.dest, &exclude).with_context(|| format!("opening {}", so.dest.display()))?);
        }
    }

    // Companions: a camera JPEG/HEIF beside its RAW, an XML sidecar beside its clip. (A HEIC beside a
    // Live Photo .MOV is a photo in its own right, not a companion.) Groups can span two cards (a
    // Sony body writing RAW to one slot and JPEG to the other), so a JPEG is a RAW's twin only when
    // they were taken in the same moment: two bodies' DSC00001 on two cards are different shots.
    let raw_times: HashMap<&str, Vec<NaiveDateTime>> = items.iter().filter(|i| i.kind == Kind::Raw).fold(HashMap::new(), |mut m, i| {
        m.entry(i.group.as_str()).or_default().push(i.taken);
        m
    });
    let has_raw_twin =
        |i: &Item| raw_times.get(i.group.as_str()).is_some_and(|ts| ts.iter().any(|t| (*t - i.taken).num_seconds().abs() <= 2));
    let video_groups: HashSet<&str> = items.iter().filter(|i| i.kind == Kind::Video).map(|i| i.group.as_str()).collect();
    // The same file twice in one import (two card slots recording the same shots, a folder with copies).
    let mut planned: HashMap<String, PathBuf> = HashMap::new();

    let mut keep: Vec<(Item, Stream)> = Vec::new();
    let mut backup_repairs: Vec<Copy> = Vec::new();
    let mut skipped = Vec::new();
    for item in items.iter().cloned() {
        let stream = Stream::of(item.kind);
        let Some(so) = opts.stream(stream) else {
            skipped.push((item, Skip::StreamOff));
            continue;
        };
        if opts.only_groups.as_ref().is_some_and(|g| !g.contains(&item.shot_id())) {
            skipped.push((item, Skip::NotSelected));
            continue;
        }
        let companion =
            (item.kind == Kind::Jpeg && has_raw_twin(&item)) || (item.kind == Kind::Sidecar && video_groups.contains(item.group.as_str()));
        if companion && !so.keep_companions {
            skipped.push((item, Skip::CompanionOff));
            continue;
        }
        let Some(lib) = libs.get_mut(&stream) else { continue };
        // Already in the library: but if a backup is set and its copy is missing or isn't this file
        // (that backup failed or clashed), plan the backup again, so a failed mirror never stays failed.
        let mut repair_backup = |lib: &mut Library, primary: Option<PathBuf>, item: &Item| {
            if let (Some(b), Some(p)) = (&so.backup, primary.filter(|p| p.is_file())) {
                let bk = b.join(p.strip_prefix(&so.dest).unwrap_or(&p));
                if !backup_matches(lib, &p, &bk) {
                    backup_repairs.push(Copy { item: item.clone(), stream, target: p, backup: Some(bk), backup_only: true });
                }
            }
        };
        let key = item.ledger_key();
        // A ledger entry whose file is no longer where it went (deleted or moved out of the library,
        // an undone merge) doesn't count: that file isn't in the library any more.
        let gone = lib.ledger_path(&key).is_some_and(|p| !p.exists());
        if lib.in_ledger(&key) && !gone {
            let at = lib.ledger_path(&key);
            repair_backup(lib, at, &item);
            skipped.push((item, Skip::AlreadyImported));
            continue;
        }
        if let Some(dup) = lib.find_duplicate(&item.path, item.size)? {
            repair_backup(lib, Some(dup.clone()), &item);
            skipped.push((item, Skip::Duplicate(dup)));
            continue;
        }
        // Copying from a card: a shot imported before and deleted from the library since isn't
        // brought back unasked (it was probably a reject), but it isn't "in the library" either.
        // Ticked explicitly, it's imported again.
        let ticked = opts.only_groups.as_ref().is_some_and(|g| g.contains(&item.shot_id()));
        if gone && opts.mode == Mode::Copy && !ticked {
            skipped.push((item, Skip::Gone));
            continue;
        }
        if let Some(first) = planned.get(&key)
            && let (Ok(a), Ok(b)) = (crate::library::hash_file(first), crate::library::hash_file(&item.path))
            && a == b
        {
            skipped.push((item.clone(), Skip::Duplicate(first.clone())));
            continue;
        }
        planned.insert(key, item.path.clone());
        keep.push((item, stream));
    }

    // Assign targets group by group so a RAW and its JPEG share a name suffix.
    // A group spanning two cards can hold two different files of one name (two bodies' DSC00001):
    // each later one of a name opens its own sub-group, so it gets its own suffix.
    let mut by_group: BTreeMap<(Stream, String, usize), Vec<Item>> = BTreeMap::new();
    let mut names_seen: HashMap<(Stream, String, String), usize> = HashMap::new();
    for (item, s) in keep {
        let seen = names_seen.entry((s, item.group.clone(), item.name.to_lowercase())).or_default();
        by_group.entry((s, item.group.clone(), *seen)).or_default().push(item);
        *seen += 1;
    }
    let mut planned: HashSet<String> = HashSet::new();
    let mut day_dirs: HashMap<(Stream, PathBuf), PathBuf> = HashMap::new();
    let mut copies = Vec::new();
    for ((stream, _, _), group) in by_group {
        let Some(so) = opts.stream(stream) else { continue };
        let lib = &libs[&stream];
        let day = group[0].taken - Duration::hours(opts.day_starts_at_hour as i64);
        let rel = render_layout(&so.layout, day);
        let date_key = day.format("%Y-%m-%d").to_string();
        let dir = day_dirs
            .entry((stream, rel.clone()))
            .or_insert_with(|| {
                let d = lib.day_dir(&rel);
                // A new day folder takes the event name typed at import; existing folders are kept as they are.
                let named = match stream {
                    Stream::Videos => opts.video_names.get(&date_key).or(opts.video_names.get("*")).or(opts.day_names.get(&date_key)),
                    Stream::Photos => opts.day_names.get(&date_key),
                };
                let day = match named.map(|n| folder_safe(n)).filter(|n| !n.is_empty()) {
                    Some(name) if !d.exists() => {
                        let base = d.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                        d.with_file_name(format!("{base} {name}"))
                    }
                    _ => d,
                };
                match &opts.segment {
                    Some(seg) => crate::segments::dir_for(&day, seg),
                    None => day,
                }
            })
            .clone();
        let name_for = |item: &Item, n: usize| {
            if n == 0 {
                item.name.clone()
            } else {
                let p = Path::new(&item.name);
                let stem = p.file_stem().unwrap_or_default().to_string_lossy();
                let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                format!("{stem}_{n}{ext}")
            }
        };
        // Taken in the library, on disk, by this plan, or on the backup drive (where a clash would
        // refuse the mirror).
        let backup_of = |p: &Path| so.backup.as_ref().map(|b| b.join(p.strip_prefix(&so.dest).unwrap_or(p)));
        let taken = |p: &Path| {
            lib.exists(p) || p.exists() || planned.contains(&crate::library::key_path(p)) || backup_of(p).is_some_and(|b| b.exists())
        };
        let n =
            (0..10_000).find(|&n| group.iter().all(|i| !taken(&dir.join(name_for(i, n))))).context("could not find a free file name")?;
        for item in group {
            let target = dir.join(name_for(&item, n));
            planned.insert(crate::library::key_path(&target));
            let backup = backup_of(&target);
            copies.push(Copy { item, stream, target, backup, backup_only: false });
        }
    }
    copies.sort_by(|a, b| a.item.taken.cmp(&b.item.taken).then(a.item.name.cmp(&b.item.name)));

    for c in &backup_repairs {
        summary.entry(c.stream).or_default().backup_bytes += c.item.size;
    }
    for c in copies.iter().filter(|c| !c.backup_only) {
        let sum = summary.entry(c.stream).or_default();
        if c.backup.is_some() {
            sum.backup_bytes += c.item.size;
        }
        sum.new_files += 1;
        sum.new_bytes += c.item.size;
        let dir = c.target.parent().unwrap_or(Path::new(""));
        let rel = dir.strip_prefix(&libs[&c.stream].root).unwrap_or(dir);
        let r = rel.to_string_lossy().replace('\\', "/");
        if !sum.days.contains(&r) {
            sum.days.push(r);
        }
    }
    for (i, _) in &skipped {
        summary.entry(Stream::of(i.kind)).or_default().skipped += 1;
    }
    for l in libs.values_mut() {
        l.save_hash_cache()?;
    }
    copies.extend(backup_repairs);
    Ok(Plan {
        source: source.to_path_buf(),
        mode: opts.mode,
        verify: opts.verify,
        copies,
        skipped,
        summary,
        libs,
        move_log: None,
        delete_copied_sources: true,
    })
}

pub struct Outcome {
    pub copied: usize,
    pub bytes: u64,
    /// Copies (and backups) re-read and checksum-matched.
    pub verified: usize,
    pub backed_up: usize,
    /// Every failure as (path, raw error): the file on the card, or the backup copy that failed.
    pub errors: Vec<(PathBuf, String)>,
    /// The same failures, with what they mean (same order as `errors`).
    pub failures: Vec<Failure>,
    pub cancelled: bool,
    /// Stopped by itself after repeated errors of one cause (card removed, drive full…).
    pub stopped: Option<Stopped>,
    /// Copies never tried (cancelled or stopped).
    pub untried: Vec<Copy>,
    /// What the plan left on the card (not ticked, stream off, companions off) or found in the library.
    pub skipped: Vec<(Item, Skip)>,
    /// Every file that landed: (from, to). Used for Lightroom relinking and undo logs.
    pub moves: Vec<(PathBuf, PathBuf)>,
    /// Move mode: originals copied from another drive and left where they were (no backup copy
    /// was verified, or the plan keeps them: [`Plan::delete_copied_sources`]).
    pub kept_sources: Vec<PathBuf>,
}

/// Carry out a plan. Files are written to a hidden temp name, size-checked,
/// timestamped, then renamed into place — a crash never leaves a half file
/// under the real name, and re-running simply resumes.
///
/// Stops early when cancelled (after the current file), aborted (`Progress::abort`, mid-file,
/// cleanly), or when errors show the whole drive is affected: the card or a drive is gone, or
/// [`STOP_AFTER`] files in a row failed for one drive-wide cause (see [`Outcome::stopped`]).
pub fn execute(mut plan: Plan, progress: &Progress) -> Outcome {
    progress.files_total.store(plan.copies.len() as u64, Ordering::Relaxed);
    progress.bytes_total.store(plan.copies.iter().map(|c| c.item.size).sum(), Ordering::Relaxed);
    let mut out = Outcome {
        copied: 0,
        bytes: 0,
        verified: 0,
        backed_up: 0,
        errors: vec![],
        failures: vec![],
        cancelled: false,
        stopped: None,
        untried: vec![],
        skipped: std::mem::take(&mut plan.skipped),
        moves: vec![],
        kept_sources: vec![],
    };
    let verify = plan.verify;
    let total = plan.copies.iter().filter(|c| !c.backup_only).count();
    // Each drive's folder: one that was there at the start and no longer is has gone with its
    // drive (an unplugged disk). It's never created again (that would fill the system disk with
    // what was meant for the drive); a folder that's new for this import is created as usual.
    let roots: HashMap<Stream, (PathBuf, Option<PathBuf>)> =
        plan.summary.iter().filter_map(|(s, sum)| Some((*s, (sum.dest.clone()?, sum.backup.clone())))).collect();
    let existed: HashSet<PathBuf> =
        roots.values().flat_map(|(d, b)| std::iter::once(d.clone()).chain(b.clone())).filter(|p| p.is_dir()).collect();
    let vanished = |p: &Path| existed.contains(p) && !p.is_dir();
    let missing = |p: &Path| -> anyhow::Error {
        anyhow::Error::new(std::io::Error::new(std::io::ErrorKind::NotFound, format!("{} is no longer there", p.display())))
            .context(End::Dest)
    };
    // Read ahead: the next files come off the card while this one is written and flushed.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Option<Prefetched>>(2);
    let ahead: Vec<(PathBuf, u64)> = plan.copies.iter().map(|c| (c.item.path.clone(), c.item.size)).collect();
    let reader = std::thread::spawn(move || {
        for (p, size) in ahead {
            let got = (size <= PREFETCH_MAX).then(|| read_hashed(&p)).and_then(|r| r.ok());
            if tx.send(got).is_err() {
                break;
            }
        }
    });
    let copies = std::mem::take(&mut plan.copies);
    let mut streak = Streak::default();
    let mut next = 0;
    while next < copies.len() {
        let c = &copies[next];
        if progress.cancel.load(Ordering::Relaxed) || progress.abort.load(Ordering::Relaxed) {
            out.cancelled = true;
            break;
        }
        next += 1;
        let pre = rx.recv().ok().flatten();
        *crate::util::lock(&progress.current) = c.item.name.clone();
        let (dest, backup_root) = roots.get(&c.stream).cloned().unwrap_or_default();
        let gone = |d: Drive| match d {
            Drive::Card => c.item.path.parent().is_none_or(|p| !p.is_dir()),
            Drive::Library => vanished(&dest),
            Drive::Backup => backup_root.as_deref().is_some_and(vanished),
        };
        let backup = |target: &Path, b: &Path| match &backup_root {
            Some(root) if vanished(root) => Err(missing(root)),
            _ => backup_copy(target, b, c.item.size, verify, &progress.abort),
        };
        // What went wrong with this file, if anything (a backup failure doesn't undo the copy).
        let mut failed: Option<(Stage, Cause, PathBuf, anyhow::Error)> = None;
        if c.backup_only {
            // Repair a missing backup from the library copy.
            if let Some(b) = &c.backup {
                match backup(&c.target, b) {
                    Ok(v) => {
                        out.backed_up += 1;
                        out.verified += v as usize;
                    }
                    Err(e) => failed = Some((Stage::BackupFailed, classify(&e, Drive::Library, Drive::Backup, gone), b.clone(), e)),
                }
            }
        } else {
            #[expect(clippy::unwrap_used, reason = "every copy's stream has a library: the plan made both")]
            let lib = plan.libs.get_mut(&c.stream).unwrap();
            let log = plan.move_log.clone();
            let landed =
                if vanished(&dest) { Err(missing(&dest)) } else { transfer(&c.item, &c.target, plan.mode, verify, pre, &progress.abort) };
            // A cross-drive move copied the file: its original goes only after every copy is verified.
            let mut copied_from_source = false;
            let landed = landed.map(|(v, copied)| {
                copied_from_source = copied;
                v
            });
            match landed.and_then(|v| {
                // Moves are logged the moment they land (before anything else can fail), for undo,
                // with the ledger key, so undo can take the file back out of the ledger too.
                if let Some(l) = &log {
                    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(l)?;
                    let line = format!("{}\t{}\t{}\n", c.item.path.display(), c.target.display(), c.item.ledger_key());
                    std::io::Write::write_all(&mut f, line.as_bytes())?;
                    f.sync_data()?;
                }
                lib.record(&c.item.ledger_key(), &c.target, c.item.size)?;
                Ok(v)
            }) {
                Ok(verified) => {
                    out.verified += verified as usize;
                    out.moves.push((c.item.path.clone(), c.target.clone()));
                    let mut backed_up = c.backup.is_none();
                    if let Some(b) = &c.backup {
                        *crate::util::lock(&progress.current) = format!("{} (backup)", c.item.name);
                        match backup(&c.target, b) {
                            Ok(v) => {
                                out.backed_up += 1;
                                out.verified += v as usize;
                                backed_up = true;
                            }
                            Err(e) => failed = Some((Stage::BackupFailed, classify(&e, Drive::Library, Drive::Backup, gone), b.clone(), e)),
                        }
                    }
                    if copied_from_source {
                        if backed_up && plan.delete_copied_sources {
                            if let Err(e) = std::fs::remove_file(&c.item.path) {
                                out.kept_sources.push(c.item.path.clone());
                                out.errors
                                    .push((c.item.path.clone(), format!("copied and verified, but the original couldn't be removed: {e}")));
                            }
                        } else {
                            out.kept_sources.push(c.item.path.clone());
                        }
                    }
                    if c.item.kind == Kind::Video
                        && let Some(th) = crate::preview::sony_clip_thumbnail(&c.item.path)
                    {
                        let dst = Library::thumb_path(&lib.root, &c.target);
                        let _ = crate::util::parent(&dst).map(std::fs::create_dir_all);
                        let _ = std::fs::copy(th, dst);
                    }
                    out.copied += 1;
                    out.bytes += c.item.size;
                }
                Err(e) => {
                    let cause = classify(&e, Drive::Card, Drive::Library, gone);
                    failed = Some((Stage::NotCopied, cause, c.item.path.clone(), e));
                }
            }
        }
        progress.files_done.fetch_add(1, Ordering::Relaxed);
        progress.bytes_done.fetch_add(c.item.size, Ordering::Relaxed);
        match failed {
            // Quitting: this file was abandoned cleanly; it's untried, not failed.
            Some((_, _, _, e)) if e.downcast_ref::<Aborted>().is_some() => {
                out.cancelled = true;
                next -= 1;
                break;
            }
            Some((stage, cause, path, e)) => {
                let detail = format!("{e:#}");
                out.errors.push((path, if stage == Stage::BackupFailed { format!("backup: {detail}") } else { detail.clone() }));
                let drive = match cause {
                    Cause::LibraryFull | Cause::LibraryRemoved => drive_words(c.stream, Drive::Library, &dest),
                    Cause::BackupFull | Cause::BackupRemoved => {
                        drive_words(c.stream, Drive::Backup, backup_root.as_deref().unwrap_or(&dest))
                    }
                    Cause::Mismatch if stage == Stage::BackupFailed => {
                        drive_words(c.stream, Drive::Backup, backup_root.as_deref().unwrap_or(&dest))
                    }
                    Cause::Mismatch => drive_words(c.stream, Drive::Library, &dest),
                    _ => "card".into(),
                };
                out.failures.push(Failure { item: c.item.clone(), stage, cause, drive: drive.clone(), detail });
                // The same drive-wide cause again: after a few in a row (or at once when the drive
                // is gone), every file left would fail the same way.
                if streak.failed(cause) {
                    out.stopped = Some(Stopped { cause, drive, done: out.copied, total });
                    break;
                }
            }
            None => {
                streak.landed();
                if let Some(f) = &progress.landed {
                    f(&c.target);
                }
            }
        }
    }
    out.untried = copies.into_iter().skip(next).collect();
    drop(rx);
    let _ = reader.join();
    for l in plan.libs.values_mut() {
        let _ = l.save_hash_cache();
    }
    let roots: Vec<PathBuf> = plan.libs.values().map(|l| l.root.clone()).collect();
    // Never a file's failure (the files landed): reported, never counted against the import.
    for (lib, e) in carry_state(&roots, &out.moves) {
        tracing::warn!("warning: {}: {e}", lib.display());
    }
    out
}

/// What shotseer knew about each landed file comes with it (ADR 0020): from the library it came
/// from (copying or tidying photos out of another shotseer library), else from its own sidecar.
/// Never over state the destination already has. Returns problems, per library.
fn carry_state(roots: &[PathBuf], moves: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, String)> {
    use crate::photo_state;
    use crate::relpath::RelPath;
    let mut errors = vec![];
    for root in roots {
        let landed: Vec<&(PathBuf, PathBuf)> = moves.iter().filter(|(_, t)| t.starts_with(root)).collect();
        if landed.is_empty() {
            continue;
        }
        // From another library: group by the library each file came from.
        let mut from: HashMap<PathBuf, Vec<(RelPath, RelPath)>> = HashMap::new();
        for (src, dst) in &landed {
            if let Some(src_root) = crate::library::root_of(src).filter(|r| r != root)
                && let (Some(a), Some(b)) = (RelPath::from_abs(&src_root, src), RelPath::from_abs(root, dst))
            {
                from.entry(src_root).or_default().push((a, b));
            }
        }
        for (src_root, pairs) in from {
            for e in photo_state::copy(&src_root, root, &pairs, photo_state::Carry::everything()).errors {
                errors.push((src_root.clone(), format!("state from this library didn't all come along: {e}")));
            }
        }
        let rels: Vec<RelPath> = landed.iter().filter_map(|(_, t)| RelPath::from_abs(root, t)).collect();
        if let Err(e) = photo_state::arrive(root, &rels) {
            errors.push((root.clone(), format!("reading sidecars of the new photos: {e:#}")));
        }
    }
    errors
}

/// Files up to this size are read ahead whole (photos); bigger ones (clips) stream.
const PREFETCH_MAX: u64 = 256 << 20;

/// A whole file read from the card, with the BLAKE3 of what was read.
struct Prefetched {
    bytes: Vec<u8>,
    hash: String,
}

fn read_hashed(src: &Path) -> Result<Prefetched> {
    let bytes = std::fs::read(src).with_context(|| format!("reading {}", src.display()))?;
    let hash = blake3::hash(&bytes).to_hex().to_string();
    Ok(Prefetched { bytes, hash })
}

/// Copy `src` to `dst`, returning the BLAKE3 of what was read. Reading and writing overlap:
/// one thread reads the card while this one hashes and writes.
fn copy_hashed(src: &Path, dst: &Path, abort: &AtomicBool) -> Result<String> {
    use std::io::{Read, Write};
    let mut r = std::fs::File::open(src).context(End::Source)?;
    let mut w = std::fs::File::create(dst).context(End::Dest)?;
    let mut h = blake3::Hasher::new();
    let (tx, rx) = std::sync::mpsc::sync_channel::<std::io::Result<Vec<u8>>>(3);
    std::thread::scope(|s| -> Result<()> {
        s.spawn(move || {
            loop {
                let mut buf = vec![0u8; 8 << 20];
                let mut n = 0;
                // Fill the buffer (reads can come back short).
                let res = loop {
                    match r.read(&mut buf[n..]) {
                        Ok(0) => break Ok(()),
                        Ok(k) => {
                            n += k;
                            if n == buf.len() {
                                break Ok(());
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => break Err(e),
                    }
                };
                buf.truncate(n);
                let done = n == 0 || res.is_err();
                if tx.send(res.map(|_| buf)).is_err() || done {
                    break;
                }
            }
        });
        let rx = rx; // owned here, so it's dropped (unblocking the reader) whatever happens below
        let written = (|| -> Result<()> {
            for chunk in rx.iter() {
                if abort.load(Ordering::Relaxed) {
                    return Err(Aborted.into());
                }
                let chunk = chunk.context(End::Source)?;
                if chunk.is_empty() {
                    break;
                }
                h.update(&chunk);
                w.write_all(&chunk).context(End::Dest)?;
            }
            Ok(())
        })();
        // A full or unplugged destination: stop the reader before the scope waits for it.
        drop(rx);
        written
    })?;
    w.sync_all().context(End::Dest)?;
    Ok(h.finalize().to_hex().to_string())
}

/// Write a file via a hidden temp name; optionally re-read and compare checksums.
/// Returns whether it was verified.
fn write_verified(
    src: &Path,
    target: &Path,
    size: u64,
    mtime: std::time::SystemTime,
    verify: bool,
    pre: Option<Prefetched>,
    abort: &AtomicBool,
) -> Result<bool> {
    let dir = crate::util::parent(target)?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.shotseer-part", crate::util::name(target)));
    // Whatever goes wrong below (a read error, a full or unplugged drive, a mismatch), the hidden
    // part file goes with it; only the final rename disarms this.
    struct PartFile<'a>(Option<&'a Path>);
    impl Drop for PartFile<'_> {
        fn drop(&mut self) {
            if let Some(p) = self.0 {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    let mut guard = PartFile(Some(&tmp));
    if abort.load(Ordering::Relaxed) {
        return Err(Aborted.into());
    }
    let hash = match pre {
        Some(p) => {
            let mut f = std::fs::File::create(&tmp)?;
            std::io::Write::write_all(&mut f, &p.bytes)?;
            f.sync_all()?;
            p.hash
        }
        None => copy_hashed(src, &tmp, abort)?,
    };
    let got = std::fs::metadata(&tmp)?.len();
    if got != size {
        return Err(Mismatch(format!("size mismatch after copy ({got} != {size})")).into());
    }
    if verify && crate::library::hash_file(&tmp)? != hash {
        return Err(Mismatch("checksum mismatch after copy: the file on disk differs from the card".into()).into());
    }
    std::fs::File::options().write(true).open(&tmp)?.set_times(std::fs::FileTimes::new().set_modified(mtime))?;
    if target.exists() {
        bail!("{} already exists (refusing to overwrite)", target.display());
    }
    std::fs::rename(&tmp, target)?;
    guard.0 = None;
    Ok(verify)
}

/// Is `backup` already a mirror of the library file `primary`? Same size and modification time
/// (mirrors carry the original's), else same content. A missing file, or a different photo that
/// happens to sit at that path, is not.
fn backup_matches(lib: &mut Library, primary: &Path, backup: &Path) -> bool {
    let (Ok(b), Ok(p)) = (std::fs::metadata(backup), std::fs::metadata(primary)) else { return false };
    if b.len() != p.len() {
        return false;
    }
    let secs = |m: &std::fs::Metadata| m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    if secs(&b).is_some() && secs(&b) == secs(&p) {
        return true;
    }
    matches!((lib.library_hash(primary), crate::library::hash_file(backup)), (Ok(x), Ok(y)) if x == y)
}

/// Mirror a freshly imported file to the backup drive (read from the primary copy, not the card).
fn backup_copy(primary: &Path, backup: &Path, size: u64, verify: bool, abort: &AtomicBool) -> Result<bool> {
    if let Ok(md) = std::fs::metadata(backup) {
        // Same size isn't enough (uncompressed RAWs are all one size): same content, or refuse.
        if md.len() == size && crate::library::hash_file(backup)? == crate::library::hash_file(primary)? {
            return Ok(false); // already mirrored
        }
        bail!("{} already exists with different content", backup.display());
    }
    let mtime = std::fs::metadata(primary).context(End::Source)?.modified()?;
    write_verified(primary, backup, size, mtime, verify, None, abort)
}

use crate::segments::folder_safe;

thread_local! {
    /// Tests: treat every move on this thread as crossing drives (a rename never happens), as a
    /// second drive would. Thread-local, so a test owns it.
    pub static PRETEND_OTHER_DRIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Put one file at `target`. Returns (checksum-verified, copied from a source that still exists).
/// A move on one drive is a rename; across drives it's a copy, always verified, and the caller
/// removes the original once every copy is safe.
fn transfer(item: &Item, target: &Path, mode: Mode, verify: bool, pre: Option<Prefetched>, abort: &AtomicBool) -> Result<(bool, bool)> {
    let dir = crate::util::parent(target)?;
    std::fs::create_dir_all(dir)?;
    if target.exists() {
        bail!("{} already exists (refusing to overwrite)", target.display());
    }
    if mode == Mode::Move && !PRETEND_OTHER_DRIVE.get() && std::fs::rename(&item.path, target).is_ok() {
        return Ok((false, false));
    }
    // Deleting an original afterwards needs a checksum, whatever the Verify setting.
    let verify = verify || mode == Mode::Move;
    let verified = write_verified(&item.path, target, item.size, item.mtime, verify, pre, abort)
        .with_context(|| format!("copying {}", item.path.display()))?;
    Ok((verified, mode == Mode::Move))
}

pub fn human_bytes(b: u64) -> String {
    let gb = b as f64 / 1e9;
    if gb >= 1.0 { format!("{gb:.1} GB") } else { format!("{:.0} MB", b as f64 / 1e6) }
}

impl Plan {
    /// A short multi-line description for confirm dialogs / terminals.
    pub fn describe(&self) -> String {
        let mut s = String::new();
        for (stream, sum) in &self.summary {
            if sum.found == 0 {
                continue;
            }
            let dest = sum.dest.as_ref().map(|d| d.display().to_string());
            match dest {
                None => s += &format!("{}: {} on card — off / no destination set\n", stream.label(), sum.found),
                Some(d) => {
                    s += &format!("{}: {} new ({}) of {} → {}\n", stream.label(), sum.new_files, human_bytes(sum.new_bytes), sum.found, d);
                    if !sum.days.is_empty() {
                        let shown: Vec<_> = sum.days.iter().take(6).cloned().collect();
                        let more = if sum.days.len() > 6 { format!(" +{} more", sum.days.len() - 6) } else { String::new() };
                        s += &format!("    into {}{more}\n", shown.join(", "));
                    }
                    if !sum.fits() {
                        s += &format!(
                            "    ⚠ NOT ENOUGH SPACE: needs {}, {} free",
                            human_bytes(sum.new_bytes),
                            human_bytes(sum.free_bytes.unwrap_or(0))
                        );
                        if sum.backup.is_some() {
                            s += &format!(
                                "; backup needs {}, {} free",
                                human_bytes(sum.backup_bytes),
                                human_bytes(sum.backup_free_bytes.unwrap_or(0))
                            );
                        }
                        s += "\n";
                    }
                }
            }
        }
        s
    }

    pub fn fits(&self) -> bool {
        self.summary.values().all(|s| !s.has_work() || s.fits()) && self.shortfalls().is_empty()
    }

    /// Disks that can't take what this plan writes to them, summed over everything that lands on
    /// each disk: photos and clips (and their backups) sharing one disk share its free space (J2-09).
    pub fn shortfalls(&self) -> Vec<Shortfall> {
        let mut disks: BTreeMap<String, Shortfall> = BTreeMap::new();
        for (stream, sum) in &self.summary {
            if !sum.has_work() {
                continue;
            }
            let backup_need = if sum.backup.is_some() { sum.backup_bytes } else { 0 };
            let ends = [
                (sum.dest_volume.as_ref(), sum.dest.as_deref(), sum.free_bytes, sum.new_bytes, Drive::Library),
                (sum.backup_volume.as_ref(), sum.backup.as_deref(), sum.backup_free_bytes, backup_need, Drive::Backup),
            ];
            for (vol, path, free, need, drive) in ends {
                let (Some(vol), Some(path), Some(free)) = (vol, path, free) else { continue };
                if need == 0 {
                    continue;
                }
                let d = disks.entry(vol.clone()).or_insert_with(|| Shortfall { drive: String::new(), need: 0, free, uses: vec![] });
                d.need += need;
                d.free = d.free.min(free);
                d.uses.push(drive_words(*stream, drive, path));
            }
        }
        disks
            .into_values()
            .filter(|d| d.need + SPACE_MARGIN > d.free)
            .map(|mut d| {
                d.drive = join_words(&d.uses);
                d
            })
            .collect()
    }

    /// Why this plan mustn't start, in a sentence: a drive isn't connected (never fall back to the
    /// system disk), or a disk can't take what lands on it.
    pub fn preflight(&self) -> std::result::Result<(), String> {
        for (stream, sum) in &self.summary {
            if !sum.has_work() && sum.found == 0 {
                continue;
            }
            if let Some(m) = &sum.dest_missing {
                return Err(not_connected(&drive_words(*stream, Drive::Library, m), m));
            }
            if let Some(m) = &sum.backup_missing {
                return Err(not_connected(&drive_words(*stream, Drive::Backup, m), m));
            }
        }
        match self.shortfalls().first() {
            Some(s) => Err(s.sentence()),
            None => Ok(()),
        }
    }
}

/// "Your photos drive (PhotoSSD) isn't connected (/Volumes/PhotoSSD). Connect it to see what's new
/// on the card and to import."
pub fn not_connected(drive: &str, at: &Path) -> String {
    format!("Your {drive} isn't connected ({}). Connect it to see what's new on the card and to import.", at.display())
}

/// Room to spare on a disk beyond what's written to it.
const SPACE_MARGIN: u64 = 512 * 1024 * 1024;

/// A disk that can't take what lands on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortfall {
    /// Who writes there, in words: "photos drive and videos drive (T7)".
    pub drive: String,
    pub need: u64,
    pub free: u64,
    uses: Vec<String>,
}

impl Shortfall {
    /// "Not enough space on the photos drive and videos drive (T7): this import needs 120 GB, 80 GB is free."
    pub fn sentence(&self) -> String {
        format!(
            "Not enough space on the {}: this import needs {}, {} is free.",
            self.drive,
            human_bytes(self.need + SPACE_MARGIN),
            human_bytes(self.free)
        )
    }
}

/// "a, b and c", with a shared drive name said once at the end ("photos drive and videos drive (T7)").
fn join_words(v: &[String]) -> String {
    let mut v: Vec<String> = v.to_vec();
    v.dedup();
    let suffix = v.first().and_then(|w| w.find(" (").map(|i| w[i..].to_string()));
    if let Some(sfx) = &suffix
        && v.iter().all(|w| w.ends_with(sfx.as_str()))
    {
        let bare: Vec<String> = v.iter().map(|w| w.trim_end_matches(sfx.as_str()).to_string()).collect();
        return format!("{}{sfx}", join_words(&bare));
    }
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        n => format!("{} and {}", v[..n - 1].join(", "), v[n - 1]),
    }
}

/// A drive in words, for sentences: "photos drive (T7)", "videos drive", "backup drive (Backup)".
/// The name in brackets is the volume's (a mounted drive's name, or the drive letter on Windows).
pub fn drive_words(stream: Stream, drive: Drive, path: &Path) -> String {
    let what = match drive {
        Drive::Card => return "card".into(),
        Drive::Library => format!("{} drive", stream.label().to_lowercase()),
        Drive::Backup => "backup drive".to_string(),
    };
    match drive_name(path) {
        Some(n) => format!("{what} ({n})"),
        None => what,
    }
}

/// The name of the drive a path is on, when it isn't the system disk: the mounted volume's name
/// (`/Volumes/T7/Photos` → "T7"), or the drive letter on Windows ("T:").
pub fn drive_name(p: &Path) -> Option<String> {
    #[cfg(windows)]
    {
        let s = p.display().to_string();
        return (s.len() >= 2 && s.as_bytes()[1] == b':').then(|| s[..2].to_ascii_uppercase());
    }
    #[cfg(not(windows))]
    {
        mount_parents().iter().find_map(|parent| {
            let first = p.strip_prefix(parent).ok()?.components().next()?;
            let d = parent.join(first);
            // /media/<user> is a parent itself: the drive is the folder under it.
            (!mount_parents().contains(&d)).then(|| first.as_os_str().to_string_lossy().into_owned())
        })
    }
}

/// Folders whose children are drives (mount points) on this system.
fn mount_parents() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        return vec![PathBuf::from("/Volumes")];
    }
    if cfg!(windows) {
        return vec![];
    }
    let user = std::env::var("USER").unwrap_or_default();
    [format!("/media/{user}"), format!("/run/media/{user}"), "/media".into(), "/mnt".into()]
        .into_iter()
        .filter(|p| !p.ends_with('/'))
        .map(PathBuf::from)
        .collect()
}

/// Is `p` on a drive that isn't connected? Returns the drive's missing mount point
/// (`/Volumes/PhotoSSD`, `T:\`). A plain folder that doesn't exist yet (a new library on a
/// connected disk) isn't missing: it's created on import.
pub fn missing_drive(p: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let root = p.ancestors().last()?;
        return (root.as_os_str().len() >= 2 && !root.exists()).then(|| root.to_path_buf());
    }
    #[cfg(not(windows))]
    {
        missing_drive_in(p, &mount_parents())
    }
}

/// [`missing_drive`] with the mount-point folders given (tests).
pub fn missing_drive_in(p: &Path, parents: &[PathBuf]) -> Option<PathBuf> {
    parents.iter().find_map(|parent| {
        let first = p.strip_prefix(parent).ok()?.components().next()?;
        let d = parent.join(first);
        (!d.is_dir()).then_some(d)
    })
}

/// Which disk a path is on (Unix: its device; Windows: its drive letter), from its nearest
/// existing folder.
pub fn volume_key(p: &Path) -> Option<String> {
    let existing = p.ancestors().find(|x| x.exists())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(existing).ok().map(|m| format!("dev{}", m.dev()))
    }
    #[cfg(not(unix))]
    {
        existing.components().next().map(|c| c.as_os_str().to_string_lossy().to_ascii_uppercase())
    }
}

/// Best-effort "are these on the same drive?" (Windows: drive letter; Unix: device id).
fn same_volume(a: &Path, b: &Path) -> bool {
    let existing = |p: &Path| p.ancestors().find(|x| x.exists()).map(Path::to_path_buf);
    let (Some(a), Some(b)) = (existing(a), existing(b)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(&a), std::fs::metadata(&b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        a.components().next() == b.components().next()
    }
}

/// Free bytes on the drive holding `p` (or its nearest existing ancestor).
pub fn free_space(p: &Path) -> Option<u64> {
    p.ancestors().find(|x| x.exists()).and_then(|x| fs4::available_space(x).ok())
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    #[test]
    fn streamed_and_prefetched_copies_match_the_source() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("clip.bin");
        // 21 MB, not a multiple of the 8 MB read size.
        let data: Vec<u8> = (0..21_000_037u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let want = blake3::hash(&data).to_hex().to_string();
        let no = AtomicBool::new(false);
        assert_eq!(copy_hashed(&src, &d.path().join("a"), &no).unwrap(), want);
        assert_eq!(std::fs::read(d.path().join("a")).unwrap(), data);
        let pre = read_hashed(&src).unwrap();
        assert_eq!(pre.hash, want);
        let t = std::time::SystemTime::now();
        assert!(write_verified(&src, &d.path().join("b"), data.len() as u64, t, true, Some(pre), &no).unwrap());
        assert_eq!(std::fs::read(d.path().join("b")).unwrap(), data);
    }

    #[test]
    fn a_failed_copy_leaves_no_part_file() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        // A read error once the part file exists (a folder opens, then can't be read as a file).
        let no = AtomicBool::new(false);
        let unreadable = d.path().join("folder");
        std::fs::create_dir(&unreadable).unwrap();
        let t = std::time::SystemTime::now();
        assert!(write_verified(&unreadable, &out.join("a.ARW"), 10, t, true, None, &no).is_err());
        // A size mismatch.
        let src = d.path().join("src.ARW");
        std::fs::write(&src, b"twelve bytes").unwrap();
        assert!(write_verified(&src, &out.join("b.ARW"), 99, t, true, None, &no).is_err());
        let left: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    #[test]
    fn backup_space_counts_repairs() {
        let s = StreamSummary {
            backup: Some(PathBuf::from("B")),
            backup_free_bytes: Some(1 << 30),
            backup_bytes: 10 << 30, // nothing new, but 10 GB of missing mirrors to repair
            ..Default::default()
        };
        assert!(s.has_work());
        assert!(!s.fits());
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;
    use crate::config::Settings;
    use crate::testkit::Card;
    use std::io::ErrorKind as K;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn causes_by_error_kind() {
        assert_eq!(cause_of(K::StorageFull, Drive::Library, false), Cause::LibraryFull);
        assert_eq!(cause_of(K::QuotaExceeded, Drive::Library, false), Cause::LibraryFull);
        assert_eq!(cause_of(K::StorageFull, Drive::Backup, false), Cause::BackupFull);
        assert_eq!(cause_of(K::NotFound, Drive::Card, true), Cause::CardRemoved);
        assert_eq!(cause_of(K::Other, Drive::Card, true), Cause::CardRemoved, "a pulled card gives all sorts of kinds");
        assert_eq!(cause_of(K::NotFound, Drive::Library, true), Cause::LibraryRemoved);
        assert_eq!(cause_of(K::NotFound, Drive::Backup, true), Cause::BackupRemoved);
        // One file missing or unreadable while its drive is still there: that file only.
        assert_eq!(cause_of(K::NotFound, Drive::Card, false), Cause::Other);
        assert_eq!(cause_of(K::PermissionDenied, Drive::Library, false), Cause::Other);
        assert_eq!(cause_of(K::InvalidData, Drive::Card, false), Cause::Other);
        // Which end of a copy failed decides the drive.
        let full = || anyhow::Error::new(std::io::Error::from(K::StorageFull));
        let read = anyhow::Error::new(std::io::Error::from(K::NotFound)).context(End::Source).context("copying x");
        assert_eq!(classify(&full().context(End::Dest), Drive::Card, Drive::Library, |_| false), Cause::LibraryFull);
        assert_eq!(classify(&full().context(End::Dest), Drive::Library, Drive::Backup, |_| false), Cause::BackupFull);
        assert_eq!(classify(&read, Drive::Card, Drive::Library, |d| d == Drive::Card), Cause::CardRemoved);
        // The card is still there: this file couldn't be read (J2-13), not a drive-wide stop.
        assert_eq!(classify(&read, Drive::Card, Drive::Library, |d| d == Drive::Library), Cause::CardRead);
        assert!(!Cause::CardRead.drive_wide() && !Cause::Mismatch.drive_wide());
        let bad = anyhow::Error::new(Mismatch("checksum mismatch".into())).context("copying x");
        assert_eq!(classify(&bad, Drive::Card, Drive::Library, |_| false), Cause::Mismatch);
        assert!(Cause::CardRead.sentence("card").starts_with("Couldn't read this file from the card. It may be damaged."));
        assert!(Cause::Mismatch.sentence("photos drive (T7)").starts_with("The copy on the photos drive (T7) didn't match"));
    }

    #[test]
    fn stops_after_repeated_errors_of_one_cause() {
        let mut s = Streak::default();
        assert!(!s.failed(Cause::LibraryFull));
        assert!(!s.failed(Cause::LibraryFull));
        assert!(s.failed(Cause::LibraryFull), "the third in a row");
        let mut s = Streak::default();
        assert!(!s.failed(Cause::LibraryFull));
        s.landed(); // a smaller file fitted: not full for everything
        assert!(!s.failed(Cause::LibraryFull));
        assert!(!s.failed(Cause::BackupFull), "another cause starts over");
        assert!(s.failed(Cause::CardRemoved), "a removed card stops at once");
        let mut s = Streak::default();
        assert!((0..100).all(|_| !s.failed(Cause::Other)), "per-file errors never stop the import");
        assert_eq!(
            Stopped { cause: Cause::CardRemoved, drive: "card".into(), done: 412, total: 2000 }.sentence(),
            "The card was removed after 412 of 2,000 files. Insert it again to copy the rest."
        );
        assert!(
            Stopped { cause: Cause::LibraryFull, drive: "photos drive".into(), done: 3, total: 9 }
                .sentence()
                .starts_with("The photos drive is full")
        );
    }

    fn settings(photos: &Path, backup: Option<&Path>) -> Settings {
        let mut s = Settings::default();
        s.photos.dest = Some(photos.to_path_buf());
        s.photos.backup = backup.map(Path::to_path_buf);
        s.videos.enabled = false;
        s
    }

    fn card(root: &Path, n: usize) -> Card {
        let c = Card::new(root);
        for i in 0..n {
            c.shot(&format!("DSC{:05}", i + 1), &format!("2026:11:08 12:{:02}:{:02}", i / 60, i % 60), false, &format!("p{i}"));
        }
        c
    }

    /// Files under `root` (not the library's own folder), and any hidden part files anywhere.
    fn files(root: &Path) -> (usize, Vec<PathBuf>) {
        let all: Vec<PathBuf> =
            walkdir::WalkDir::new(root).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
        let parts = all.iter().filter(|p| p.to_string_lossy().contains("shotseer-part")).cloned().collect();
        (all.iter().filter(|p| !p.components().any(|c| c.as_os_str() == ".shotseer")).count(), parts)
    }

    /// The verdict after an import (a card of photos only, backed up or not).
    fn after(out: &Outcome, backed_up: bool) -> crate::browse::Verdict {
        crate::browse::verdict(&crate::browse::Facts {
            skipped: &out.skipped,
            pending: &out.untried,
            failures: &out.failures,
            after: Some(true),
            leftovers: &[],
            found: 1,
            streams: vec![(Stream::Photos, backed_up)],
            left_out: &[],
        })
    }

    fn in_ledger(card: &Path, s: &Settings) -> usize {
        let p = build(card, &PlanOptions::from_settings(s)).unwrap();
        p.skipped.iter().filter(|(_, k)| *k == Skip::AlreadyImported).count()
    }

    /// A hook for `Progress::landed` that runs `f` once, when the `n`th file lands.
    fn on_nth(n: usize, f: impl Fn() + Send + Sync + 'static) -> Option<Landed> {
        let seen = AtomicUsize::new(0);
        Some(Box::new(move |_| {
            if seen.fetch_add(1, Ordering::SeqCst) + 1 == n {
                f()
            }
        }))
    }

    #[test]
    fn card_removed_mid_import_stops_cleanly_with_the_right_counts() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("card");
        let c = card(&root, 20);
        let photos = t.path().join("Photos");
        let s = settings(&photos, None);
        let plan = build(&c.root, &PlanOptions::from_settings(&s)).unwrap();
        assert_eq!(plan.copies.len(), 20);
        // The card is pulled once two files have landed.
        let (from, to) = (root.clone(), t.path().join("pulled"));
        let progress = Progress { landed: on_nth(2, move || std::fs::rename(&from, &to).unwrap()), ..Default::default() };
        let out = execute(plan, &progress);
        let stopped = out.stopped.clone().expect("stopped by itself");
        assert_eq!(stopped.cause, Cause::CardRemoved);
        assert_eq!((stopped.done, stopped.total), (out.copied, 20));
        // Files read ahead before the pull still land; the first one that can't be read stops it.
        assert!((2..20).contains(&out.copied), "copied {}", out.copied);
        assert_eq!(out.failures.len(), 1, "one error, not one per file left: {:?}", out.errors);
        assert_eq!((out.failures[0].stage, out.failures[0].cause), (Stage::NotCopied, Cause::CardRemoved));
        assert_eq!(out.untried.len(), 20 - out.copied - 1);
        assert!(!out.cancelled);
        // What landed is whole and in the ledger; nothing half-written anywhere.
        let (n, parts) = files(&photos);
        assert_eq!(n, out.copied);
        assert!(parts.is_empty(), "{parts:?}");
        std::fs::rename(t.path().join("pulled"), &root).unwrap(); // reinserted
        assert_eq!(in_ledger(&root, &s), out.copied);
        // The verdict says what's left on the card.
        let v = after(&out, true);
        assert!(!v.safe);
        assert_eq!(v.text, format!("Not safe to format: 1 photo failed to copy, {} photos not copied.", 20 - out.copied - 1));
    }

    #[test]
    fn backup_drive_unplugged_stops_and_is_never_recreated() {
        let t = tempfile::tempdir().unwrap();
        let c = card(&t.path().join("card"), 10);
        let (photos, backup) = (t.path().join("Photos"), t.path().join("Backup"));
        std::fs::create_dir(&backup).unwrap();
        let s = settings(&photos, Some(&backup));
        let plan = build(&c.root, &PlanOptions::from_settings(&s)).unwrap();
        let (from, to) = (backup.clone(), t.path().join("unplugged"));
        let progress = Progress { landed: on_nth(3, move || std::fs::rename(&from, &to).unwrap()), ..Default::default() };
        let out = execute(plan, &progress);
        assert_eq!(out.stopped.as_ref().map(|s| (s.cause, s.done, s.total)), Some((Cause::BackupRemoved, 4, 10)));
        // The fourth file reached the library; its backup didn't.
        assert_eq!((out.copied, out.backed_up), (4, 3));
        assert_eq!(out.failures.iter().map(|f| (f.stage, f.cause)).collect::<Vec<_>>(), vec![(Stage::BackupFailed, Cause::BackupRemoved)]);
        assert!(!backup.exists(), "the backup folder isn't made again on the system disk");
        let v = after(&out, true);
        assert_eq!(v.text, "Not safe to format: 6 photos not copied, 1 photo not backed up.");
    }

    #[test]
    fn quitting_mid_import_finishes_the_current_file_and_leaves_no_part_file() {
        let t = tempfile::tempdir().unwrap();
        let c = card(&t.path().join("card"), 12);
        let photos = t.path().join("Photos");
        let s = settings(&photos, None);
        let plan = build(&c.root, &PlanOptions::from_settings(&s)).unwrap();
        // The quit arrives while the first file is being finished: the hook holds that file's
        // end until the quit has asked the import to stop.
        let (asked_tx, asked_rx) = std::sync::mpsc::channel::<()>();
        let asked_tx = Mutex::new(asked_tx);
        let progress = Arc::new_cyclic(|me: &std::sync::Weak<Progress>| {
            let me = me.clone();
            Progress {
                landed: on_nth(1, move || {
                    let _ = asked_tx.lock().unwrap().send(());
                    let p = me.upgrade().unwrap();
                    while !p.cancel.load(Ordering::SeqCst) {
                        std::thread::yield_now();
                    }
                }),
                ..Default::default()
            }
        });
        let p2 = progress.clone();
        let worker = std::thread::spawn(move || execute(plan, &p2));
        asked_rx.recv().unwrap();
        let done = progress.stop_for_exit(std::time::Duration::from_secs(30), std::time::Duration::from_secs(60), || worker.is_finished());
        assert!(done, "the import ended before the app does");
        let out = worker.join().unwrap();
        assert!(out.cancelled && out.stopped.is_none());
        assert_eq!((out.copied, out.untried.len(), out.failures.len()), (1, 11, 0));
        assert!(!progress.abort.load(Ordering::SeqCst), "the file finished within the grace time: nothing abandoned");
        let (n, parts) = files(&photos);
        assert_eq!((n, parts), (1, vec![]));
        assert_eq!(in_ledger(&c.root, &s), 1);
    }

    #[test]
    fn quitting_abandons_a_long_file_cleanly() {
        let t = tempfile::tempdir().unwrap();
        let c = card(&t.path().join("card"), 6);
        let photos = t.path().join("Photos");
        let s = settings(&photos, None);
        let plan = build(&c.root, &PlanOptions::from_settings(&s)).unwrap();
        // Past the grace time the quit abandons the copy in progress (here: the next one).
        let progress = Arc::new_cyclic(|me: &std::sync::Weak<Progress>| {
            let me = me.clone();
            Progress { landed: on_nth(2, move || me.upgrade().unwrap().abort.store(true, Ordering::SeqCst)), ..Default::default() }
        });
        let out = execute(plan, &progress);
        assert!(out.cancelled);
        assert_eq!((out.copied, out.untried.len(), out.failures.len()), (2, 4, 0));
        assert_eq!(files(&photos), (2, vec![]));
        // Mid-file (a streamed clip): the part file goes, the target never appears.
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("C0001.MP4");
        std::fs::write(&src, vec![7u8; 9 << 20]).unwrap();
        let target = d.path().join("out").join("C0001.MP4");
        let abort = AtomicBool::new(true);
        let e = write_verified(&src, &target, 9 << 20, std::time::SystemTime::now(), true, None, &abort).unwrap_err();
        assert!(e.downcast_ref::<Aborted>().is_some(), "{e:#}");
        assert_eq!(std::fs::read_dir(d.path().join("out")).unwrap().count(), 0);
        let e = copy_hashed(&src, &d.path().join("part"), &abort).unwrap_err();
        assert!(e.downcast_ref::<Aborted>().is_some(), "{e:#}");
        // And stop_for_exit raises the abort only after the grace time.
        let p = Progress::default();
        assert!(!p.stop_for_exit(std::time::Duration::from_millis(50), std::time::Duration::from_millis(200), || false));
        assert!(p.cancel.load(Ordering::SeqCst) && p.abort.load(Ordering::SeqCst));
        let p = Progress::default();
        assert!(p.stop_for_exit(std::time::Duration::from_secs(5), std::time::Duration::from_secs(10), || true));
        assert!(!p.abort.load(Ordering::SeqCst));
    }

    // ---------- stream SAFE-CARD: drive checks before importing (J2-08, J2-09) ----------

    #[test]
    fn photos_and_clips_on_one_disk_share_its_space() {
        let t = tempfile::tempdir().unwrap();
        let c = card(&t.path().join("card"), 3);
        c.clip("C0001", "2026-11-08T13:00:00+10:00", "v");
        let mut s = settings(&t.path().join("Photos"), None);
        s.videos.enabled = true;
        s.videos.dest = Some(t.path().join("Videos"));
        let mut p = build(&c.root, &PlanOptions::from_settings(&s)).unwrap();
        let (ph, vi) = (p.summary[&Stream::Photos].new_bytes, p.summary[&Stream::Videos].new_bytes);
        assert!(ph > 0 && vi > 0);
        assert_eq!(p.summary[&Stream::Photos].dest_volume, p.summary[&Stream::Videos].dest_volume, "one disk");
        // Room for either on its own, not for both: each stream "fits", the disk doesn't.
        let free = SPACE_MARGIN + ph.max(vi) + 1;
        for sum in p.summary.values_mut() {
            sum.free_bytes = Some(free);
        }
        assert!(p.summary.values().all(StreamSummary::fits), "each stream alone fits");
        assert!(!p.fits(), "both together don't");
        let short = p.shortfalls();
        assert_eq!(short.len(), 1);
        // Windows adds the drive's letter: "photos drive and videos drive (C:)".
        let letter = drive_name(t.path()).map(|d| format!(" ({d})")).unwrap_or_default();
        assert_eq!(short[0].drive, format!("photos drive and videos drive{letter}"));
        assert_eq!(p.preflight().unwrap_err(), short[0].sentence());
        assert!(
            short[0].sentence().starts_with(&format!("Not enough space on the photos drive and videos drive{letter}: this import needs "))
        );
        // A backup on the same disk counts too.
        let mut s = settings(&t.path().join("Photos"), Some(&t.path().join("Backup")));
        s.videos.enabled = false;
        let mut p = build(&c.root, &PlanOptions::from_settings(&s)).unwrap();
        let sum = p.summary.get_mut(&Stream::Photos).unwrap();
        sum.free_bytes = Some(SPACE_MARGIN + sum.new_bytes + 1);
        sum.backup_free_bytes = sum.free_bytes;
        assert!(sum.fits());
        assert!(!p.fits(), "photos and their backup on one disk need twice the room");
        assert_eq!(p.shortfalls()[0].drive, format!("photos drive and backup drive{letter}"));
    }

    #[test]
    fn an_unplugged_drive_is_never_the_system_disk() {
        let t = tempfile::tempdir().unwrap();
        let volumes = t.path().join("Volumes");
        std::fs::create_dir_all(volumes.join("Card")).unwrap();
        let parents = [volumes.clone()];
        // The library drive isn't connected: its mount point is missing.
        let dest = volumes.join("PhotoSSD").join("Photos");
        assert_eq!(missing_drive_in(&dest, &parents), Some(volumes.join("PhotoSSD")));
        // A new library folder on a connected drive, and a folder off the mount points, aren't missing.
        assert_eq!(missing_drive_in(&volumes.join("Card").join("Photos"), &parents), None);
        assert_eq!(missing_drive_in(&t.path().join("Photos"), &parents), None);
        // A plan to a missing drive refuses to start, naming the drive, and says nothing about free space.
        let c = card(&t.path().join("card"), 2);
        let s = settings(&t.path().join("Photos"), None);
        let mut p = build(&c.root, &PlanOptions::from_settings(&s)).unwrap();
        assert_eq!(p.preflight(), Ok(()));
        let sum = p.summary.get_mut(&Stream::Photos).unwrap();
        sum.dest_missing = Some(volumes.join("PhotoSSD"));
        assert_eq!(
            p.preflight().unwrap_err(),
            format!(
                "Your photos drive{} isn't connected ({}). Connect it to see what's new on the card and to import.",
                drive_name(&volumes).map(|d| format!(" ({d})")).unwrap_or_default(),
                volumes.join("PhotoSSD").display()
            )
        );
        // The system's own mount points: a missing /Volumes/X or drive letter.
        #[cfg(target_os = "macos")]
        assert_eq!(
            missing_drive(Path::new("/Volumes/shotseer-no-such-drive/Photos")),
            Some(PathBuf::from("/Volumes/shotseer-no-such-drive"))
        );
        #[cfg(target_os = "macos")]
        assert_eq!(drive_words(Stream::Videos, Drive::Library, Path::new("/Volumes/T7/Videos")), "videos drive (T7)");
    }

    #[test]
    fn a_full_drive_is_named_by_what_filled_it() {
        // The clips drive filling up says so (it used to say "photos drive" whatever filled).
        let videos = if cfg!(windows) { PathBuf::from(r"T:\Videos") } else { PathBuf::from("/Volumes/T7/Videos") };
        let words = drive_words(Stream::Videos, Drive::Library, &videos);
        if cfg!(any(windows, target_os = "macos")) {
            assert_eq!(words, if cfg!(windows) { "videos drive (T:)" } else { "videos drive (T7)" });
        } else {
            assert_eq!(words, "videos drive");
        }
        let stop = Stopped { cause: Cause::LibraryFull, drive: words.clone(), done: 3, total: 9 };
        assert!(stop.sentence().starts_with(&format!("The {words} is full: 3 of 9 files copied.")), "{}", stop.sentence());
        assert_eq!(
            Cause::BackupRemoved.sentence("backup drive (B)"),
            "The backup drive (B) was disconnected. Connect it again, then import again."
        );
    }
}
