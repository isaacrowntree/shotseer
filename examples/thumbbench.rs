//! thumbbench: the thumbnail server (`shotseer::thumbs`, stream H) against the one it replaced, on a
//! perfcard fixture, without the app.
//!
//! ```text
//! thumbbench <dir with ARWs> [--mode new|baseline] [--shots N] [--only grid,scroll,loupe_busy,loupe,rss] [--json out.json]
//! ```
//! `baseline` is the old server, reproduced: one FIFO channel, every size rendered (decode, fit, JPEG q82,
//! 8192 for 100% zoom too), a disk cache keyed by path + size + mtime + width, no memory cache.
//! `new` is `shotseer::thumbs` with the app's lanes, workers (one kept for the loupe), 2 GB cap and 128 MB
//! memory budget. Each scenario starts from an empty cache in a temp folder. Scenarios:
//! - `grid`: N tiles at 400 px, all queued at once: thumbnails/s and first-tile latency.
//! - `scroll`: 960 tiles requested as a fast scroll does, the view stops on the last 60: time until those
//!   60 are on screen.
//! - `loupe_busy`: a grid of 500 tiles is filling when the loupe opens a 2560 px frame: its latency.
//! - `loupe`: 200 frames at 2560 px, then the same again (from the caches): per-frame ms; zoom to 100% ×20.
//! - `rss`: peak memory after grid + loupe over all N shots (run with `--shots 10000` for the 10k day).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
#[path = "perfkit/mod.rs"]
mod perfkit;

use shotseer::thumbs::{Class, LANE_CAPS, Queue, Thumbs};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};

type Done = Sender<(usize, f64, bool)>; // (request id, ms since t0, served)

/// One server: `ask(id, path, w, class)`; answers go to the `Done` channel.
trait Server: Send + Sync {
    fn ask(&self, id: usize, path: PathBuf, w: u32, class: Class);
}

// ------------------------------------------------ baseline (the server before stream H)

struct Baseline {
    tx: Mutex<Sender<(usize, PathBuf, u32)>>,
}

fn baseline_cache_file(root: &Path, path: &Path, w: u32) -> Option<PathBuf> {
    let md = std::fs::metadata(path).ok()?;
    let mt = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let key = blake3::hash(format!("v3|{}|{}|{}|{}", path.display(), md.len(), mt, w).as_bytes()).to_hex();
    Some(root.join(&key[..2]).join(format!("{}.jpg", &key[..32])))
}

fn baseline_thumbnail(root: &Path, path: &Path, w: u32) -> Option<Vec<u8>> {
    let cache = baseline_cache_file(root, path, w);
    if let Some(c) = &cache
        && let Ok(b) = std::fs::read(c)
    {
        return Some(b);
    }
    let out = shotseer::thumbs::render(path, w)?;
    if let Some(c) = cache {
        let _ = std::fs::create_dir_all(c.parent().unwrap());
        let _ = std::fs::write(c, &out);
    }
    Some(out)
}

impl Baseline {
    fn start(root: PathBuf, workers: usize, done: Done, t0: Instant) -> Self {
        let (tx, rx) = channel::<(usize, PathBuf, u32)>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..workers {
            let (rx, done, root) = (rx.clone(), done.clone(), root.clone());
            std::thread::spawn(move || {
                loop {
                    let job = rx.lock().unwrap().recv();
                    let Ok((id, p, w)) = job else { break };
                    let ok = baseline_thumbnail(&root, &p, w).is_some();
                    let _ = done.send((id, t0.elapsed().as_secs_f64() * 1e3, ok));
                }
            });
        }
        Baseline { tx: Mutex::new(tx) }
    }
}

impl Server for Baseline {
    fn ask(&self, id: usize, path: PathBuf, w: u32, _: Class) {
        let _ = self.tx.lock().unwrap().send((id, path, w));
    }
}

// ------------------------------------------------ new (shotseer::thumbs, as app/src/thumbs.rs runs it)

struct New {
    q: Arc<Queue<(usize, u32, PathBuf)>>,
    done: Done,
    t0: Instant,
}

impl New {
    fn start(t: Arc<Thumbs>, workers: usize, done: Done, t0: Instant) -> Self {
        let q: Arc<Queue<(usize, u32, PathBuf)>> = Arc::new(Queue::new(LANE_CAPS));
        for i in 0..=workers {
            let (q, t, done) = (q.clone(), t.clone(), done.clone());
            let upto = if i == workers { Class::Prefetch } else { Class::Grid };
            std::thread::spawn(move || {
                loop {
                    let (_, (id, w, p)) = q.pop_upto(upto);
                    let ok = t.get(&p, w).is_some();
                    let _ = done.send((id, t0.elapsed().as_secs_f64() * 1e3, ok));
                }
            });
        }
        New { q, done, t0 }
    }
}

impl Server for New {
    fn ask(&self, id: usize, path: PathBuf, w: u32, class: Class) {
        for (gone, _, _) in self.q.push(class, path.clone(), (id, w, path)) {
            let _ = self.done.send((gone, self.t0.elapsed().as_secs_f64() * 1e3, false));
        }
    }
}

// ------------------------------------------------ scenarios

struct Rig {
    server: Box<dyn Server>,
    rx: std::sync::mpsc::Receiver<(usize, f64, bool)>,
    t0: Instant,
    thumbs: Option<Arc<Thumbs>>,
    /// Every answer so far (an id asked again is taken out first).
    seen: std::cell::RefCell<std::collections::HashMap<usize, (f64, bool)>>,
    _dir: tempfile::TempDir,
}

fn workers() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8)
}

fn rig(mode: &str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = channel();
    let t0 = Instant::now();
    let (server, thumbs): (Box<dyn Server>, _) = if mode == "baseline" {
        (Box::new(Baseline::start(dir.path().to_path_buf(), workers(), tx, t0)), None)
    } else {
        let t = Arc::new(Thumbs::open(dir.path(), shotseer::thumbs::DEFAULT_CAP_MB << 20, shotseer::thumbs::DEFAULT_MEM_MB << 20));
        (Box::new(New::start(t.clone(), workers(), tx, t0)), Some(t))
    };
    Rig { server, rx, t0, thumbs, seen: Default::default(), _dir: dir }
}

impl Rig {
    fn now(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() * 1e3
    }
    fn ask(&self, id: usize, p: PathBuf, w: u32, c: Class) {
        self.seen.borrow_mut().remove(&id);
        self.server.ask(id, p, w, c);
    }
    /// Wait until every id in `ids` is answered; returns id → (ms, served).
    fn wait(&self, ids: &[usize]) -> std::collections::HashMap<usize, (f64, bool)> {
        while !ids.iter().all(|i| self.seen.borrow().contains_key(i)) {
            let (id, ms, ok) = self.rx.recv().unwrap();
            self.seen.borrow_mut().insert(id, (ms, ok));
        }
        let seen = self.seen.borrow();
        ids.iter().map(|i| (*i, seen[i])).collect()
    }
    /// One request, waited for alone: ms.
    fn one(&self, id: usize, p: &Path, w: u32, c: Class) -> f64 {
        let t = self.now();
        self.ask(id, p.to_path_buf(), w, c);
        self.wait(&[id])[&id].0 - t
    }
}

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let json = perfkit::json_arg(&mut a);
    let mode = perfkit::opt(&mut a, "--mode").unwrap_or_else(|| "new".into());
    let only = perfkit::opt(&mut a, "--only").unwrap_or_else(|| "grid,scroll,loupe_busy,loupe,rss".into());
    let on = |s: &str| only.split(',').any(|o| o == s);
    let n: usize = perfkit::opt(&mut a, "--shots").and_then(|v| v.parse().ok()).unwrap_or(2000);
    let root = PathBuf::from(a.first().expect("usage: thumbbench <dir> [--mode new|baseline] [--shots N] [--json f]"));
    let mut shots: Vec<PathBuf> =
        walk(&root).into_iter().filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("arw"))).collect();
    shots.sort();
    shots.truncate(n);
    assert!(shots.len() >= 1000, "need at least 1,000 ARWs under {}", root.display());
    let n = shots.len();
    eprintln!("thumbbench {mode}: {n} shots, {} workers", workers());
    let mut out = serde_json::Map::new();
    let mut put = |k: &str, v: serde_json::Value| {
        eprintln!("  {k}: {v}");
        out.insert(k.into(), v);
    };

    // grid: everything at once (a 400 px tile each)
    if on("grid") {
        let r = rig(&mode);
        let t = r.now();
        for (i, p) in shots.iter().enumerate() {
            r.ask(i, p.clone(), 400, Class::Grid);
        }
        let ids: Vec<usize> = (0..n).collect();
        // New mode drops what overflows its lane; those come back unserved and are asked again, as the
        // lazy tile does when it's in view again.
        let mut got = r.wait(&ids);
        loop {
            let again: Vec<usize> = ids.iter().copied().filter(|i| !got[i].1).collect();
            if again.is_empty() {
                break;
            }
            for chunk in again.chunks(300) {
                for &i in chunk {
                    r.ask(i, shots[i].clone(), 400, Class::Grid);
                }
                got.extend(r.wait(chunk));
            }
        }
        let first = got.values().map(|v| v.0).fold(f64::MAX, f64::min) - t;
        let last = got.values().map(|v| v.0).fold(0.0, f64::max) - t;
        put("grid_thumbs_per_s", (n as f64 / (last / 1e3)).into());
        put("grid_first_ms", first.into());
        put("grid_all_ms", last.into());
    }
    // scroll: 960 requested in order, the last 60 are what's on screen
    if on("scroll") {
        let r = rig(&mode);
        let t = r.now();
        for (i, p) in shots.iter().take(960).enumerate() {
            r.ask(i, p.clone(), 400, Class::Grid);
        }
        let vis: Vec<usize> = (900..960).collect();
        let got = r.wait(&vis);
        let seen: Vec<f64> = vis.iter().map(|i| got[i].0 - t).collect();
        put("scroll_visible_ms", seen.iter().copied().fold(0.0, f64::max).into());
        put("scroll_first_visible_ms", seen.iter().copied().fold(f64::MAX, f64::min).into());
        r.wait(&(0..900).collect::<Vec<_>>()); // idle before the next scenario
    }
    // loupe_busy: the loupe opens while 500 tiles are queued
    if on("loupe_busy") {
        let r = rig(&mode);
        for (i, p) in shots.iter().take(500).enumerate() {
            r.ask(i, p.clone(), 400, Class::Grid);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        let ms = r.one(10_000, &shots[700], 2560, Class::View);
        put("loupe_open_while_grid_fills_ms", ms.into());
        r.wait(&(0..500).collect::<Vec<_>>());
    }
    // loupe: 200 frames cold, then again; zoom
    if on("loupe") {
        let r = rig(&mode);
        let frames = &shots[..200.min(n)];
        let cold: Vec<f64> = frames.iter().enumerate().map(|(i, p)| r.one(i, p, 2560, Class::View)).collect();
        let warm: Vec<f64> = frames.iter().enumerate().map(|(i, p)| r.one(1000 + i, p, 2560, Class::View)).collect();
        let back: Vec<f64> = frames.iter().enumerate().rev().take(50).map(|(i, p)| r.one(2000 + i, p, 2560, Class::View)).collect();
        let zoom: Vec<f64> = frames.iter().take(20).enumerate().map(|(i, p)| r.one(3000 + i, p, 8192, Class::View)).collect();
        put("loupe_cold_ms", serde_json::to_value(perfkit::stats(&cold)).unwrap());
        put("loupe_next_cached_ms", serde_json::to_value(perfkit::stats(&warm)).unwrap());
        put("loupe_prev_cached_ms", serde_json::to_value(perfkit::stats(&back)).unwrap());
        put("zoom_100_ms", serde_json::to_value(perfkit::stats(&zoom)).unwrap());
        if let Some(t) = &r.thumbs {
            put("mem_cache_mb", (t.mem.bytes() as f64 / 1e6).into());
        }
    }
    // rss: a grid over every shot plus the loupe through 500 frames, one rig
    if on("rss") {
        let r = rig(&mode);
        for (i, p) in shots.iter().enumerate() {
            r.ask(i, p.clone(), 400, Class::Grid);
            if i % 300 == 299 {
                r.wait(&((i - 299)..=i).collect::<Vec<_>>());
            }
        }
        put("rss_after_grid_mb", perfkit::rss_mb().into());
        for (i, p) in shots.iter().take(500).enumerate() {
            r.one(100_000 + i, p, 2560, Class::View);
        }
        put("rss_now_mb", perfkit::rss_mb().into());
        put("rss_peak_mb", perfkit::peak_rss_mb().into());
        if let Some(t) = &r.thumbs {
            put("disk_cache_mb", (t.disk_bytes() as f64 / 1e6).into());
            put("mem_cache_mb_after", (t.mem.bytes() as f64 / 1e6).into());
        }
    }
    let mut res = serde_json::Map::new();
    res.insert("mode".into(), mode.clone().into());
    res.insert("shots".into(), n.into());
    res.insert("workers".into(), workers().into());
    res.insert("metrics".into(), out.into());
    let s = serde_json::to_string_pretty(&serde_json::Value::Object(res)).unwrap();
    println!("{s}");
    if let Some(j) = json {
        std::fs::write(j, s).unwrap();
    }
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
    }
    out
}
