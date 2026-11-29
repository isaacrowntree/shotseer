//! Clip search (G-X5): find video clips by what's in them.
//!
//! Each clip in a library is sampled (a frame every [`STEP`] seconds, at most [`MAX_FRAMES`] spread
//! over a longer clip), each frame embedded with the photos' SigLIP 2 image encoder, and the vectors
//! kept in `.siftshot/clips.db` (a registered per-photo store, ADR 0020: `photo_state::ClipIndex`,
//! so they follow renames, moves and sync). A phrase's text vector (or a tag's) is scored against
//! every frame; a clip scores its best frame, and that frame's time is the moment a result opens at.
//!
//! Indexing ([`index_clips`]) runs in the background after the photos', one clip at a time, with
//! ffmpeg on two threads at a low OS priority so playback and thumbnails stay responsive. A clip's
//! frames are written in one transaction once the whole clip is done: a run stopped midway (quit,
//! cancel) resumes at the clip it was on.

use super::store::{file_stamp, open_db};
use super::*;
use std::collections::HashMap;

/// The store's file in `.siftshot`.
pub const FILE: &str = "clips.db";
/// The indexer's lock in `.siftshot` (one clip indexer per library, app or CLI).
pub const LOCK: &str = "clips.lock";
/// Seconds between sampled frames (a longer clip spreads [`MAX_FRAMES`] over its length).
pub const STEP: f64 = 2.0;
/// Most frames kept for one clip.
pub const MAX_FRAMES: usize = 90;
/// Frames per model run.
const BATCH: usize = 16;

/// Where a clip's frames are taken: (seconds between them, how many).
pub fn plan(duration: f64) -> (f64, usize) {
    if !(duration.is_finite() && duration > 0.0) {
        return (STEP, 1);
    }
    let interval = (duration / MAX_FRAMES as f64).max(STEP);
    let n = ((duration / interval).ceil() as usize).clamp(1, MAX_FRAMES);
    (interval, n)
}

/// One matching clip: the file (library-relative), the moment that matched best and its score
/// (cosine, as photos' phrase hits).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClipHit {
    pub rel: String,
    /// Seconds into the clip.
    pub at: f64,
    pub score: f32,
}

/// Vectors are kept in half precision (1.5 KB a frame): search scores don't need more.
fn enc(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| half::f16::from_f32(*x).to_le_bytes()).collect()
}

fn dec(b: &[u8]) -> Option<Vec<f32>> {
    if b.len() != DIM * 2 {
        return None;
    }
    let v: Vec<f32> = b.as_chunks::<2>().0.iter().map(|c| half::f16::from_le_bytes(*c).to_f32()).collect();
    v.iter().all(|x| x.is_finite()).then_some(v)
}

/// A clip's frames as they travel with it (sync, copying into another library).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exported {
    pub model: String,
    /// (seconds, f16 vector bytes, base64).
    pub frames: Vec<(f64, String)>,
}

/// The clip index of one library (SQLite: `clips` says a clip is done, `frames` holds its vectors).
pub struct ClipIndex {
    conn: rusqlite::Connection,
    root: PathBuf,
}

impl ClipIndex {
    pub fn open(library: &Path) -> Result<ClipIndex> {
        let dir = library.join(crate::library::STATE_DIR);
        std::fs::create_dir_all(&dir)?;
        let conn = open_db(&dir, FILE)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS clips (rel TEXT PRIMARY KEY, size INTEGER, mtime INTEGER, model TEXT, frames INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS frames (rel TEXT NOT NULL, t REAL NOT NULL, vec BLOB NOT NULL, PRIMARY KEY (rel, t));",
        )?;
        Ok(ClipIndex { conn, root: library.to_path_buf() })
    }

    /// Only where the library already has one (the registry's side never creates it).
    pub fn existing(library: &Path) -> Option<ClipIndex> {
        library.join(crate::library::STATE_DIR).join(FILE).is_file().then(|| ClipIndex::open(library).ok()).flatten()
    }

    fn rel(&self, p: &Path) -> String {
        let r = p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy();
        if cfg!(windows) { r.replace('\\', "/") } else { r.into_owned() }
    }

    /// Nothing left to do for this clip as it is now (same size and time, this model): indexed, or
    /// known not to decode (tried again once the file changes).
    pub fn done(&self, p: &Path) -> bool {
        let (size, mt) = file_stamp(p);
        self.conn
            .query_row(
                "SELECT 1 FROM clips WHERE rel = ?1 AND size = ?2 AND mtime = ?3 AND model = ?4",
                rusqlite::params![self.rel(p), size, mt, EMBED_VERSION],
                |_| Ok(()),
            )
            .is_ok()
    }

    /// A clip's frames (seconds, unit vector), all at once; none: it couldn't be read.
    pub fn put(&self, p: &Path, frames: &[(f64, Vec<f32>)]) -> Result<()> {
        let rel = self.rel(p);
        let (size, mt) = file_stamp(p);
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM frames WHERE rel = ?1", [&rel])?;
        let mut n = 0;
        for (t, v) in frames {
            if v.len() != DIM || !v.iter().all(|x| x.is_finite()) || !t.is_finite() {
                continue;
            }
            tx.execute("INSERT OR REPLACE INTO frames (rel, t, vec) VALUES (?1, ?2, ?3)", rusqlite::params![rel, t, enc(v)])?;
            n += 1;
        }
        tx.execute(
            "INSERT OR REPLACE INTO clips (rel, size, mtime, model, frames) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![rel, size, mt, EMBED_VERSION, n],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// A clip's stored frames, in time order.
    pub fn frames(&self, rel: &str) -> Vec<(f64, Vec<f32>)> {
        let Ok(mut st) = self.conn.prepare("SELECT t, vec FROM frames WHERE rel = ?1 ORDER BY t") else { return vec![] };
        st.query_map([rel], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map(|rows| rows.flatten().filter_map(|(t, b)| Some((t, dec(&b)?))).collect())
            .unwrap_or_default()
    }

    /// Clips with at least one frame from this model (searchable).
    pub fn count(&self) -> usize {
        self.conn
            .query_row("SELECT count(*) FROM clips WHERE model = ?1 AND frames > 0", [EMBED_VERSION], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }

    /// The clips whose best frame scores at least `min` against any of `vectors`, best first, at
    /// most `k`, each with that frame's time (ties: the earlier moment).
    pub fn search(&self, vectors: &[Vec<f32>], k: usize, min: f32) -> Result<Vec<ClipHit>> {
        let mut best: HashMap<String, (f32, f64)> = HashMap::new();
        let mut st = self
            .conn
            .prepare("SELECT f.rel, f.t, f.vec FROM frames f JOIN clips c ON c.rel = f.rel WHERE c.model = ?1 ORDER BY f.rel, f.t")?;
        let rows = st.query_map([EMBED_VERSION], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, Vec<u8>>(2)?)))?;
        for (rel, t, b) in rows.flatten() {
            let Some(v) = dec(&b) else { continue };
            let s = vectors.iter().map(|w| search::dot(w, &v)).fold(f32::NEG_INFINITY, f32::max);
            if s < min {
                continue;
            }
            match best.get_mut(&rel) {
                Some(e) if s <= e.0 => {}
                Some(e) => *e = (s, t),
                None => {
                    best.insert(rel, (s, t));
                }
            }
        }
        let mut out: Vec<ClipHit> = best.into_iter().map(|(rel, (score, at))| ClipHit { rel, at, score }).collect();
        out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.rel.cmp(&b.rel)));
        out.truncate(k);
        Ok(out)
    }

    /// The vector of one stored frame.
    pub fn frame(&self, rel: &str, t: f64) -> Option<Vec<f32>> {
        let b: Vec<u8> =
            self.conn.query_row("SELECT vec FROM frames WHERE rel = ?1 AND t = ?2", rusqlite::params![rel, t], |r| r.get(0)).ok()?;
        dec(&b)
    }

    /// Forget clips no longer in the library and rows from another model build (only while the
    /// library is plugged in, so an unplugged drive never empties the index). All or nothing.
    pub fn prune(&self) -> Result<usize> {
        if !self.root.join(crate::library::STATE_DIR).is_dir() {
            return Ok(0);
        }
        let rels = self.rels()?;
        let gone: Vec<&String> = rels.iter().filter(|r| !self.root.join(r.as_str()).exists()).collect();
        let tx = self.conn.unchecked_transaction()?;
        let old: Vec<String> = {
            let mut st = tx.prepare("SELECT rel FROM clips WHERE model IS NOT ?1")?;
            st.query_map([EMBED_VERSION], |r| r.get(0))?.flatten().collect()
        };
        let mut n = 0;
        for r in old.iter().chain(gone) {
            tx.execute("DELETE FROM frames WHERE rel = ?1", [r])?;
            n += tx.execute("DELETE FROM clips WHERE rel = ?1", [r])?;
        }
        tx.commit()?;
        Ok(n)
    }

    // ---------- the photo-state registry's side (`photo_state::ClipIndex`) ----------

    /// Every clip with a row.
    pub fn rels(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT rel FROM clips")?;
        Ok(st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Rows follow their clips (`old → new`, applied together, so swaps work); a row already at a
    /// new path is replaced. A moved clip there with the stored size takes the file's time now (a
    /// move doesn't change content), so it isn't indexed again.
    pub fn rekey(&self, pairs: &[(String, String)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (old, new) in pairs {
            for table in ["clips", "frames"] {
                tx.execute(&format!("UPDATE {table} SET rel = char(1) || ?2 WHERE rel = ?1"), rusqlite::params![old, new])?;
            }
        }
        for (_, new) in pairs {
            for table in ["clips", "frames"] {
                tx.execute(&format!("DELETE FROM {table} WHERE rel = ?1"), [new])?;
                tx.execute(&format!("UPDATE {table} SET rel = ?1 WHERE rel = char(1) || ?1"), [new])?;
            }
            let (size, mt) = file_stamp(&self.root.join(new));
            tx.execute("UPDATE clips SET mtime = ?3 WHERE rel = ?1 AND size = ?2", rusqlite::params![new, size, mt])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn forget(&self, rels: &[String]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for r in rels {
            tx.execute("DELETE FROM frames WHERE rel = ?1", [r])?;
            tx.execute("DELETE FROM clips WHERE rel = ?1", [r])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A clip's frames as they travel: only an indexed clip of this model build.
    pub fn export_clip(&self, rel: &str) -> Option<Exported> {
        let (model, n): (String, i64) =
            self.conn.query_row("SELECT model, frames FROM clips WHERE rel = ?1", [rel], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
        if model != EMBED_VERSION || n == 0 {
            return None;
        }
        let frames = self.frames(rel).into_iter().map(|(t, v)| (t, crate::photo_state::b64::encode(&enc(&v)))).collect();
        Some(Exported { model, frames })
    }

    /// Take in frames that travelled with their clip (now at `rel`): only for this model build,
    /// whole vectors, and when this library has nothing for it yet. Returns whether it was added.
    pub fn import_clip(&self, rel: &str, e: &Exported) -> Result<bool> {
        if e.model != EMBED_VERSION || e.frames.is_empty() {
            return Ok(false);
        }
        let exists = self.conn.query_row("SELECT 1 FROM clips WHERE rel = ?1", [rel], |_| Ok(())).is_ok();
        if exists {
            return Ok(false);
        }
        let frames: Vec<(f64, Vec<f32>)> =
            e.frames.iter().filter_map(|(t, b)| Some((*t, dec(&crate::photo_state::b64::decode(b)?)?))).collect();
        if frames.len() != e.frames.len() {
            return Ok(false); // a damaged bundle: index the clip here instead
        }
        self.put(&self.root.join(rel), &frames)?;
        Ok(true)
    }
}

/// A phrase's text vector against the clips: best first, at most `k`, each at least a 0.1% match.
pub fn search_text_clips(idx: &ClipIndex, text: &[f32], k: usize) -> Result<Vec<ClipHit>> {
    idx.search(&[text.to_vec()], k, cos_for_p(0.001))
}

/// Clips carrying a shown tag (the search without a text encoder): the best frame for the tag must
/// also be described by it. Returns hits with the tag's probability as the score, best first.
pub fn search_tag_clips(idx: &ClipIndex, tagger: &Tagger, shown: &str, k: usize) -> Result<Vec<ClipHit>> {
    let vectors = tagger.vectors_for(shown);
    if vectors.is_empty() {
        return Ok(vec![]);
    }
    let mut out = vec![];
    for h in idx.search(&vectors, (k * 4).max(64), cos_for_p(0.004))? {
        let Some(v) = idx.frame(&h.rel, h.at) else { continue };
        if let Some(t) = tagger.describe(&v).into_iter().find(|t| t.tag == shown) {
            out.push(ClipHit { score: t.p, ..h });
        }
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.rel.cmp(&b.rel)));
    out.truncate(k);
    Ok(out)
}

// ---------- indexing ----------

/// Every video file in a library, newest day folders first.
pub fn library_clips(library: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(library)
        .min_depth(1)
        .max_depth(4)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !crate::library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_file() && crate::media::classify(e.path()) == Some(crate::media::Kind::Video))
        .map(|e| e.into_path())
        .collect();
    out.sort();
    out.reverse();
    out
}

/// Embeds frames already at the model's size (`SIZE`×`SIZE` RGB). The real one is [`Embedder`];
/// tests (and the UI test, `SIFTSHOT_TEST_CLIP_FRAMES`) use stand-ins.
pub trait FrameEmbedder {
    fn embed_frames(&mut self, frames: &[Vec<u8>]) -> Result<Vec<Option<Vec<f32>>>>;
}

impl FrameEmbedder for Embedder {
    fn embed_frames(&mut self, frames: &[Vec<u8>]) -> Result<Vec<Option<Vec<f32>>>> {
        self.infer(batch_from_rgb(frames))
    }
}

/// A stand-in for the AI that only sees colour, for the UI test where no model is installed: a
/// mostly red frame embeds as the tag "sunset", anything else as a fixed vector unlike every tag.
/// Searching "sunset" (the tag search) then finds the red part of a clip.
pub struct ColourFrames {
    sunset: Vec<f32>,
    other: Vec<f32>,
}

impl ColourFrames {
    pub fn new() -> Result<ColourFrames> {
        let t = Tagger::load()?;
        let sunset = t.vectors_for("sunset").into_iter().next().context("no sunset tag")?;
        // A fixed pseudo-random unit vector: about orthogonal to every tag (cosine ~0.04).
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut other: Vec<f32> = (0..DIM)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 40) as f32 / (1u64 << 24) as f32 - 0.5
            })
            .collect();
        let l = other.iter().map(|v| v * v).sum::<f32>().sqrt();
        other.iter_mut().for_each(|v| *v /= l);
        // Like a photo of a sunset: a modest cosine with the tag (~0.2), not the tag's own text
        // vector, whose cosine with every related tag would saturate their probabilities alike.
        let mut sunset: Vec<f32> = sunset.iter().zip(&other).map(|(s, o)| 0.2 * s + 0.98 * o).collect();
        let l = sunset.iter().map(|v| v * v).sum::<f32>().sqrt();
        sunset.iter_mut().for_each(|v| *v /= l);
        Ok(ColourFrames { sunset, other })
    }

    /// Mostly red: red well above green and blue on average.
    pub fn red(px: &[u8]) -> bool {
        let n = (px.len() / 3).max(1) as f64;
        let (mut r, mut g, mut b) = (0f64, 0f64, 0f64);
        for c in px.as_chunks::<3>().0 {
            r += c[0] as f64;
            g += c[1] as f64;
            b += c[2] as f64;
        }
        let (r, g, b) = (r / n, g / n, b / n);
        r > g + 60.0 && r > b + 60.0
    }
}

impl FrameEmbedder for ColourFrames {
    fn embed_frames(&mut self, frames: &[Vec<u8>]) -> Result<Vec<Option<Vec<f32>>>> {
        Ok(frames.iter().map(|f| Some(if Self::red(f) { self.sunset.clone() } else { self.other.clone() })).collect())
    }
}

/// ffmpeg for background work: two threads at a low OS priority, no console window on Windows.
fn background_ffmpeg(ff: &Path) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(ff);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
        c.creation_flags(0x0800_0000 | 0x0000_4000);
    }
    c
}

/// Lower a started child's priority (Unix: nice 10). Best effort.
fn lower_priority(_child: &std::process::Child) {
    #[cfg(unix)]
    // SAFETY: setpriority takes plain integers; a failure only leaves the priority as it was.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS as _, _child.id() as _, 10);
    }
}

/// Sample a clip at the model's size: `on_batch` gets up to [`BATCH`] (seconds, pixels) at a time,
/// as ffmpeg decodes (the model runs while ffmpeg decodes the next ones). Returns the frames read,
/// or None when `cancel` stopped it. A clip that can't be decoded (or takes far too long) is an error.
pub fn sample(
    path: &Path,
    duration: f64,
    cancel: &dyn Fn() -> bool,
    mut on_batch: impl FnMut(Vec<(f64, Vec<u8>)>) -> Result<()>,
) -> Result<Option<usize>> {
    use std::io::Read;
    let ff = crate::video::ffmpeg().context("ffmpeg isn't installed")?;
    let (interval, n) = plan(duration);
    let s = SIZE as usize;
    let vf = format!("fps=1/{interval:.4},scale={s}:{s}:in_range=auto:out_range=pc:flags=bilinear,format=rgb24");
    let mut cmd = background_ffmpeg(ff);
    cmd.args(["-nostdin", "-v", "error", "-threads", "2"]);
    // Long clips: keyframes only (a moment within a second or so is close enough to open at).
    if duration > 120.0 {
        cmd.args(["-skip_frame", "nokey"]);
    }
    cmd.arg("-i").arg(path).args(["-map", "0:v:0", "-an", "-vf", &vf, "-frames:v", &n.to_string(), "-f", "rawvideo", "-"]);
    let mut child =
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
    lower_priority(&child);
    let mut out = child.stdout.take().context("no ffmpeg output")?;
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    // A watchdog: a stalled drive or a damaged clip must not hold the indexer forever.
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let limit = std::time::Duration::from_secs_f64(120.0 + duration.max(0.0) * 2.0);
    let dog = {
        let child = child.clone();
        std::thread::spawn(move || {
            if done_rx.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                && let Ok(mut c) = child.lock()
            {
                let _ = c.kill();
                return true;
            }
            false
        })
    };
    let kill = |child: &std::sync::Arc<std::sync::Mutex<std::process::Child>>| {
        if let Ok(mut c) = child.lock() {
            let _ = c.kill();
        }
    };
    let frame = s * s * 3;
    let mut batch = vec![];
    let mut read = 0usize;
    let mut cancelled = false;
    let mut result: Result<()> = Ok(());
    loop {
        if cancel() {
            cancelled = true;
            kill(&child);
            break;
        }
        let mut buf = vec![0u8; frame];
        if out.read_exact(&mut buf).is_err() {
            break;
        }
        batch.push(((read as f64 * interval).min(duration.max(0.0)), buf));
        read += 1;
        if batch.len() == BATCH
            && let Err(e) = on_batch(std::mem::take(&mut batch))
        {
            result = Err(e);
            kill(&child);
            break;
        }
    }
    drop(out);
    let status = child.lock().ok().and_then(|mut c| c.wait().ok());
    let _ = done_tx.send(());
    let timed_out = dog.join().unwrap_or(false);
    result?;
    if cancelled {
        return Ok(None);
    }
    if timed_out {
        bail!("ffmpeg took too long on {}", path.display());
    }
    if !status.is_some_and(|s| s.success()) || read == 0 {
        bail!("ffmpeg couldn't read {}", path.display());
    }
    if !batch.is_empty() {
        on_batch(batch)?;
    }
    Ok(Some(read))
}

/// Index the clips of a library that aren't yet (at most `limit`): frames sampled, embedded, kept.
/// `load` makes the embedder, only when there's something to do. `cancel` stops between batches
/// (the clip in progress is done again next time); `progress(done, total)` after each clip.
/// Without ffmpeg nothing happens (clip search stays off, ADR 0001). Returns the clips indexed.
pub fn index_clips(
    library: &Path,
    limit: Option<usize>,
    load: impl FnOnce() -> Result<Box<dyn FrameEmbedder>>,
    cancel: &dyn Fn() -> bool,
    mut progress: impl FnMut(usize, usize),
) -> Result<usize> {
    if crate::video::ffmpeg().is_none() {
        return Ok(0);
    }
    let state = library.join(crate::library::STATE_DIR);
    std::fs::create_dir_all(&state)?;
    let Some(_held) = crate::util::try_lock_file(&state.join(LOCK))? else {
        bail!("another siftshot is already indexing this library's clips");
    };
    let idx = ClipIndex::open(library)?;
    let _ = idx.prune();
    let mut todo: Vec<PathBuf> = library_clips(library).into_iter().filter(|p| !idx.done(p)).collect();
    if let Some(l) = limit {
        todo.truncate(l);
    }
    if todo.is_empty() {
        return Ok(0);
    }
    let mut emb = load()?;
    let mut done = 0;
    for clip in &todo {
        let duration = crate::video::probe(clip).map(|i| i.duration).unwrap_or(0.0);
        let mut frames: Vec<(f64, Vec<f32>)> = vec![];
        let got = sample(clip, duration, cancel, |batch| {
            let (ts, px): (Vec<f64>, Vec<Vec<u8>>) = batch.into_iter().unzip();
            for (t, v) in ts.into_iter().zip(emb.embed_frames(&px)?) {
                if let Some(v) = v {
                    frames.push((t, v));
                }
            }
            Ok(())
        });
        match got {
            Ok(None) => break, // cancelled: this clip is done again next run
            Ok(Some(_)) => idx.put(clip, &frames)?,
            Err(e) => {
                // Unreadable: remembered (no frames) until the file changes.
                tracing::warn!("siftshot: clip not indexed: {e:#}");
                idx.put(clip, &[])?;
            }
        }
        done += 1;
        progress(done, todo.len());
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(i: usize) -> Vec<f32> {
        let mut v = vec![0f32; DIM];
        v[i] = 1.0;
        v
    }

    fn file(d: &Path, rel: &str) -> PathBuf {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap_or(d)).ok();
        std::fs::write(&p, rel.as_bytes()).ok();
        p
    }

    #[test]
    fn frames_are_planned_every_two_seconds_and_spread_over_long_clips() {
        assert_eq!(plan(6.0), (2.0, 3));
        assert_eq!(plan(0.5), (2.0, 1));
        assert_eq!(plan(0.0), (2.0, 1));
        assert_eq!(plan(f64::NAN), (2.0, 1));
        let (i, n) = plan(3600.0);
        assert_eq!(n, MAX_FRAMES);
        assert!((i - 40.0).abs() < 1e-9, "an hour spreads {MAX_FRAMES} frames: {i}");
    }

    #[test]
    fn a_clip_scores_its_best_frame_and_opens_there() {
        let d = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let idx = ClipIndex::open(d.path()).unwrap_or_else(|e| panic!("{e}"));
        let a = file(d.path(), "2026/2026-11-08/C0001.MP4");
        let b = file(d.path(), "2026/2026-11-08/C0002.MP4");
        idx.put(&a, &[(0.0, unit(0)), (2.0, unit(1)), (4.0, unit(2))]).unwrap_or_else(|e| panic!("{e}"));
        idx.put(&b, &[(0.0, unit(3))]).unwrap_or_else(|e| panic!("{e}"));
        assert!(idx.done(&a) && idx.done(&b));
        assert_eq!(idx.count(), 2);
        let hits = idx.search(&[unit(1)], 10, 0.5).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(hits, vec![ClipHit { rel: "2026/2026-11-08/C0001.MP4".into(), at: 2.0, score: 1.0 }]);
        // A changed clip is indexed again; an unreadable one is done without frames.
        std::fs::write(&b, b"re-copied and longer").unwrap_or_else(|e| panic!("{e}"));
        assert!(!idx.done(&b));
        idx.put(&b, &[]).unwrap_or_else(|e| panic!("{e}"));
        assert!(idx.done(&b));
        assert_eq!(idx.count(), 1);
    }

    #[test]
    fn clip_frames_follow_moves_travel_and_are_forgotten() {
        let d = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let idx = ClipIndex::open(d.path()).unwrap_or_else(|e| panic!("{e}"));
        let a = file(d.path(), "day/C1.MP4");
        idx.put(&a, &[(0.0, unit(0)), (2.0, unit(5))]).unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(d.path().join("day beach")).ok();
        std::fs::rename(&a, d.path().join("day beach/C1.MP4")).ok();
        idx.rekey(&[("day/C1.MP4".into(), "day beach/C1.MP4".into())]).unwrap_or_else(|e| panic!("{e}"));
        assert!(idx.done(&d.path().join("day beach/C1.MP4")), "a move isn't indexed again");
        assert_eq!(idx.frames("day beach/C1.MP4").len(), 2);
        assert!(idx.frames("day/C1.MP4").is_empty());
        // Travels to another library, never over what's there.
        let e = idx.export_clip("day beach/C1.MP4").unwrap_or_else(|| panic!("exported"));
        let d2 = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        file(d2.path(), "x/C1.MP4");
        let idx2 = ClipIndex::open(d2.path()).unwrap_or_else(|e| panic!("{e}"));
        assert!(idx2.import_clip("x/C1.MP4", &e).unwrap_or_else(|e| panic!("{e}")));
        assert!(!idx2.import_clip("x/C1.MP4", &e).unwrap_or_else(|e| panic!("{e}")));
        assert_eq!(idx2.search(&[unit(5)], 5, 0.5).unwrap_or_else(|e| panic!("{e}"))[0].at, 2.0);
        idx.forget(&["day beach/C1.MP4".into()]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(idx.count(), 0);
        assert!(idx.frames("day beach/C1.MP4").is_empty());
    }

    #[test]
    fn prune_drops_clips_that_are_gone() {
        let d = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let idx = ClipIndex::open(d.path()).unwrap_or_else(|e| panic!("{e}"));
        let a = file(d.path(), "day/C1.MP4");
        let b = file(d.path(), "day/C2.MP4");
        idx.put(&a, &[(0.0, unit(0))]).unwrap_or_else(|e| panic!("{e}"));
        idx.put(&b, &[(0.0, unit(1))]).unwrap_or_else(|e| panic!("{e}"));
        std::fs::remove_file(&b).ok();
        assert_eq!(idx.prune().unwrap_or_else(|e| panic!("{e}")), 1);
        assert_eq!(idx.rels().unwrap_or_default(), vec!["day/C1.MP4".to_string()]);
    }

    /// Stand-in embedder: red frames are unit(0), others unit(1).
    struct Red;
    impl FrameEmbedder for Red {
        fn embed_frames(&mut self, frames: &[Vec<u8>]) -> Result<Vec<Option<Vec<f32>>>> {
            Ok(frames.iter().map(|f| Some(unit(if ColourFrames::red(f) { 0 } else { 1 }))).collect())
        }
    }

    /// Real ffmpeg on a clip that turns red after 3 s: the red moment is found and opens at 4 s;
    /// a second run has nothing to do; a cancelled run writes nothing (resumes later).
    #[test]
    fn index_finds_the_moment_in_a_real_clip() {
        if crate::video::ffmpeg().is_none() || std::process::Command::new("ffmpeg").arg("-version").output().is_err() {
            return eprintln!("skipped: no ffmpeg to make or read the test clip");
        }
        let d = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(d.path().join(".siftshot/..").join("2026/2026-10-30")).ok();
        let clip = d.path().join("2026/2026-10-30/C0001.MP4");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=c=blue:size=320x180:rate=25:duration=6"])
            .args(["-vf", "drawbox=enable='gte(t,3)':x=0:y=0:w=iw:h=ih:color=red:t=fill", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&clip)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return eprintln!("skipped: this ffmpeg can't encode H.264");
        }
        // Cancelled before the first frame: nothing written.
        let n = index_clips(d.path(), None, || Ok(Box::new(Red)), &|| true, |_, _| {}).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(n, 0);
        assert!(!ClipIndex::open(d.path()).unwrap_or_else(|e| panic!("{e}")).done(&clip));
        let mut seen = vec![];
        let n = index_clips(d.path(), None, || Ok(Box::new(Red)), &|| false, |a, b| seen.push((a, b))).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((n, seen), (1, vec![(1, 1)]));
        let idx = ClipIndex::open(d.path()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(idx.frames("2026/2026-10-30/C0001.MP4").iter().map(|f| f.0).collect::<Vec<_>>(), [0.0, 2.0, 4.0]);
        let hit = idx.search(&[unit(0)], 5, 0.5).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].at, 4.0, "opens at the first red frame");
        let again = index_clips(d.path(), None, || panic!("no model needed"), &|| false, |_, _| {}).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(again, 0);
    }

    #[test]
    fn the_colour_stand_in_makes_red_frames_findable_by_the_sunset_tag() {
        let Ok(mut c) = ColourFrames::new() else { return eprintln!("skipped: no tag vocabulary") };
        let s = SIZE as usize;
        let red: Vec<u8> = [220u8, 30, 20].repeat(s * s);
        let grey: Vec<u8> = [120u8, 120, 120].repeat(s * s);
        let v = c.embed_frames(&[grey, red]).unwrap_or_else(|e| panic!("{e}"));
        let d = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let idx = ClipIndex::open(d.path()).unwrap_or_else(|e| panic!("{e}"));
        let a = file(d.path(), "day/C1.MP4");
        let b = file(d.path(), "day/C2.MP4");
        let (Some(g), Some(r)) = (v[0].clone(), v[1].clone()) else { panic!("embedded") };
        idx.put(&a, &[(0.0, g.clone()), (4.0, r)]).unwrap_or_else(|e| panic!("{e}"));
        idx.put(&b, &[(0.0, g)]).unwrap_or_else(|e| panic!("{e}"));
        let t = Tagger::load().unwrap_or_else(|e| panic!("{e}"));
        let hits = search_tag_clips(&idx, &t, "sunset", 10).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(hits.iter().map(|h| (h.rel.as_str(), h.at)).collect::<Vec<_>>(), [("day/C1.MP4", 4.0)]);
    }
}
