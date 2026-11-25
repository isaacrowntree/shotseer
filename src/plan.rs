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
            (p.enabled && p.dest.is_some()).then(|| StreamOptions {
                dest: p.dest.clone().unwrap(),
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
}

/// Live progress, shared with a UI thread.
#[derive(Default)]
pub struct Progress {
    pub files_done: AtomicU64,
    pub files_total: AtomicU64,
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
    pub current: Mutex<String>,
    pub cancel: AtomicBool,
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
            // A move within the same drive is a rename and needs no space.
            let same_drive_move = opts.mode == Mode::Move && same_volume(source, &so.dest);
            if !same_drive_move {
                sum.free_bytes = free_space(&so.dest);
            }
            if let Some(b) = &so.backup {
                sum.backup = Some(b.clone());
                sum.backup_free_bytes = free_space(b);
            }
        }
    }
    for i in &items {
        summary.get_mut(&Stream::of(i.kind)).unwrap().found += 1;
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
        let lib = libs.get_mut(&stream).unwrap();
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
        // Reorganising (move): a ledger entry whose file is no longer where it went (an undone merge,
        // a file moved back out by hand) doesn't count; that file isn't in the library any more.
        let gone = opts.mode == Mode::Move && lib.ledger_path(&key).is_some_and(|p| !p.exists());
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
        let so = opts.stream(stream).unwrap();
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
                let stem = p.file_stem().unwrap().to_string_lossy();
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
        summary.get_mut(&c.stream).unwrap().backup_bytes += c.item.size;
    }
    for c in copies.iter().filter(|c| !c.backup_only) {
        let sum = summary.get_mut(&c.stream).unwrap();
        if c.backup.is_some() {
            sum.backup_bytes += c.item.size;
        }
        sum.new_files += 1;
        sum.new_bytes += c.item.size;
        let rel = c.target.parent().unwrap().strip_prefix(&libs[&c.stream].root).unwrap_or(c.target.parent().unwrap());
        let r = rel.to_string_lossy().replace('\\', "/");
        if !sum.days.contains(&r) {
            sum.days.push(r);
        }
    }
    for (i, _) in &skipped {
        summary.get_mut(&Stream::of(i.kind)).unwrap().skipped += 1;
    }
    for l in libs.values_mut() {
        l.save_hash_cache()?;
    }
    copies.extend(backup_repairs);
    Ok(Plan { source: source.to_path_buf(), mode: opts.mode, verify: opts.verify, copies, skipped, summary, libs, move_log: None })
}

pub struct Outcome {
    pub copied: usize,
    pub bytes: u64,
    /// Copies (and backups) re-read and checksum-matched.
    pub verified: usize,
    pub backed_up: usize,
    pub errors: Vec<(PathBuf, String)>,
    pub cancelled: bool,
    /// Every file that landed: (from, to). Used for Lightroom relinking and undo logs.
    pub moves: Vec<(PathBuf, PathBuf)>,
}

/// Carry out a plan. Files are written to a hidden temp name, size-checked,
/// timestamped, then renamed into place — a crash never leaves a half file
/// under the real name, and re-running simply resumes.
pub fn execute(mut plan: Plan, progress: &Progress) -> Outcome {
    progress.files_total.store(plan.copies.len() as u64, Ordering::Relaxed);
    progress.bytes_total.store(plan.copies.iter().map(|c| c.item.size).sum(), Ordering::Relaxed);
    let mut out = Outcome { copied: 0, bytes: 0, verified: 0, backed_up: 0, errors: vec![], cancelled: false, moves: vec![] };
    let verify = plan.verify;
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
    for c in &plan.copies {
        if progress.cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            break;
        }
        let pre = rx.recv().ok().flatten();
        *progress.current.lock().unwrap() = c.item.name.clone();
        if c.backup_only {
            // Repair a missing backup from the library copy.
            if let Some(b) = &c.backup {
                match backup_copy(&c.target, b, c.item.size, verify) {
                    Ok(v) => {
                        out.backed_up += 1;
                        out.verified += v as usize;
                    }
                    Err(e) => out.errors.push((b.clone(), format!("backup: {e:#}"))),
                }
            }
            progress.files_done.fetch_add(1, Ordering::Relaxed);
            progress.bytes_done.fetch_add(c.item.size, Ordering::Relaxed);
            continue;
        }
        let lib = plan.libs.get_mut(&c.stream).unwrap();
        let log = plan.move_log.clone();
        match transfer(&c.item, &c.target, plan.mode, verify, pre).and_then(|v| {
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
                if let Some(b) = &c.backup {
                    *progress.current.lock().unwrap() = format!("{} (backup)", c.item.name);
                    match backup_copy(&c.target, b, c.item.size, verify) {
                        Ok(v) => {
                            out.backed_up += 1;
                            out.verified += v as usize;
                        }
                        Err(e) => out.errors.push((b.clone(), format!("backup: {e:#}"))),
                    }
                }
                if c.item.kind == Kind::Video
                    && let Some(th) = crate::preview::sony_clip_thumbnail(&c.item.path)
                {
                    let dst = Library::thumb_path(&lib.root, &c.target);
                    let _ = std::fs::create_dir_all(dst.parent().unwrap());
                    let _ = std::fs::copy(th, dst);
                }
                out.copied += 1;
                out.bytes += c.item.size;
            }
            Err(e) => out.errors.push((c.item.path.clone(), format!("{e:#}"))),
        }
        progress.files_done.fetch_add(1, Ordering::Relaxed);
        progress.bytes_done.fetch_add(c.item.size, Ordering::Relaxed);
    }
    drop(rx);
    let _ = reader.join();
    for l in plan.libs.values_mut() {
        let _ = l.save_hash_cache();
    }
    out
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
fn copy_hashed(src: &Path, dst: &Path) -> Result<String> {
    use std::io::{Read, Write};
    let mut r = std::fs::File::open(src).with_context(|| format!("opening {}", src.display()))?;
    let mut w = std::fs::File::create(dst)?;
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
                let chunk = chunk?;
                if chunk.is_empty() {
                    break;
                }
                h.update(&chunk);
                w.write_all(&chunk)?;
            }
            Ok(())
        })();
        // A full or unplugged destination: stop the reader before the scope waits for it.
        drop(rx);
        written
    })?;
    w.sync_all()?;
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
) -> Result<bool> {
    let dir = target.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.siftshot-part", target.file_name().unwrap().to_string_lossy()));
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
    let hash = match pre {
        Some(p) => {
            let mut f = std::fs::File::create(&tmp)?;
            std::io::Write::write_all(&mut f, &p.bytes)?;
            f.sync_all()?;
            p.hash
        }
        None => copy_hashed(src, &tmp)?,
    };
    let got = std::fs::metadata(&tmp)?.len();
    if got != size {
        bail!("size mismatch after copy ({got} != {size})");
    }
    if verify && crate::library::hash_file(&tmp)? != hash {
        bail!("checksum mismatch after copy: the file on disk differs from the card");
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
fn backup_copy(primary: &Path, backup: &Path, size: u64, verify: bool) -> Result<bool> {
    if let Ok(md) = std::fs::metadata(backup) {
        // Same size isn't enough (uncompressed RAWs are all one size): same content, or refuse.
        if md.len() == size && crate::library::hash_file(backup)? == crate::library::hash_file(primary)? {
            return Ok(false); // already mirrored
        }
        bail!("{} already exists with different content", backup.display());
    }
    let mtime = std::fs::metadata(primary)?.modified()?;
    write_verified(primary, backup, size, mtime, verify, None)
}

use crate::segments::folder_safe;

fn transfer(item: &Item, target: &Path, mode: Mode, verify: bool, pre: Option<Prefetched>) -> Result<bool> {
    let dir = target.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    if target.exists() {
        bail!("{} already exists (refusing to overwrite)", target.display());
    }
    if mode == Mode::Move && std::fs::rename(&item.path, target).is_ok() {
        return Ok(false);
    }
    let verified = write_verified(&item.path, target, item.size, item.mtime, verify, pre)
        .with_context(|| format!("copying {}", item.path.display()))?;
    if mode == Mode::Move {
        std::fs::remove_file(&item.path)?;
    }
    Ok(verified)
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
        self.summary.values().all(|s| !s.has_work() || s.fits())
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
        assert_eq!(copy_hashed(&src, &d.path().join("a")).unwrap(), want);
        assert_eq!(std::fs::read(d.path().join("a")).unwrap(), data);
        let pre = read_hashed(&src).unwrap();
        assert_eq!(pre.hash, want);
        let t = std::time::SystemTime::now();
        assert!(write_verified(&src, &d.path().join("b"), data.len() as u64, t, true, Some(pre)).unwrap());
        assert_eq!(std::fs::read(d.path().join("b")).unwrap(), data);
    }

    #[test]
    fn a_failed_copy_leaves_no_part_file() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        // A read error once the part file exists (a folder opens, then can't be read as a file).
        let unreadable = d.path().join("folder");
        std::fs::create_dir(&unreadable).unwrap();
        let t = std::time::SystemTime::now();
        assert!(write_verified(&unreadable, &out.join("a.ARW"), 10, t, true, None).is_err());
        // A size mismatch.
        let src = d.path().join("src.ARW");
        std::fs::write(&src, b"twelve bytes").unwrap();
        assert!(write_verified(&src, &out.join("b.ARW"), 99, t, true, None).is_err());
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
