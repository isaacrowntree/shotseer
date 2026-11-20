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
}

#[derive(Debug, Clone)]
pub struct PlanOptions {
    /// `None` = this stream is switched off (or has no destination yet).
    pub photos: Option<StreamOptions>,
    pub videos: Option<StreamOptions>,
    pub day_starts_at_hour: u32,
    pub mode: Mode,
}

impl PlanOptions {
    pub fn from_settings(s: &Settings) -> Self {
        let conv = |p: &Preset| {
            (p.enabled && p.dest.is_some()).then(|| StreamOptions {
                dest: p.dest.clone().unwrap(),
                layout: p.layout.clone(),
                keep_companions: p.keep_companions,
            })
        };
        PlanOptions {
            photos: conv(&s.photos),
            videos: conv(&s.videos),
            day_starts_at_hour: s.day_starts_at_hour,
            mode: Mode::Copy,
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
}

#[derive(Debug, Clone)]
pub struct Copy {
    pub item: Item,
    pub stream: Stream,
    pub target: PathBuf,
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
    /// Day folders that will receive files (relative to dest).
    pub days: Vec<String>,
}

impl StreamSummary {
    pub fn fits(&self) -> bool {
        self.free_bytes.is_none_or(|f| f > self.new_bytes + 512 * 1024 * 1024)
    }
}

pub struct Plan {
    pub source: PathBuf,
    pub mode: Mode,
    pub copies: Vec<Copy>,
    pub skipped: Vec<(Item, Skip)>,
    pub summary: BTreeMap<Stream, StreamSummary>,
    libs: HashMap<Stream, Library>,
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

    // Which groups have a RAW / a video, to decide what counts as a companion.
    let groups_with_primary: HashSet<&str> = items
        .iter()
        .filter(|i| matches!(i.kind, Kind::Raw | Kind::Video))
        .map(|i| i.group.as_str())
        .collect();

    let mut keep: Vec<(Item, Stream)> = Vec::new();
    let mut skipped = Vec::new();
    for item in items.iter().cloned() {
        let stream = Stream::of(item.kind);
        let Some(so) = opts.stream(stream) else {
            skipped.push((item, Skip::StreamOff));
            continue;
        };
        let companion = matches!(item.kind, Kind::Jpeg | Kind::Sidecar) && groups_with_primary.contains(item.group.as_str());
        if companion && !so.keep_companions {
            skipped.push((item, Skip::CompanionOff));
            continue;
        }
        let lib = libs.get_mut(&stream).unwrap();
        if lib.in_ledger(&item.ledger_key()) {
            skipped.push((item, Skip::AlreadyImported));
            continue;
        }
        if let Some(dup) = lib.find_duplicate(&item.path, item.size)? {
            skipped.push((item, Skip::Duplicate(dup)));
            continue;
        }
        keep.push((item, stream));
    }

    // Assign targets group by group so a RAW and its JPEG share a name suffix.
    let mut by_group: BTreeMap<(Stream, String), Vec<Item>> = BTreeMap::new();
    for (item, s) in keep {
        by_group.entry((s, item.group.clone())).or_default().push(item);
    }
    let mut planned: HashSet<String> = HashSet::new();
    let mut day_dirs: HashMap<(Stream, PathBuf), PathBuf> = HashMap::new();
    let mut copies = Vec::new();
    for ((stream, _), group) in by_group {
        let so = opts.stream(stream).unwrap();
        let lib = &libs[&stream];
        let day = group[0].taken - Duration::hours(opts.day_starts_at_hour as i64);
        let rel = render_layout(&so.layout, day);
        let dir = day_dirs.entry((stream, rel.clone())).or_insert_with(|| lib.day_dir(&rel)).clone();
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
        let taken = |p: &Path| lib.exists(p) || p.exists() || planned.contains(&crate::library::key_path(p));
        let n = (0..10_000)
            .find(|&n| group.iter().all(|i| !taken(&dir.join(name_for(i, n)))))
            .context("could not find a free file name")?;
        for item in group {
            let target = dir.join(name_for(&item, n));
            planned.insert(crate::library::key_path(&target));
            copies.push(Copy { item, stream, target });
        }
    }
    copies.sort_by(|a, b| a.item.taken.cmp(&b.item.taken).then(a.item.name.cmp(&b.item.name)));

    for c in &copies {
        let sum = summary.get_mut(&c.stream).unwrap();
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
    Ok(Plan { source: source.to_path_buf(), mode: opts.mode, copies, skipped, summary, libs })
}

pub struct Outcome {
    pub copied: usize,
    pub bytes: u64,
    pub errors: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

/// Carry out a plan. Files are written to a hidden temp name, size-checked,
/// timestamped, then renamed into place — a crash never leaves a half file
/// under the real name, and re-running simply resumes.
pub fn execute(mut plan: Plan, progress: &Progress) -> Outcome {
    progress.files_total.store(plan.copies.len() as u64, Ordering::Relaxed);
    progress.bytes_total.store(plan.copies.iter().map(|c| c.item.size).sum(), Ordering::Relaxed);
    let mut out = Outcome { copied: 0, bytes: 0, errors: vec![], cancelled: false };
    for c in &plan.copies {
        if progress.cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            break;
        }
        *progress.current.lock().unwrap() = c.item.name.clone();
        let lib = plan.libs.get_mut(&c.stream).unwrap();
        match transfer(&c.item, &c.target, plan.mode).and_then(|_| lib.record(&c.item.ledger_key(), &c.target, c.item.size)) {
            Ok(()) => {
                if c.item.kind == Kind::Video {
                    if let Some(th) = crate::preview::sony_clip_thumbnail(&c.item.path) {
                        let dst = Library::thumb_path(&lib.root, &c.target);
                        let _ = std::fs::create_dir_all(dst.parent().unwrap());
                        let _ = std::fs::copy(th, dst);
                    }
                }
                out.copied += 1;
                out.bytes += c.item.size;
            }
            Err(e) => out.errors.push((c.item.path.clone(), format!("{e:#}"))),
        }
        progress.files_done.fetch_add(1, Ordering::Relaxed);
        progress.bytes_done.fetch_add(c.item.size, Ordering::Relaxed);
    }
    for l in plan.libs.values_mut() {
        let _ = l.save_hash_cache();
    }
    out
}

fn transfer(item: &Item, target: &Path, mode: Mode) -> Result<()> {
    let dir = target.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    if target.exists() {
        bail!("{} already exists (refusing to overwrite)", target.display());
    }
    if mode == Mode::Move && std::fs::rename(&item.path, target).is_ok() {
        return Ok(());
    }
    let tmp = dir.join(format!(".{}.siftshot-part", target.file_name().unwrap().to_string_lossy()));
    std::fs::copy(&item.path, &tmp).with_context(|| format!("copying {}", item.path.display()))?;
    let got = std::fs::metadata(&tmp)?.len();
    if got != item.size {
        let _ = std::fs::remove_file(&tmp);
        bail!("size mismatch after copy ({got} != {})", item.size);
    }
    std::fs::File::options()
        .write(true)
        .open(&tmp)?
        .set_times(std::fs::FileTimes::new().set_modified(item.mtime))?;
    std::fs::rename(&tmp, target)?;
    if mode == Mode::Move {
        std::fs::remove_file(&item.path)?;
    }
    Ok(())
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
                    s += &format!(
                        "{}: {} new ({}) of {} → {}\n",
                        stream.label(),
                        sum.new_files,
                        human_bytes(sum.new_bytes),
                        sum.found,
                        d
                    );
                    if !sum.days.is_empty() {
                        let shown: Vec<_> = sum.days.iter().take(6).cloned().collect();
                        let more = if sum.days.len() > 6 { format!(" +{} more", sum.days.len() - 6) } else { String::new() };
                        s += &format!("    into {}{more}\n", shown.join(", "));
                    }
                    if !sum.fits() {
                        s += &format!(
                            "    ⚠ NOT ENOUGH SPACE: needs {}, {} free\n",
                            human_bytes(sum.new_bytes),
                            human_bytes(sum.free_bytes.unwrap_or(0))
                        );
                    }
                }
            }
        }
        s
    }

    pub fn fits(&self) -> bool {
        self.summary.values().all(|s| s.new_files == 0 || s.fits())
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
