//! Thumbnails for the app's `thumb://` protocol, without the app (so benches and tests can drive it):
//!
//! - [`Queue`]: what to render next. Three lanes (the loupe's current frame, its prefetch, the grid), each
//!   newest-first and bounded: a request pushed out of a full lane (or cancelled because its day was left) is
//!   handed back for the caller to answer "cancelled", so a grid scrolled through or a day left never holds up
//!   what is on screen now, and a loupe request never waits behind the grid.
//! - [`Thumbs`]: the caches. On disk, content-keyed (file size + its first and last 64 KB, so a renamed or
//!   imported file keeps its thumbnails), at a fixed ladder of sizes ([`RUNGS`]), bounded by a user cap with
//!   least-recently-used eviction. In memory, the loupe's sizes within a byte budget. A RAW's embedded JPEG
//!   that already fits a rung (or the full size for 100% zoom) is served as it is, its orientation written
//!   into a small EXIF block for the WebView to apply: no decode, no re-encode.
use crate::media::{Kind, classify};
use crate::preview::{self, Preview};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

// ---------------------------------------------------------------- queue

/// Who is waiting for a thumbnail, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    /// The loupe's frame (and its 100% zoom): someone is looking at the spot it goes.
    View = 0,
    /// The loupe's neighbours, fetched ahead.
    Prefetch = 1,
    /// Grid tiles, filmstrip, covers.
    Grid = 2,
    /// Tiles drawn again with their edit (`e=`): after every plain tile, so the grid's first paint
    /// never waits for a render; each tile shows the camera's picture until its edited one is ready.
    Edited = 3,
}

impl Class {
    /// From the URL's `p=` (`view`, `pre`, `grid`, `edit`), else by size: above 1280 px is a loupe picture.
    /// 1280 itself is a grid rung (large tiles, every tile on a Retina screen): read as the loupe's, a
    /// screenful of tiles overflowed its 4 places and all but four were cancelled.
    pub fn from_request(p: Option<&str>, w: u32) -> Class {
        match p {
            Some("view") => Class::View,
            Some("pre") => Class::Prefetch,
            Some("grid") => Class::Grid,
            Some("edit") => Class::Edited,
            _ if w > 1280 => Class::View,
            _ => Class::Grid,
        }
    }
}

/// How many requests wait per lane before the oldest is dropped: the loupe needs only its newest few
/// (holding → outruns any decoder); the grid keeps a few screens of tiles.
pub const LANE_CAPS: [usize; 4] = [4, 4, 384, 384];

struct Lanes<T> {
    lanes: [VecDeque<(PathBuf, T)>; 4],
    caps: [usize; 4],
}

/// A bounded, newest-first priority queue (see the module docs). Workers block in [`Queue::pop`].
pub struct Queue<T> {
    st: Mutex<Lanes<T>>,
    cv: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl<T> Queue<T> {
    pub fn new(caps: [usize; 4]) -> Self {
        Queue { st: Mutex::new(Lanes { lanes: Default::default(), caps: caps.map(|c| c.max(1)) }), cv: Condvar::new() }
    }

    /// Queue `job` for `path`; gives back whatever it pushed out of a full lane (the oldest there).
    pub fn push(&self, class: Class, path: PathBuf, job: T) -> Vec<T> {
        let mut st = lock(&self.st);
        let cap = st.caps[class as usize];
        let lane = &mut st.lanes[class as usize];
        lane.push_back((path, job));
        let mut out = vec![];
        while lane.len() > cap {
            out.extend(lane.pop_front().map(|(_, j)| j));
        }
        drop(st);
        // Every worker: one kept for the loupe mustn't swallow the wake-up for a grid job.
        self.cv.notify_all();
        out
    }

    /// The most urgent job: the highest class, newest first. None when empty.
    pub fn try_pop(&self) -> Option<(Class, T)> {
        Self::take(&mut lock(&self.st), Class::Edited)
    }

    fn take(st: &mut Lanes<T>, upto: Class) -> Option<(Class, T)> {
        [Class::View, Class::Prefetch, Class::Grid, Class::Edited]
            .into_iter()
            .filter(|&c| c <= upto)
            .find_map(|c| st.lanes[c as usize].pop_back().map(|(_, j)| (c, j)))
    }

    /// Like [`Queue::try_pop`], waiting for a job.
    pub fn pop(&self) -> (Class, T) {
        self.pop_upto(Class::Edited)
    }

    /// Waits for a job of class `upto` or more urgent: a worker kept for the loupe passes
    /// `Class::Prefetch`, so a full grid never delays the picture being looked at.
    pub fn pop_upto(&self, upto: Class) -> (Class, T) {
        let mut st = lock(&self.st);
        loop {
            if let Some(j) = Self::take(&mut st, upto) {
                return j;
            }
            st = self.cv.wait(st).unwrap_or_else(|p| p.into_inner());
        }
    }

    /// Take every waiting request of `classes` whose file is under `dir` (a day left behind); the caller
    /// answers them as cancelled.
    pub fn cancel_under(&self, dir: &Path, classes: &[Class]) -> Vec<T> {
        let mut st = lock(&self.st);
        let mut out = vec![];
        for &c in classes {
            let lane = std::mem::take(&mut st.lanes[c as usize]);
            let (gone, keep): (VecDeque<_>, VecDeque<_>) = lane.into_iter().partition(|(p, _)| p.starts_with(dir));
            st.lanes[c as usize] = keep;
            out.extend(gone.into_iter().map(|(_, j)| j));
        }
        out
    }

    pub fn len(&self) -> usize {
        lock(&self.st).lanes.iter().map(|l| l.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ---------------------------------------------------------------- sizes

/// The sizes kept on disk (long edge, px). A request is served from the smallest rung that covers it;
/// anything above the last rung is the full-size picture.
pub const RUNGS: [u32; 4] = [160, 400, 1280, 2560];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rung {
    Px(u32),
    /// 100% zoom: the largest picture there is, never stored on disk (the embedded JPEG or the file itself).
    Full,
}

/// The rung for a request of `w` px: the smallest that is at least `w` / 1.3 (a 480 or 520 px request is
/// the 400 rung, not three times the pixels at 1280), or the full size above the last.
pub fn rung_for(w: u32) -> Rung {
    RUNGS.iter().copied().find(|&r| w <= r * 13 / 10).map_or(Rung::Full, Rung::Px)
}

// ---------------------------------------------------------------- content keys

/// Bytes read from each end of a file for its content key.
const FP_SPAN: u64 = 64 * 1024;

/// A file's content key: its size and its first and last 64 KB (a camera file's head holds its shot time
/// to the sub-second, its tail sensor or entropy-coded data), so it survives renames, moves and the copy
/// from the card into the library, and changes when the file does. Remembered per (path, size, mtime) in
/// `paths.tsv`, so an unchanged file costs one stat.
struct Fingerprints {
    file: PathBuf,
    map: Mutex<Option<KeyMap>>,
}

/// path → (size, mtime ns, content key)
type KeyMap = HashMap<PathBuf, (u64, u128, String)>;

fn stamp(md: &std::fs::Metadata) -> u128 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())
}

pub(crate) fn content_key(path: &Path, len: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = blake3::Hasher::new();
    h.update(&len.to_le_bytes());
    let mut buf = vec![0u8; FP_SPAN.min(len) as usize];
    f.read_exact(&mut buf).ok()?;
    h.update(&buf);
    if len > FP_SPAN {
        let tail = FP_SPAN.min(len - FP_SPAN);
        f.seek(SeekFrom::Start(len - tail)).ok()?;
        buf.truncate(tail as usize);
        f.read_exact(&mut buf).ok()?;
        h.update(&buf);
    }
    Some(h.finalize().to_hex()[..32].to_string())
}

impl Fingerprints {
    fn load(&self) -> KeyMap {
        let mut map = HashMap::new();
        let mut lines = 0usize;
        for l in std::fs::read_to_string(&self.file).unwrap_or_default().lines() {
            lines += 1;
            let mut it = l.splitn(4, '\t');
            if let (Some(len), Some(mt), Some(k), Some(p)) = (it.next(), it.next(), it.next(), it.next())
                && let (Ok(len), Ok(mt)) = (len.parse(), mt.parse())
            {
                map.insert(PathBuf::from(p), (len, mt, k.to_string()));
            }
        }
        // Rewrite it when most lines are stale (a file re-keyed or seen under several stamps).
        if lines > 2 * map.len() + 1000 {
            let mut out = String::new();
            for (p, (len, mt, k)) in &map {
                out.push_str(&format!("{len}\t{mt}\t{k}\t{}\n", p.display()));
            }
            let tmp = self.file.with_extension("tsv.tmp");
            if std::fs::write(&tmp, out).is_ok() {
                let _ = std::fs::rename(&tmp, &self.file);
            }
        }
        map
    }

    /// The key a file had when it was last seen with this size and mtime (whole seconds, as the offline
    /// catalog records them): for a library whose drive is unplugged.
    fn key_seen(&self, path: &Path, (len, secs): (u64, u64)) -> Option<String> {
        let mut g = lock(&self.map);
        let map = g.get_or_insert_with(|| self.load());
        map.get(path).filter(|(l, m, _)| *l == len && (*m / 1_000_000_000) as u64 == secs).map(|e| e.2.clone())
    }

    fn key(&self, path: &Path) -> Option<String> {
        let md = std::fs::metadata(path).ok()?;
        let (len, mt) = (md.len(), stamp(&md));
        {
            let mut g = lock(&self.map);
            let map = g.get_or_insert_with(|| self.load());
            if let Some((l, m, k)) = map.get(path)
                && *l == len
                && *m == mt
            {
                return Some(k.clone());
            }
        }
        let k = content_key(path, len)?;
        let mut g = lock(&self.map);
        g.get_or_insert_with(HashMap::new).insert(path.to_path_buf(), (len, mt, k.clone()));
        // A path with a newline can't be one line: it's keyed again next session, nothing worse.
        if !path.as_os_str().to_string_lossy().contains('\n')
            && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file)
        {
            let _ = f.write_all(format!("{len}\t{mt}\t{k}\t{}\n", path.display()).as_bytes());
        }
        Some(k)
    }
}

// ---------------------------------------------------------------- disk cache

struct DiskIndex {
    /// name → (bytes, last use tick)
    map: HashMap<String, (u64, u64)>,
    total: u64,
    tick: u64,
}

/// The on-disk ladder: `<root>/v5/<2 hex>/<32 hex>.jpg`, at most `cap` bytes, oldest use evicted first
/// (down to 90% of the cap, so it isn't re-scanned on every write). Last use is the file's mtime, set on
/// every hit, so the order survives a restart.
struct DiskCache {
    dir: PathBuf,
    cap: AtomicU64,
    idx: Mutex<Option<DiskIndex>>,
}

impl DiskCache {
    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(&name[..2]).join(format!("{name}.jpg"))
    }

    fn scan(&self) -> DiskIndex {
        let mut found: Vec<(String, u64, u128)> = vec![];
        for sub in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            for e in std::fs::read_dir(sub.path()).into_iter().flatten().flatten() {
                let p = e.path();
                let Some(name) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".jpg")) else {
                    // A write that never finished (the process died between write and rename).
                    if p.extension().is_some_and(|x| x == "tmp") {
                        let _ = std::fs::remove_file(&p);
                    }
                    continue;
                };
                if let Ok(md) = e.metadata() {
                    found.push((name.to_string(), md.len(), stamp(&md)));
                }
            }
        }
        found.sort_by_key(|f| f.2);
        let mut idx = DiskIndex { map: HashMap::new(), total: 0, tick: 0 };
        for (name, len, _) in found {
            idx.tick += 1;
            idx.total += len;
            idx.map.insert(name, (len, idx.tick));
        }
        idx
    }

    fn with<R>(&self, f: impl FnOnce(&mut DiskIndex) -> R) -> R {
        let mut g = lock(&self.idx);
        f(g.get_or_insert_with(|| self.scan()))
    }

    fn get(&self, name: &str) -> Option<Vec<u8>> {
        let p = self.file(name);
        let Ok(b) = std::fs::read(&p) else {
            self.with(|i| {
                if let Some((len, _)) = i.map.remove(name) {
                    i.total -= len;
                }
            });
            return None;
        };
        self.with(|i| {
            i.tick += 1;
            let t = i.tick;
            match i.map.get_mut(name) {
                Some(e) => e.1 = t,
                None => {
                    i.total += b.len() as u64;
                    i.map.insert(name.to_string(), (b.len() as u64, t));
                }
            }
        });
        if let Ok(f) = std::fs::File::options().write(true).open(&p) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        Some(b)
    }

    fn contains(&self, name: &str) -> bool {
        self.with(|i| i.map.contains_key(name))
    }

    fn put(&self, name: &str, bytes: &[u8]) {
        let p = self.file(name);
        let _ = std::fs::create_dir_all(p.parent().unwrap_or(&self.dir));
        // Written aside and renamed, so a reader never sees half a file.
        static N: AtomicU64 = AtomicU64::new(0);
        let tmp = p.with_extension(format!("{}-{}.tmp", std::process::id(), N.fetch_add(1, Relaxed)));
        if std::fs::write(&tmp, bytes).is_err() || std::fs::rename(&tmp, &p).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        let cap = self.cap.load(Relaxed);
        let evict = self.with(|i| {
            i.tick += 1;
            let t = i.tick;
            if let Some((old, _)) = i.map.insert(name.to_string(), (bytes.len() as u64, t)) {
                i.total -= old;
            }
            i.total += bytes.len() as u64;
            Self::over(i, cap)
        });
        for n in evict {
            let _ = std::fs::remove_file(self.file(&n));
        }
    }

    /// Names to delete (already taken out of the index) when the cache is over `cap`.
    fn over(i: &mut DiskIndex, cap: u64) -> Vec<String> {
        if i.total <= cap {
            return vec![];
        }
        let mut by_age: Vec<(u64, String, u64)> = i.map.iter().map(|(n, (len, t))| (*t, n.clone(), *len)).collect();
        by_age.sort_unstable();
        let goal = cap / 10 * 9;
        let mut out = vec![];
        for (_, n, len) in by_age {
            if i.total <= goal {
                break;
            }
            i.map.remove(&n);
            i.total -= len;
            out.push(n);
        }
        out
    }

    fn set_cap(&self, cap: u64) {
        self.cap.store(cap, Relaxed);
        let evict = self.with(|i| Self::over(i, cap));
        for n in evict {
            let _ = std::fs::remove_file(self.file(&n));
        }
    }
}

// ---------------------------------------------------------------- memory cache

/// The loupe's pictures as served (encoded JPEG bytes, so a frame costs its file size, not 30 MB of
/// pixels), least recently used dropped first to stay within `budget` bytes.
pub struct MemCache {
    st: Mutex<MemState>,
}

struct MemState {
    map: HashMap<String, (Arc<Vec<u8>>, u64)>,
    total: u64,
    tick: u64,
    budget: u64,
}

impl MemCache {
    pub fn new(budget: u64) -> Self {
        MemCache { st: Mutex::new(MemState { map: HashMap::new(), total: 0, tick: 0, budget }) }
    }

    pub fn get(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        let mut st = lock(&self.st);
        st.tick += 1;
        let t = st.tick;
        st.map.get_mut(key).map(|e| {
            e.1 = t;
            e.0.clone()
        })
    }

    pub fn insert(&self, key: &str, bytes: Arc<Vec<u8>>) {
        let mut st = lock(&self.st);
        // What the allocator holds for it, spare capacity included.
        let len = bytes.capacity() as u64;
        // One picture never takes more than a quarter of the budget (a 60 MB full-size JPEG would empty it).
        if len > st.budget / 4 {
            return;
        }
        st.tick += 1;
        let t = st.tick;
        if let Some((old, _)) = st.map.insert(key.to_string(), (bytes, t)) {
            st.total -= old.capacity() as u64;
        }
        st.total += len;
        while st.total > st.budget {
            let Some(oldest) = st.map.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| k.clone()) else { break };
            if let Some((b, _)) = st.map.remove(&oldest) {
                st.total -= b.capacity() as u64;
            }
        }
    }

    /// Bytes held now.
    pub fn bytes(&self) -> u64 {
        lock(&self.st).total
    }

    pub fn len(&self) -> usize {
        lock(&self.st).map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ---------------------------------------------------------------- serving

/// Where a served thumbnail came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Memory,
    Disk,
    /// The camera's own JPEG bytes (orientation added), not decoded.
    Embedded,
    Rendered,
}

#[derive(Default, Debug)]
pub struct Stats {
    pub memory: AtomicU64,
    pub disk: AtomicU64,
    pub embedded: AtomicU64,
    pub rendered: AtomicU64,
}

pub struct Thumbs {
    disk: DiskCache,
    fps: Fingerprints,
    pub mem: MemCache,
    pub stats: Stats,
}

/// Default disk cap (Settings › thumbnail cache) and memory budget.
pub const DEFAULT_CAP_MB: u64 = 2048;
pub const DEFAULT_MEM_MB: u64 = 128;

impl Thumbs {
    /// Caches under `root` (the app: `<cache dir>/shotseer/thumbs`). Anything there from an older layout is
    /// removed in the background (ADR 0001: caches are rebuilt, never migrated).
    pub fn open(root: &Path, cap_bytes: u64, mem_bytes: u64) -> Thumbs {
        let dir = root.join("v5");
        let _ = std::fs::create_dir_all(&dir);
        let stale: Vec<PathBuf> = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n != "v5"))
            .collect();
        if !stale.is_empty() {
            std::thread::spawn(move || {
                for p in stale {
                    let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                }
            });
        }
        Thumbs {
            fps: Fingerprints { file: dir.join("paths.tsv"), map: Mutex::new(None) },
            disk: DiskCache { dir, cap: AtomicU64::new(cap_bytes), idx: Mutex::new(None) },
            mem: MemCache::new(mem_bytes),
            stats: Stats::default(),
        }
    }

    /// Change the disk cap (evicts at once when it shrinks).
    pub fn set_cap(&self, bytes: u64) {
        self.disk.set_cap(bytes);
    }

    /// Bytes on disk now (by the index).
    pub fn disk_bytes(&self) -> u64 {
        self.disk.with(|i| i.total)
    }

    fn name(&self, path: &Path, rung: Rung) -> Option<String> {
        Some(Self::name_for(path, &self.fps.key(path)?, rung))
    }

    fn name_for(path: &Path, fp: &str, rung: Rung) -> String {
        // Videos: a real frame once a frame route exists, the card's thumbnail before that.
        let ver = match classify(path) {
            Some(Kind::Video | Kind::Sidecar) if cfg!(target_os = "macos") || crate::video::ffmpeg().is_some() => "f",
            _ => "s",
        };
        let r = match rung {
            Rung::Px(r) => r.to_string(),
            Rung::Full => "full".into(),
        };
        blake3::hash(format!("t5|{ver}|{fp}|{r}").as_bytes()).to_hex()[..32].to_string()
    }

    /// A file that can't be read now (its drive is unplugged), last seen with `seen` (size, mtime secs):
    /// whichever rung is on disk, the requested one first, then larger, then smaller. Never rendered.
    fn offline(&self, path: &Path, w: u32, seen: Option<(u64, u64)>) -> Option<(Arc<Vec<u8>>, Source)> {
        let fp = self.fps.key_seen(path, seen?)?;
        let want = match rung_for(w) {
            Rung::Px(r) => r,
            Rung::Full => u32::MAX,
        };
        let mut order: Vec<u32> = RUNGS.to_vec();
        order.sort_by_key(|&r| (r < want, r.abs_diff(want)));
        order.into_iter().find_map(|r| self.disk.get(&Self::name_for(path, &fp, Rung::Px(r)))).map(|b| {
            self.stats.disk.fetch_add(1, Relaxed);
            (Arc::new(b), Source::Disk)
        })
    }

    /// Already on disk at the rung serving `w` (the library warm-up skips those).
    pub fn has(&self, path: &Path, w: u32) -> bool {
        self.name(path, rung_for(w)).is_some_and(|n| self.disk.contains(&n))
    }

    /// The thumbnail for a request of `w` px: JPEG bytes no smaller than the request's rung (when the
    /// picture has that many pixels), upright (pixels turned, or an EXIF orientation the WebView applies).
    pub fn get(&self, path: &Path, w: u32) -> Option<(Arc<Vec<u8>>, Source)> {
        self.get_seen(path, w, None)
    }

    /// Like [`Thumbs::get`]; when the file can't be read, `seen` (its size and mtime in seconds, from
    /// the offline catalog) finds the thumbnails it had.
    pub fn get_seen(&self, path: &Path, w: u32, seen: Option<(u64, u64)>) -> Option<(Arc<Vec<u8>>, Source)> {
        if std::fs::metadata(path).is_err() {
            return self.offline(path, w, seen);
        }
        let rung = rung_for(w);
        let Some(name) = self.name(path, rung) else {
            // Unreadable for a key (gone, no permission): try the picture itself, cache nothing.
            return render(path, w).map(|b| (Arc::new(b), Source::Rendered));
        };
        let in_mem = !matches!(rung, Rung::Px(r) if r < 1280);
        let hit = |s: Source, c: &AtomicU64, b: Arc<Vec<u8>>| {
            c.fetch_add(1, Relaxed);
            Some((b, s))
        };
        if in_mem && let Some(b) = self.mem.get(&name) {
            return hit(Source::Memory, &self.stats.memory, b);
        }
        let px = match rung {
            Rung::Px(r) => Some(r),
            Rung::Full => None,
        };
        if px.is_some()
            && let Some(b) = self.disk.get(&name)
        {
            let b = Arc::new(b);
            if in_mem {
                self.mem.insert(&name, b.clone());
            }
            return hit(Source::Disk, &self.stats.disk, b);
        }
        let (mut bytes, src) = match passthrough(path, px) {
            Some(b) => (b, Source::Embedded),
            None => (render(path, px.unwrap_or(w.min(8192)))?, Source::Rendered),
        };
        bytes.shrink_to_fit(); // the encoder reserves ~4× what a JPEG needs; kept in memory, that adds up
        let b = Arc::new(bytes);
        if px.is_some() {
            self.disk.put(&name, &b);
        }
        if in_mem {
            self.mem.insert(&name, b.clone());
        }
        hit(src, if src == Source::Embedded { &self.stats.embedded } else { &self.stats.rendered }, b)
    }
}

/// Whether an edited thumbnail is kept: not when it was drawn with a stand-in people mask
/// (`provisional`), nor when a people mask landed for the photo while it was drawn (`landings`
/// before and after, `develop::matte::landings`).
fn keep_edited(provisional: bool, before: u64, after: u64) -> bool {
    !provisional && before == after
}

impl Thumbs {
    /// The thumbnail for a request of `w` px drawn with the photo's effective edit
    /// (`develop::effective_edit`: crop, straighten, rotate, tone, WB, dust, lens), asked for with the
    /// edit's `stamp` (`Shot.edit_stamp`). Cached like plain thumbnails, by content and rung plus the
    /// stamp (which holds the edit and its process version), so a renamed or moved photo keeps its
    /// edited thumbnails and a changed edit is a new entry (the old one ages out of the LRU). The
    /// boolean is false when the stamp asked for is no longer the photo's (an edit saved since, or
    /// none left): the picture is the current one, not to be kept under that URL.
    pub fn get_edited(&self, path: &Path, w: u32, stamp: &str) -> Option<(Arc<Vec<u8>>, Source, bool)> {
        let rung = rung_for(w);
        let fp = self.fps.key(path)?;
        // What a `people` lift's mask comes from (the cut-out component or Vision alone): a
        // thumbnail drawn with one isn't the other's.
        let masks = crate::masks::person_tag();
        let name = |s: &str| {
            let r = match rung {
                Rung::Px(r) => r.to_string(),
                Rung::Full => "full".into(),
            };
            blake3::hash(format!("t5|e|{fp}|{r}|{s}|{masks}").as_bytes()).to_hex()[..32].to_string()
        };
        let in_mem = !matches!(rung, Rung::Px(r) if r < 1280);
        let cached = |n: &str| {
            if in_mem && let Some(b) = self.mem.get(n) {
                self.stats.memory.fetch_add(1, Relaxed);
                return Some((b, Source::Memory));
            }
            if matches!(rung, Rung::Px(_))
                && let Some(b) = self.disk.get(n)
            {
                self.stats.disk.fetch_add(1, Relaxed);
                let b = Arc::new(b);
                if in_mem {
                    self.mem.insert(n, b.clone());
                }
                return Some((b, Source::Disk));
            }
            None
        };
        if let Some((b, s)) = cached(&name(stamp)) {
            return Some((b, s, true));
        }
        let Some(now) = crate::develop::effective_stamp_of(path) else {
            // No edit any more: the camera's picture.
            return self.get(path, w).map(|(b, s)| (b, s, false));
        };
        let fresh = now == stamp;
        if !fresh && let Some((b, s)) = cached(&name(&now)) {
            return Some((b, s, false));
        }
        let px = match rung {
            Rung::Px(r) => r,
            Rung::Full => w.min(8192),
        };
        let edit = crate::develop::effective_edit(path);
        let key_file = crate::develop::edit_key(path);
        let landings = crate::develop::matte::landings(&key_file);
        // Thumbnails start from the camera's picture (fast), never a raw develop (ADR 0023).
        let img =
            crate::develop::render_sized_from(path, &edit, &crate::develop::export::Size::LongEdge { px }, crate::develop::Base::Camera)?;
        let mut bytes = preview::encode_jpeg(&img, 82)?;
        bytes.shrink_to_fit();
        let b = Arc::new(bytes);
        self.stats.rendered.fetch_add(1, Relaxed);
        if !keep_edited(crate::develop::matte::provisional(path), landings, crate::develop::matte::landings(&key_file)) {
            // Drawn with a stand-in people mask (the cut-out is still being made, or landed while
            // this was drawn): shown, never kept, so the next request draws it with the cut-out.
            return Some((b, Source::Rendered, false));
        }
        let n = name(&now);
        if matches!(rung, Rung::Px(_)) {
            self.disk.put(&n, &b);
        }
        if in_mem {
            self.mem.insert(&n, b.clone());
        }
        Some((b, Source::Rendered, fresh))
    }
}

impl Thumbs {
    /// The Edit view's source picture for a request of `w` px: a raw developed from its sensor data
    /// (`rawdev`, ADR 0023), upright, cached by content and rung (and the develop's version) like
    /// every rung; a photo that isn't developed from raw gets its plain picture ([`Thumbs::get`]).
    /// The develop view's WebGL renders the edit on it, so it matches the export.
    /// `merge`: a merged set's sliders (`rawdev::merge`, the address's `&mg=`); a frame of a set is
    /// developed as the set merged, with its defaults when there are none.
    pub fn get_developed(&self, path: &Path, w: u32, merge: Option<crate::rawdev::merge::Params>) -> Option<(Arc<Vec<u8>>, Source)> {
        if !crate::rawdev::develops(path) {
            return self.get(path, w);
        }
        self.developed(path, w, false, merge).or_else(|| self.get(path, w))
    }

    /// The HDR gain plane of [`Thumbs::get_developed`]'s picture (ADR 0029): same rung, upright, an
    /// 8-bit grey PNG of `rawdev`'s codes ([`crate::rawdev::gain_of`]), cached beside it; None for a
    /// photo that isn't developed from raw (no HDR to show).
    pub fn get_developed_gain(&self, path: &Path, w: u32, merge: Option<crate::rawdev::merge::Params>) -> Option<(Arc<Vec<u8>>, Source)> {
        if !crate::rawdev::develops(path) {
            return None;
        }
        self.developed(path, w, true, merge)
    }

    /// The develop (`gain` false: its picture, PNG; true: its gain plane, PNG), from memory, disk, or
    /// developed now (both kept, so asking for the other one next costs nothing).
    fn developed(&self, path: &Path, w: u32, gain: bool, merge: Option<crate::rawdev::merge::Params>) -> Option<(Arc<Vec<u8>>, Source)> {
        let merge = merge.unwrap_or_default();
        let rung = rung_for(w);
        let px = match rung {
            Rung::Px(r) => r,
            Rung::Full => w.min(8192),
        };
        let fp = self.fps.key(path)?;
        // A frame of a merged set is the set merged: keyed by the merge's version, its frames and its
        // sliders, never by the frame alone (a develop of the frame from before it was known as one
        // would be served otherwise). Other photos' keys stay as they were.
        let set = crate::rawdev::merge::set_of(path).map(|s| {
            let frames: Vec<String> =
                s.frames.iter().map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).collect();
            format!("|set{}:{}", crate::rawdev::merge::VERSION, frames.join(","))
        });
        let key = |g: bool| {
            let tag = if g { "g" } else { "" };
            let mg = match &set {
                Some(s) => format!("{s}|mg{}", merge.query()),
                None => String::new(),
            };
            blake3::hash(format!("t5|d{}{tag}|png|{fp}|{px}{mg}", crate::rawdev::VERSION).as_bytes()).to_hex()[..32].to_string()
        };
        let name = key(gain);
        if let Some(b) = self.mem.get(&name) {
            self.stats.memory.fetch_add(1, Relaxed);
            return Some((b, Source::Memory));
        }
        if let Some(b) = self.disk.get(&name) {
            self.stats.disk.fetch_add(1, Relaxed);
            let b = Arc::new(b);
            self.mem.insert(&name, b.clone());
            return Some((b, Source::Disk));
        }
        // It failed just now (remembered by `rawdev`): the caller serves the plain picture, nothing
        // is cached as developed.
        let d = crate::develop::decode_base(path, px, crate::develop::Base::Merged(merge)).filter(|d| d.developed)?;
        // Lossless: the Edit view edits this picture further, and JPEG's colour blocks in the
        // shadows became luminance blocks under the colour-keyed sliders (Skin luminance).
        let picture = preview::encode_png(&preview::orient(d.image, d.orientation))?;
        let plane = d.gain.and_then(|g| {
            let mut out = Vec::new();
            preview::orient(g, d.orientation).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
            Some(out)
        });
        let mut found = None;
        for (g, bytes) in [(false, Some(picture)), (true, plane)] {
            let Some(mut bytes) = bytes else { continue };
            bytes.shrink_to_fit();
            let b = Arc::new(bytes);
            let n = key(g);
            self.disk.put(&n, &b);
            if g == gain {
                self.mem.insert(&n, b.clone());
                found = Some(b);
            }
        }
        self.stats.rendered.fetch_add(1, Relaxed);
        found.map(|b| (b, Source::Rendered))
    }
}

/// Decode, fit and encode (q82): what every thumbnail used to cost.
pub fn render(path: &Path, w: u32) -> Option<Vec<u8>> {
    preview::encode_jpeg(&preview::decode(path, w)?, 82)
}

/// The bytes to send as they are, when the file already has a JPEG of the right size: a RAW's embedded
/// preview whose long edge is within 0.9–1.3× of the rung, or for the full size (`rung` None) its largest
/// embedded JPEG, or a JPEG file itself.
pub fn passthrough(path: &Path, rung: Option<u32>) -> Option<Vec<u8>> {
    match classify(path)? {
        Kind::Raw => {
            let Preview::Jpeg(b) = preview::embedded(path, rung.unwrap_or(0))? else { return None };
            let (w, h) = preview::jpeg_size(&b)?;
            let long = w.max(h);
            let fits = match rung {
                Some(r) => long >= r * 9 / 10 && long <= r * 13 / 10,
                None => long > RUNGS[RUNGS.len() - 1],
            };
            if !fits {
                return None;
            }
            let o = crate::media::read_meta(path).map_or(1, |m| m.orientation);
            // The ladder's sizes also feed WebGL (the develop view), which may upload pixels as stored,
            // ignoring EXIF: a turned picture is rendered upright instead. Only 100% zoom is a plain <img>.
            if rung.is_some() && o != 1 {
                return None;
            }
            with_orientation(&b, o)
        }
        // A JPEG at 100%: the file itself (its own EXIF orientation applies).
        Kind::Jpeg if rung.is_none() && !preview::is_heif(path) => {
            let b = std::fs::read(path).ok()?;
            (b.starts_with(&[0xFF, 0xD8]) && b.len() < 128 << 20).then_some(b)
        }
        _ => None,
    }
}

/// `jpeg` with its EXIF blocks replaced by one that holds only `orientation` (1–8), so the WebView turns it
/// (`image-orientation: from-image`, the default) as the RAW's own tag says. None if it isn't a JPEG.
pub fn with_orientation(jpeg: &[u8], orientation: u16) -> Option<Vec<u8>> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let o = if (1..=8).contains(&orientation) { orientation } else { 1 };
    let mut tiff = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    tiff.extend(o.to_be_bytes());
    tiff.extend([0, 0, 0, 0, 0, 0]); // value padding, next IFD = none
    let mut out = Vec::with_capacity(jpeg.len() + 64);
    out.extend([0xFF, 0xD8, 0xFF, 0xE1]);
    out.extend(((2 + 6 + tiff.len()) as u16).to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(&tiff);
    let mut i = 2;
    while i + 4 <= jpeg.len() && jpeg[i] == 0xFF {
        let m = jpeg[i + 1];
        if m == 0xDA || m == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        let end = (i + 2 + len).min(jpeg.len());
        if !(m == 0xE1 && jpeg[i + 4..end].starts_with(b"Exif\0\0")) {
            out.extend(&jpeg[i..end]);
        }
        i = end;
    }
    out.extend(&jpeg[i.min(jpeg.len())..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_thumbnails_drawn_with_a_stand_in_mask_are_not_kept() {
        assert!(keep_edited(false, 0, 0));
        assert!(!keep_edited(true, 0, 0), "the cut-out is still being made");
        assert!(!keep_edited(false, 0, 1), "it landed while this was drawn");
    }

    fn q() -> Queue<u32> {
        Queue::new([2, 2, 3, 3])
    }

    #[test]
    fn loupe_requests_jump_the_grid_and_the_newest_goes_first() {
        let q = q();
        for i in 0..3 {
            q.push(Class::Grid, format!("/d/{i}").into(), i);
        }
        q.push(Class::Prefetch, "/d/p".into(), 10);
        q.push(Class::View, "/d/v".into(), 20);
        let order: Vec<u32> = std::iter::from_fn(|| q.try_pop().map(|(_, j)| j)).collect();
        assert_eq!(order, [20, 10, 2, 1, 0]);
    }

    #[test]
    fn a_full_lane_drops_its_oldest_request() {
        let q = q();
        let mut dropped = vec![];
        for i in 0..5 {
            dropped.extend(q.push(Class::Grid, format!("/d/{i}").into(), i));
        }
        assert_eq!(dropped, [0, 1]);
        // The loupe's lane is bounded on its own: holding → keeps only the newest frames.
        assert_eq!(q.push(Class::View, "/a".into(), 7), Vec::<u32>::new());
        q.push(Class::View, "/b".into(), 8);
        assert_eq!(q.push(Class::View, "/c".into(), 9), [7]);
        assert_eq!(q.len(), 5);
    }

    #[test]
    fn leaving_a_day_cancels_its_waiting_tiles_only() {
        let q = Queue::new([4, 4, 10, 10]);
        q.push(Class::Grid, "/lib/2026-01-01/a.jpg".into(), 1);
        q.push(Class::Grid, "/lib/2026-01-02/b.jpg".into(), 2);
        q.push(Class::Prefetch, "/lib/2026-01-01/c.jpg".into(), 3);
        q.push(Class::View, "/lib/2026-01-01/d.jpg".into(), 4);
        let mut gone = q.cancel_under(Path::new("/lib/2026-01-01"), &[Class::Grid, Class::Prefetch]);
        gone.sort();
        assert_eq!(gone, [1, 3]);
        let left: Vec<u32> = std::iter::from_fn(|| q.try_pop().map(|(_, j)| j)).collect();
        assert_eq!(left, [4, 2]);
        // "/lib/2026-01-0" is not a folder prefix of "/lib/2026-01-02".
        q.push(Class::Grid, "/lib/2026-01-02/b.jpg".into(), 5);
        assert!(q.cancel_under(Path::new("/lib/2026-01-0"), &[Class::Grid]).is_empty());
    }

    #[test]
    fn pop_waits_for_a_job() {
        let q = Arc::new(Queue::<u32>::new(LANE_CAPS));
        let q2 = q.clone();
        let t = std::thread::spawn(move || q2.pop());
        std::thread::sleep(std::time::Duration::from_millis(20));
        q.push(Class::Grid, "/x".into(), 42);
        assert_eq!(t.join().unwrap(), (Class::Grid, 42));
    }

    #[test]
    fn the_loupe_worker_never_takes_grid_jobs() {
        let q = Arc::new(Queue::<u32>::new(LANE_CAPS));
        q.push(Class::Grid, "/g".into(), 1);
        let q2 = q.clone();
        let t = std::thread::spawn(move || q2.pop_upto(Class::Prefetch));
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!t.is_finished(), "waits although a grid job is queued");
        q.push(Class::Prefetch, "/p".into(), 2);
        assert_eq!(t.join().unwrap(), (Class::Prefetch, 2));
        assert_eq!(q.try_pop(), Some((Class::Grid, 1)));
    }

    #[test]
    fn requests_map_to_a_lane_and_a_rung() {
        assert_eq!(Class::from_request(None, 400), Class::Grid);
        assert_eq!(Class::from_request(None, 2560), Class::View);
        assert_eq!(Class::from_request(Some("pre"), 2560), Class::Prefetch);
        assert_eq!(rung_for(240), Rung::Px(400));
        assert_eq!(rung_for(480), Rung::Px(400), "the offline grid's 480 is the 400 rung");
        assert_eq!(rung_for(520), Rung::Px(400));
        assert_eq!(rung_for(600), Rung::Px(1280));
        assert_eq!(rung_for(2560), Rung::Px(2560));
        assert_eq!(rung_for(8192), Rung::Full);
    }

    /// The owner's report "photos in the grid stay invisible unless opened": on a Retina screen every grid
    /// tile asks for the 1280 rung. Read as a loupe picture by its size, a screenful of tiles went into the
    /// loupe's lane (4 places), so all but the newest four were answered 503; the tile's three retries met
    /// the same fate and it was left showing a broken image. A 1280 request without `p=` is a grid tile's.
    #[test]
    fn a_retina_grid_of_1280_tiles_is_never_pushed_out() {
        assert_eq!(Class::from_request(None, 1280), Class::Grid, "1280 is a grid rung");
        assert_eq!(Class::from_request(Some("grid"), 1280), Class::Grid);
        assert_eq!(Class::from_request(None, 1281), Class::View, "above it only the loupe asks");
        let q = Queue::<u32>::new(LANE_CAPS);
        let mut dropped = vec![];
        for i in 0..60 {
            dropped.extend(q.push(Class::from_request(None, 1280), format!("/lib/2026-12-06/DSC{i:05}.ARW").into(), i));
        }
        assert!(dropped.is_empty(), "a screenful of tiles all wait their turn, none cancelled: {dropped:?}");
    }

    fn photo(dir: &Path, name: &str, seed: u8) -> PathBuf {
        let mut img = image::RgbImage::new(900, 600);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgb([(x as u8).wrapping_add(y as u8), (y / 3) as u8, seed.wrapping_mul(29)]);
        }
        let p = dir.join(name);
        std::fs::write(&p, preview::encode_jpeg(&img, 95).unwrap()).unwrap();
        p
    }

    fn jpgs(t: &Thumbs) -> Vec<PathBuf> {
        walk(&t.disk.dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect()
    }

    fn files(t: &Thumbs) -> usize {
        jpgs(t).len()
    }

    fn on_disk(t: &Thumbs) -> u64 {
        jpgs(t).iter().map(|p| std::fs::metadata(p).unwrap().len()).sum()
    }

    fn walk(d: &Path) -> Vec<PathBuf> {
        let mut out = vec![];
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if e.path().is_dir() { out.extend(walk(&e.path())) } else { out.push(e.path()) }
        }
        out
    }

    /// PIPE: tiles show the edit. The edited thumbnail is the effective edit's render (a crop and a
    /// brighter exposure here), cached by content + rung + stamp: asked again it's a cache hit, a new
    /// edit is a new stamp (the old URL answers the current picture, marked not to be kept), no edit
    /// left is the camera's picture, and a renamed day folder (its edit following through the
    /// per-photo registry) keeps the edited thumbnail without a render.
    #[test]
    fn edited_thumbnails_show_the_edit_and_follow_it() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = tmp.path().join("Photos");
        let day = lib.join("2026/2026-11-29");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let a = photo(&day, "DSC1.JPG", 3);
        let t = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 1 << 20);
        let size = |b: &[u8]| preview::jpeg_size(b).unwrap();
        let mean = |b: &[u8]| {
            let i = image::load_from_memory(b).unwrap().to_rgb8();
            i.pixels().map(|p| p[1] as f64).sum::<f64>() / (i.width() * i.height()) as f64
        };
        let plain = t.get(&a, 400).unwrap().0;
        assert_eq!(crate::develop::effective_stamp_of(&a), None, "no edit, no stamp");
        let e = crate::develop::Edit { exposure: 1.0, crop: Some([0.0, 0.0, 0.5, 1.0]), ..Default::default() };
        crate::develop::save_edit(&a, &e).unwrap();
        let s1 = crate::develop::effective_stamp_of(&a).expect("an edit has a stamp");
        assert_eq!(Some(s1.clone()), crate::develop::stamp(&e));
        let (ed, src, fresh) = t.get_edited(&a, 400, &s1).unwrap();
        assert!(fresh && src == Source::Rendered);
        assert_eq!((size(&plain), size(&ed)), ((400, 267), (300, 400)), "the half-width crop, upright, at the 400 rung");
        assert!(mean(&ed) > mean(&plain) + 15.0, "brighter: {} vs {}", mean(&ed), mean(&plain));
        assert_eq!(t.get_edited(&a, 400, &s1).unwrap().1, Source::Disk, "kept");
        // A new edit: a new stamp. The old stamp's picture stays what it was (its URL is that edit's);
        // a stamp that was never drawn (an edit saved since the grid loaded) gets the current picture, not to be kept.
        crate::develop::save_edit(&a, &crate::develop::Edit { exposure: -1.0, ..Default::default() }).unwrap();
        let s2 = crate::develop::effective_stamp_of(&a).unwrap();
        assert_ne!(s1, s2);
        assert_eq!(t.get_edited(&a, 400, &s1).unwrap().0, ed);
        let (now, _, fresh) = t.get_edited(&a, 400, "0123456789abcdef").unwrap();
        assert!(!fresh && size(&now) == (400, 267) && mean(&now) < mean(&plain), "the current edit under a stale stamp");
        assert_eq!(t.get_edited(&a, 400, &s2).unwrap().1, Source::Disk, "rendered once, under its own stamp");
        // The day folder renamed: the edit follows the photo (ADR 0020) and so does its thumbnail.
        let moved = lib.join("2026/2026-11-29 Market");
        crate::segments::rename_folder(&lib, &day, &moved, None).unwrap();
        let b = moved.join("DSC1.JPG");
        assert_eq!(crate::develop::effective_stamp_of(&b).as_deref(), Some(s2.as_str()));
        let rendered = t.stats.rendered.load(Relaxed);
        assert_eq!(t.get_edited(&b, 400, &s2).unwrap().1, Source::Disk);
        assert_eq!(t.stats.rendered.load(Relaxed), rendered, "no render after the move");
        // Reset: no stamp, and a stamp never drawn gets the camera's picture.
        crate::develop::save_edit(&b, &crate::develop::Edit::default()).unwrap();
        assert_eq!(crate::develop::effective_stamp_of(&b), None);
        let (back, _, fresh) = t.get_edited(&b, 400, "fedcba9876543210").unwrap();
        assert!(!fresh && back == plain, "the camera's picture again");
    }

    /// Edited tiles wait behind every plain tile, so the grid paints first.
    #[test]
    fn edited_tiles_come_after_the_plain_ones() {
        let q = q();
        q.push(Class::Edited, "/d/e".into(), 1);
        q.push(Class::Grid, "/d/g".into(), 2);
        assert_eq!(q.try_pop(), Some((Class::Grid, 2)));
        assert_eq!(q.try_pop(), Some((Class::Edited, 1)));
        assert_eq!(Class::from_request(Some("edit"), 400), Class::Edited);
    }

    #[test]
    fn a_renamed_file_keeps_its_thumbnails() {
        let tmp = tempfile::tempdir().unwrap();
        let t = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 1 << 20);
        let a = photo(tmp.path(), "a.jpg", 3);
        assert_eq!(t.get(&a, 400).unwrap().1, Source::Rendered);
        let b = tmp.path().join("renamed.jpg");
        std::fs::rename(&a, &b).unwrap();
        assert_eq!(t.get(&b, 400).unwrap().1, Source::Disk);
        // And after a restart (the key index comes back from paths.tsv; the content decides either way).
        let t2 = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 1 << 20);
        assert_eq!(t2.get(&b, 300).unwrap().1, Source::Disk, "300 px is served from the 400 rung");
        assert_eq!(t2.stats.rendered.load(Relaxed), 0);
        // A changed file gets new thumbnails.
        photo(tmp.path(), "renamed.jpg", 9);
        assert_eq!(t2.get(&b, 400).unwrap().1, Source::Rendered);
    }

    #[test]
    fn an_unplugged_file_is_served_from_any_cached_size() {
        let tmp = tempfile::tempdir().unwrap();
        let drive = tmp.path().join("drive");
        std::fs::create_dir(&drive).unwrap();
        let a = photo(&drive, "a.jpg", 2);
        let md = std::fs::metadata(&a).unwrap();
        let seen = (md.len(), md.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
        let t = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 1 << 20);
        let grid = t.get(&a, 400).unwrap().0;
        std::fs::rename(&drive, tmp.path().join("unplugged")).unwrap();
        // The offline catalog asks at 480 (and the tile at any width): the 400 px thumbnail, never a miss.
        for w in [480, 160, 2560, 8192] {
            let (b, s) = t.get_seen(&a, w, Some(seen)).unwrap_or_else(|| panic!("{w}: blank tile"));
            assert_eq!((s, b.len()), (Source::Disk, grid.len()), "{w}");
        }
        // After a restart too (the key comes back from paths.tsv).
        let t2 = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 1 << 20);
        assert!(t2.get_seen(&a, 480, Some(seen)).is_some());
        // A different file seen at that path (size or time differ): nothing, not someone else's picture.
        assert!(t2.get_seen(&a, 480, Some((seen.0 + 1, seen.1))).is_none());
        assert!(t2.get_seen(&a, 480, None).is_none());
        assert_eq!(t2.stats.rendered.load(Relaxed), 0);
    }

    #[test]
    fn the_disk_cache_stays_under_its_cap_and_evicts_the_least_recently_used() {
        let tmp = tempfile::tempdir().unwrap();
        let shots: Vec<PathBuf> = (0..6).map(|i| photo(tmp.path(), &format!("{i}.jpg"), i as u8 + 1)).collect();
        let t = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 1 << 20);
        let size = t.get(&shots[0], 400).unwrap().0.len() as u64;
        // Room for about three thumbnails.
        t.set_cap(size * 7 / 2);
        t.get(&shots[1], 400).unwrap();
        t.get(&shots[2], 400).unwrap();
        assert_eq!(t.get(&shots[0], 400).unwrap().1, Source::Disk, "0 used again: 1 is now the oldest");
        t.get(&shots[3], 400).unwrap();
        assert!(t.disk_bytes() <= size * 7 / 2, "{} > cap", t.disk_bytes());
        assert_eq!(on_disk(&t), t.disk_bytes(), "the index matches the files");
        assert_eq!(t.get(&shots[0], 400).unwrap().1, Source::Disk);
        assert_eq!(t.get(&shots[1], 400).unwrap().1, Source::Rendered, "the least recently used went first");
        // Shrinking the cap evicts at once; a restart finds the same total.
        t.set_cap(size);
        assert!(t.disk_bytes() <= size && files(&t) <= 1);
        let t2 = Thumbs::open(&tmp.path().join("cache"), size, 1 << 20);
        assert_eq!(t2.disk_bytes(), t.disk_bytes());
    }

    #[test]
    fn the_memory_cache_stays_within_its_budget() {
        let m = MemCache::new(1000);
        for i in 0..10 {
            m.insert(&i.to_string(), Arc::new(vec![0u8; 200]));
            assert!(m.bytes() <= 1000);
        }
        assert_eq!(m.len(), 5);
        assert!(m.get("9").is_some() && m.get("4").is_none());
        m.get("5");
        m.insert("10", Arc::new(vec![0u8; 200]));
        assert!(m.get("5").is_some() && m.get("6").is_none(), "least recently used dropped");
        m.insert("huge", Arc::new(vec![0u8; 300]));
        assert!(m.get("huge").is_none(), "over a quarter of the budget: not kept");
    }

    #[test]
    fn the_memory_budget_counts_what_is_allocated_not_just_the_bytes_used() {
        // An encoder's output keeps its spare capacity (a 2560 px frame: 1.6 MB allocated for ~0.4 MB of JPEG).
        let m = MemCache::new(1000);
        for i in 0..10 {
            let mut v = Vec::with_capacity(200);
            v.extend([0u8; 10]);
            m.insert(&i.to_string(), Arc::new(v));
        }
        assert!(m.len() <= 5, "{} entries of 200 allocated bytes in a 1000-byte budget", m.len());
    }

    #[test]
    fn loupe_sizes_come_from_memory_the_second_time() {
        let tmp = tempfile::tempdir().unwrap();
        let a = photo(tmp.path(), "a.jpg", 5);
        let t = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 64 << 20);
        assert_eq!(t.get(&a, 2560).unwrap().1, Source::Rendered);
        assert_eq!(t.get(&a, 2560).unwrap().1, Source::Memory);
        assert_eq!(t.get(&a, 400).unwrap().1, Source::Rendered, "grid sizes are not kept in memory");
        assert_eq!(t.get(&a, 400).unwrap().1, Source::Disk);
        // 100%: a JPEG file is sent as it is.
        let (b, s) = t.get(&a, 8192).unwrap();
        assert_eq!((s, b.as_slice()), (Source::Embedded, std::fs::read(&a).unwrap().as_slice()));
    }

    /// A RAW (like a Sony ARW) shot in portrait (orientation 6) with a 3000×2000 embedded JPEG.
    fn raw(dir: &Path) -> PathBuf {
        let jpg = preview::encode_jpeg(&crate::testkit::picture(4, 3000, 2000), 90).unwrap();
        let mut b = crate::testkit::raw_bytes("2026:11:27 10:00:00", Some(&jpg), &[7u8; 4096]);
        let entry = [0x12, 0x01, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0];
        let at = b.windows(12).position(|w| w == entry).unwrap();
        b[at + 8] = 6;
        let p = dir.join("DSC00001.ARW");
        std::fs::write(&p, b).unwrap();
        p
    }

    #[test]
    fn a_raws_embedded_jpeg_goes_to_the_loupe_as_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let r = raw(tmp.path());
        let t = Thumbs::open(&tmp.path().join("cache"), 1 << 30, 64 << 20);
        let o = |b: &[u8]| {
            let p = tmp.path().join("out.jpg");
            std::fs::write(&p, b).unwrap();
            crate::media::read_meta(&p).map_or(1, |m| m.orientation)
        };
        // 100%: the 3000 px preview as it is, turned by its EXIF tag.
        let (b, s) = t.get(&r, 8192).unwrap();
        assert_eq!((s, o(&b)), (Source::Embedded, 6));
        assert_eq!(preview::decode_jpeg(&b, 9000).unwrap().dimensions(), (3000, 2000));
        // 2560 fits too, but a turned picture there is rendered upright (WebGL may ignore EXIF).
        let (b, s) = t.get(&r, 2560).unwrap();
        assert_eq!((s, o(&b)), (Source::Rendered, 1));
        assert_eq!(preview::decode_jpeg(&b, 9000).unwrap().dimensions(), (1707, 2560), "turned, fitted to the rung");
        // Upright, the same file goes through as it is at 2560.
        let up = tmp.path().join("up.ARW");
        let mut bytes = std::fs::read(&r).unwrap();
        let at = bytes.windows(12).position(|w| w == [0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]).unwrap();
        bytes[at + 8] = 1;
        std::fs::write(&up, bytes).unwrap();
        assert_eq!(t.get(&up, 2560).unwrap().1, Source::Embedded);
        // A grid tile is rendered small with its pixels turned (no EXIF for the WebView to act on).
        let (b, s) = t.get(&r, 400).unwrap();
        assert_eq!((s, o(&b)), (Source::Rendered, 1));
        assert_eq!(preview::decode_jpeg(&b, 9000).unwrap().dimensions(), (267, 400));
    }

    #[test]
    fn orientation_is_written_into_passed_through_jpegs() {
        let tmp = tempfile::tempdir().unwrap();
        let a = photo(tmp.path(), "a.jpg", 7);
        let src = std::fs::read(&a).unwrap();
        // With an EXIF block saying 3 first: replaced, not added to.
        let with3 = with_orientation(&src, 3).unwrap();
        let out = with_orientation(&with3, 6).unwrap();
        assert_eq!(out.windows(6).filter(|w| w == b"Exif\0\0").count(), 1);
        let p = tmp.path().join("o.jpg");
        std::fs::write(&p, &out).unwrap();
        assert_eq!(crate::media::read_meta(&p).unwrap().orientation, 6);
        let img = preview::decode_jpeg(&out, 9000).unwrap();
        assert_eq!(img.dimensions(), (900, 600), "still a valid JPEG");
        assert!(with_orientation(b"not a jpeg", 6).is_none());
    }
}
