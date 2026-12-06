//! BiRefNet-portrait's cut-out (ADR 0033), from the `person-cutout` component: a Python worker
//! (`assets/masks/birefnet_worker.py`, PyTorch on the Apple GPU, CUDA or the CPU) kept loaded
//! while there's work and spoken to in JSON lines, so the model loads once a session (3.4 s), not
//! once a photo (each then takes about a second on an M3 Pro).
//!
//! Cut-outs are kept by content (the picture's own pixels) in `<cache>/shotseer/masks/cutout-v1`.
//! In the app ([`super::work_in_background`]) a missing one is queued, newest first, and
//! [`super::on_landed`] says when it's there; elsewhere (the CLI, examples) it's made on the spot.
//!
//! `SHOTSEER_TEST_MASK_WORKER` (a JSON list: program and arguments) runs another worker instead of
//! the component's, `shotseer tools fake-masks` in the tests: no model, no download.

use anyhow::{Context, Result, anyhow, bail};
use image::{GrayImage, RgbImage};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// The component's id.
pub const COMPONENT: &str = "person-cutout";
/// The weights: BiRefNet-portrait (MIT) at a pinned revision, checked by SHA-256 (as clean-backdrop's).
pub const WEIGHTS_URL: &str =
    "https://huggingface.co/ZhengPeng7/BiRefNet-portrait/resolve/b6561965a70070d9143fd9e558f6ca3c481510db/model.safetensors";
pub const WEIGHTS_SHA256: &str = "4a4eb3a5469b75f0cccaec6772c22fc30e6c12ed429c2c0ba71b43e3d8d97182";
pub const WEIGHTS_BYTES: u64 = 884_878_856;
pub const WEIGHTS_FILE: &str = "birefnet-portrait.safetensors";
pub const WORKER_FILE: &str = "birefnet_worker.py";
pub const MODEL_FILE: &str = "birefnet_torch.py";
/// The Python packages, pinned (as `assets/masks/requirements/requirements.in` lists them).
pub const PACKAGES: &[&str] = &["torch==2.15.0", "torchvision==0.29.2", "numpy==2.5.5", "pillow==13.0.0"];
/// The packages and every dependency of theirs, locked with their hashes per platform and committed,
/// so an install gets exactly these wheels (`uv pip install --require-hashes`). After changing
/// [`PACKAGES`] (and `requirements.in`), regenerate all three in `assets/masks/requirements`:
///
/// ```sh
/// MACOSX_DEPLOYMENT_TARGET=14.0 uv pip compile requirements.in --generate-hashes --python-version 3.12 \
///     --python-platform aarch64-apple-darwin --no-header --quiet -o macos-arm64.txt
/// uv pip compile requirements.in --generate-hashes --python-version 3.12 \
///     --python-platform x86_64-unknown-linux-gnu --no-header --quiet -o linux-x86_64.txt
/// uv pip compile requirements.in --generate-hashes --python-version 3.12 \
///     --python-platform x86_64-pc-windows-msvc --no-header --quiet -o windows-x86_64.txt
/// ```
pub const LOCKED: &[(&str, &str)] = &[
    ("macos-arm64", include_str!("../../assets/masks/requirements/macos-arm64.txt")),
    ("linux-x86_64", include_str!("../../assets/masks/requirements/linux-x86_64.txt")),
    ("windows-x86_64", include_str!("../../assets/masks/requirements/windows-x86_64.txt")),
];
/// The Python the packages are locked for (uv's own build).
pub const PYTHON: &str = "3.12";

/// This machine's locked requirements, if there are some for it.
fn locked() -> Option<&'static str> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        ("linux", "x86_64") => "linux-x86_64",
        ("windows", "x86_64") => "windows-x86_64",
        _ => return None,
    };
    LOCKED.iter().find(|(p, _)| *p == platform).map(|(_, t)| *t)
}
/// The packages' rough download size (torch for Apple silicon, torchvision, numpy, Pillow).
pub const PACKAGES_BYTES: u64 = 180_000_000;
/// What's installed, as the components list shows it (bump with the weights or the packages).
pub const VERSION: &str = "1 (BiRefNet-portrait b656196, torch 2.15.0)";
pub const WORKER_PY: &str = include_str!("../../assets/masks/birefnet_worker.py");
pub const MODEL_PY: &str = include_str!("../../assets/masks/birefnet_torch.py");
/// The cache's version: bump when a cut-out would come out differently.
const CACHE: u32 = 1;
/// A worker with nothing to do for this long is stopped (it holds about 2 GB).
const IDLE: Duration = Duration::from_secs(600);
/// Loading the model, the first time on a machine (Metal compiles its kernels), can take a while.
const READY_WITHIN: Duration = Duration::from_secs(240);
const ANSWER_WITHIN: Duration = Duration::from_secs(120);
/// After a worker fails to start, it isn't tried again for this long.
const RETRY_AFTER: Duration = Duration::from_secs(600);

/// The worker's command line, if there's one to run: the test's, else the installed component's.
fn command() -> Option<Vec<std::ffi::OsString>> {
    if let Ok(j) = std::env::var("SHOTSEER_TEST_MASK_WORKER") {
        let v: Vec<String> = serde_json::from_str(&j).ok()?;
        return (!v.is_empty()).then(|| v.into_iter().map(Into::into).collect());
    }
    crate::components::installed(COMPONENT)?;
    let dir = crate::components::dir(COMPONENT);
    let python = managed_python()?;
    Some(vec![python.into(), "-I".into(), dir.join(WORKER_FILE).into(), "--weights".into(), dir.join(WEIGHTS_FILE).into()])
}

/// Installed (or a test worker set): cut-outs can be made.
pub fn available() -> bool {
    std::env::var_os("SHOTSEER_TEST_MASK_WORKER").is_some() || crate::components::installed(COMPONENT).is_some()
}

/// What's in use, for cache keys of what's made from cut-outs: the installed version, `test` under
/// a test worker, `none`.
pub fn tag() -> String {
    if std::env::var_os("SHOTSEER_TEST_MASK_WORKER").is_some() {
        return "test".into();
    }
    crate::components::installed(COMPONENT).map_or_else(|| "none".into(), |i| i.version)
}

/// uv's own Python (`uv python find`), as the component was installed with.
fn managed_python() -> Option<PathBuf> {
    static FOUND: Mutex<Option<PathBuf>> = Mutex::new(None);
    if let Some(p) = FOUND.lock().unwrap_or_else(|p| p.into_inner()).clone().filter(|p| p.is_file()) {
        return Some(p);
    }
    let uv = crate::components::uv_path()?;
    let mut c = Command::new(uv);
    c.args(["python", "find", PYTHON]).stdin(Stdio::null()).stderr(Stdio::null());
    uv_env(&mut c);
    let out = c.output().ok().filter(|o| o.status.success())?;
    let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    p.is_file().then(|| {
        *FOUND.lock().unwrap_or_else(|p| p.into_inner()) = Some(p.clone());
        p
    })
}

/// uv with its Python and cache inside Shotseer's folders and no user configuration (as the tools'
/// installs, `tools::install`).
pub(crate) fn uv_env(c: &mut Command) {
    let cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("uv");
    c.env("UV_PYTHON_INSTALL_DIR", crate::components::root().join("uv-python"))
        .env("UV_PYTHON_PREFERENCE", "only-managed")
        .env("UV_CACHE_DIR", cache)
        .env("UV_NO_CONFIG", "1")
        .env("UV_NO_PROGRESS", "1")
        .env_remove("VIRTUAL_ENV")
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME");
}

/// Install the Python side into `stage`: uv's Python, the locked packages ([`LOCKED`]) with their hashes in
/// `stage/site`, and the worker's two files. `say` gets a line at a time; `cancelled` stops it.
pub(crate) fn install_python(uv: &Path, stage: &Path, cancelled: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<()> {
    let run = |args: &[&std::ffi::OsStr], say: &mut dyn FnMut(&str)| -> Result<()> {
        let mut c = Command::new(uv);
        c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        uv_env(&mut c);
        let mut child = c.spawn().context("starting uv")?;
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let mut readers = vec![];
        for r in [child.stdout.take().map(|o| Box::new(o) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|e| Box::new(e) as _)]
            .into_iter()
            .flatten()
        {
            let tx = tx.clone();
            readers.push(std::thread::spawn(move || BufReader::new(r).lines().map_while(Result::ok).for_each(|l| drop(tx.send(l)))));
        }
        drop(tx);
        let mut tail = vec![];
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(l) => {
                    say(&l);
                    tail.push(l);
                    if tail.len() > 20 {
                        tail.remove(0);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if cancelled() {
                let _ = child.kill();
            }
        }
        let st = child.wait()?;
        for r in readers {
            let _ = r.join();
        }
        if cancelled() {
            bail!("cancelled");
        }
        if !st.success() {
            bail!("uv failed ({st}): {}", tail.join("\n"));
        }
        Ok(())
    };
    say("Getting Python");
    run(&["python".as_ref(), "install".as_ref(), PYTHON.as_ref()], say)?;
    let lock = locked()
        .ok_or_else(|| anyhow!("person cut-outs have no locked packages for {} {}", std::env::consts::OS, std::env::consts::ARCH))?;
    let (txt, site) = (stage.join("requirements.txt"), stage.join("site"));
    std::fs::write(&txt, lock)?;
    say("Installing PyTorch");
    run(
        &[
            "pip".as_ref(),
            "install".as_ref(),
            "--python".as_ref(),
            PYTHON.as_ref(),
            "--require-hashes".as_ref(),
            "--target".as_ref(),
            site.as_os_str(),
            "-r".as_ref(),
            txt.as_os_str(),
        ],
        say,
    )?;
    std::fs::write(stage.join(WORKER_FILE), WORKER_PY)?;
    std::fs::write(stage.join(MODEL_FILE), MODEL_PY)?;
    Ok(())
}

// ---------- the worker ----------

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next: u64,
    used: Instant,
}

impl Worker {
    fn start() -> Result<Worker> {
        let cmd = command().ok_or_else(|| anyhow!("the person cut-out component isn't installed"))?;
        let mut c = Command::new(&cmd[0]);
        c.args(&cmd[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = c.spawn().with_context(|| format!("starting {}", Path::new(&cmd[0]).display()))?;
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let out = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).for_each(|l| drop(tx.send(l))));
        if let Some(err) = child.stderr.take() {
            // Python's warnings go to the log, not the protocol.
            std::thread::spawn(move || BufReader::new(err).lines().map_while(Result::ok).for_each(|l| tracing::debug!("mask worker: {l}")));
        }
        let mut w = Worker { stdin: child.stdin.take(), child, lines: rx, next: 0, used: Instant::now() };
        let ready = w.read(READY_WITHIN).context("the person cut-out worker didn't start")?;
        if ready.get("ready").and_then(|v| v.as_bool()) != Some(true) {
            bail!(
                "the person cut-out worker couldn't load its model: {}",
                ready.get("error").and_then(|v| v.as_str()).unwrap_or("no reason given")
            );
        }
        tracing::info!(
            "person cut-outs: model loaded on {} in {} ms",
            ready.get("device").and_then(|v| v.as_str()).unwrap_or("?"),
            ready.get("load_ms").and_then(|v| v.as_u64()).unwrap_or(0)
        );
        Ok(w)
    }

    /// The next JSON line (other lines are skipped), within `t`.
    fn read(&mut self, t: Duration) -> Result<serde_json::Value> {
        let until = Instant::now() + t;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(l) => {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&l)
                        && v.is_object()
                    {
                        return Ok(v);
                    }
                    tracing::debug!("mask worker said: {l}");
                }
                Err(RecvTimeoutError::Timeout) => bail!("no answer within {} s", t.as_secs()),
                Err(RecvTimeoutError::Disconnected) => bail!("the worker stopped ({:?})", self.child.try_wait().ok().flatten()),
            }
        }
    }

    /// The cut-out of the picture at `input`, written to `out`.
    fn cut(&mut self, input: &Path, out: &Path) -> Result<()> {
        self.next += 1;
        let id = self.next;
        let line = serde_json::json!({ "id": id, "image": input, "out": out }).to_string() + "\n";
        let stdin = self.stdin.as_mut().ok_or_else(|| anyhow!("the worker's input is closed"))?;
        stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush()).context("writing to the worker")?;
        loop {
            let v = self.read(answer_within())?;
            if v.get("id").and_then(|i| i.as_u64()) != Some(id) {
                continue;
            }
            self.used = Instant::now();
            if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
                return Err(PictureError(e.to_string()).into());
            }
            return Ok(());
        }
    }

    /// Stop it now, whatever state it's in (hung, mid-picture), and reap it.
    fn kill(mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Drop finds it ended.
    }
}

/// The worker answered that one picture failed: the worker itself is fine and stays.
#[derive(Debug)]
struct PictureError(String);

impl std::fmt::Display for PictureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PictureError {}

/// How long a picture may take (`SHOTSEER_TEST_MASK_ANSWER_MS` in tests).
fn answer_within() -> Duration {
    std::env::var("SHOTSEER_TEST_MASK_ANSWER_MS").ok().and_then(|v| v.parse().ok()).map_or(ANSWER_WITHIN, Duration::from_millis)
}

impl Drop for Worker {
    fn drop(&mut self) {
        // The end of its input ends it; one that doesn't is killed.
        drop(self.stdin.take());
        for _ in 0..20 {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The one worker; None while there's none running.
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);
/// When a worker last failed to start (not tried again for [`RETRY_AFTER`]).
static BROKEN: Mutex<Option<Instant>> = Mutex::new(None);

/// Run `f` with the worker, starting it if needed. Any failure but a picture the worker said it
/// couldn't do (no answer in time, a closed pipe, a stray answer) kills the worker, hung or not, and
/// the next call starts a new one: a stuck worker would make every later picture wait it out.
fn with_worker<R>(f: impl FnOnce(&mut Worker) -> Result<R>) -> Result<R> {
    let mut g = WORKER.lock().unwrap_or_else(|p| p.into_inner());
    if g.is_none() {
        if BROKEN.lock().unwrap_or_else(|p| p.into_inner()).is_some_and(|t| t.elapsed() < RETRY_AFTER) {
            bail!("the person cut-out worker failed to start a moment ago");
        }
        match Worker::start() {
            Ok(w) => *g = Some(w),
            Err(e) => {
                *BROKEN.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
                return Err(e);
            }
        }
        start_reaper();
    }
    let Some(w) = g.as_mut() else { bail!("no person cut-out worker") };
    let r = f(w);
    if let Err(e) = &r
        && e.downcast_ref::<PictureError>().is_none()
        && let Some(w) = g.take()
    {
        w.kill();
    }
    r
}

/// Stop the worker once it has been idle for [`IDLE`] (one watcher thread).
fn start_reaper() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(Duration::from_secs(30));
                if let Ok(mut g) = WORKER.try_lock()
                    && g.as_ref().is_some_and(|w| w.used.elapsed() > IDLE)
                {
                    *g = None;
                }
            }
        });
    });
}

/// The running worker's process id (tests: one worker for many pictures).
pub fn worker_pid() -> Option<u32> {
    WORKER.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|w| w.child.id())
}

/// Stop the worker now and forget failures (tests; quitting).
pub fn stop() {
    *WORKER.lock().unwrap_or_else(|p| p.into_inner()) = None;
    *BROKEN.lock().unwrap_or_else(|p| p.into_inner()) = None;
    *FAILED.lock().unwrap_or_else(|p| p.into_inner()) = None;
}

// ---------- cut-outs, cached by content ----------

fn cache_dir() -> PathBuf {
    std::env::var_os("SHOTSEER_MASKS_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("masks"))
        .join(format!("cutout-v{CACHE}-{}", sanitize(&tag())))
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect()
}

/// The picture's content key.
pub fn key(img: &RgbImage) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&img.width().to_le_bytes());
    h.update(&img.height().to_le_bytes());
    h.update(img.as_raw());
    h.finalize().to_hex().to_string()
}

fn cached(k: &str) -> Option<GrayImage> {
    image::open(cache_dir().join(format!("{k}.png"))).ok().map(|i| i.to_luma8())
}

/// Pictures that failed (not tried again this session).
static FAILED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn failed(k: &str) -> bool {
    FAILED.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|s| s.contains(k))
}

/// Make the cut-out of `img` (key `k`) now and keep it. Whatever goes wrong (the worker, or what it
/// wrote: unreadable, the wrong size), the picture is marked failed for the session and nothing is
/// kept, so it isn't asked for again and again.
fn make(img: &RgbImage, k: &str) -> Result<GrayImage> {
    let dir = cache_dir();
    let out = dir.join(format!("{k}.png"));
    let r = (|| {
        std::fs::create_dir_all(&dir)?;
        let input = dir.join(format!("{k}.in.png"));
        img.save(&input)?;
        let r = with_worker(|w| w.cut(&input, &out));
        let _ = std::fs::remove_file(&input);
        r?;
        let m = image::open(&out).context("reading the cut-out")?.to_luma8();
        if m.dimensions() != img.dimensions() {
            bail!("the cut-out is {:?}, the picture {:?}", m.dimensions(), img.dimensions());
        }
        Ok(m)
    })();
    if r.is_err() {
        FAILED.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashSet::new).insert(k.to_string());
        let _ = std::fs::remove_file(&out);
    }
    r
}

/// What [`get`] has for a picture.
pub enum Cut {
    Ready(GrayImage),
    /// Queued (in the app): [`super::on_landed`] says when.
    Queued,
    /// Not installed.
    No,
    /// It failed this session (the worker didn't start, or this picture failed): Vision's for now,
    /// not kept.
    Failed,
}

/// BiRefNet's cut-out of `img` (0…255, its size). `origin` is the photo it was made from, passed to
/// [`super::on_landed`] when a queued one lands.
pub fn get(img: &RgbImage, origin: Option<&Path>) -> Cut {
    if !available() {
        return Cut::No;
    }
    let k = key(img);
    if let Some(m) = cached(&k).filter(|m| m.dimensions() == img.dimensions()) {
        return Cut::Ready(m);
    }
    if failed(&k) {
        return Cut::Failed;
    }
    if super::background() {
        enqueue(img.clone(), k, origin.map(Path::to_path_buf));
        return Cut::Queued;
    }
    match make(img, &k) {
        Ok(m) => Cut::Ready(m),
        Err(e) => {
            tracing::warn!("person cut-out failed, using Vision's ({e:#})");
            Cut::Failed
        }
    }
}

struct Job {
    img: RgbImage,
    key: String,
    origins: Vec<PathBuf>,
}

/// Waiting jobs (the newest last) and the one being made (its key and who to tell).
struct Queue {
    jobs: Vec<Job>,
    running: Option<(String, Vec<PathBuf>)>,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { jobs: Vec::new(), running: None });
static WAKE: Condvar = Condvar::new();

fn add(to: &mut Vec<PathBuf>, origin: Option<PathBuf>) {
    if let Some(o) = origin
        && !to.contains(&o)
    {
        to.push(o);
    }
}

fn enqueue(img: RgbImage, key: String, origin: Option<PathBuf>) {
    let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((k, origins)) = q.running.as_mut()
        && *k == key
    {
        // Being made right now: told when it lands.
        add(origins, origin);
        return;
    }
    if let Some(i) = q.jobs.iter().position(|j| j.key == key) {
        // Asked again: newest first, and every photo it was asked for is told.
        let mut j = q.jobs.remove(i);
        add(&mut j.origins, origin);
        q.jobs.push(j);
    } else {
        let mut origins = vec![];
        add(&mut origins, origin);
        q.jobs.push(Job { img, key, origins });
    }
    drop(q);
    start_queue();
    WAKE.notify_one();
}

/// Jobs waiting or being made (tests, the status line).
pub fn queued() -> usize {
    let q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    q.jobs.len() + usize::from(q.running.is_some())
}

fn start_queue() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::Builder::new()
            .name("person-cutouts".into())
            .spawn(|| {
                loop {
                    let job = {
                        let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
                        let j = loop {
                            match q.jobs.pop() {
                                Some(j) => break j,
                                None => q = WAKE.wait(q).unwrap_or_else(|p| p.into_inner()),
                            }
                        };
                        q.running = Some((j.key.clone(), j.origins.clone()));
                        j
                    };
                    if cached(&job.key).is_none()
                        && let Err(e) = make(&job.img, &job.key)
                    {
                        tracing::warn!("person cut-out failed, Vision's stays ({e:#})");
                    }
                    // Told either way: a failed one is settled too (Vision's, for good).
                    let origins = QUEUE.lock().unwrap_or_else(|p| p.into_inner()).running.take().map(|(_, o)| o).unwrap_or_default();
                    for o in &origins {
                        super::landed(o);
                    }
                }
            })
            .ok();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each requirement (`name==version`) with its `--hash=…` values.
    fn requirements(text: &str) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = vec![];
        for l in text.lines() {
            let t = l.trim().trim_end_matches('\\').trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if let Some(h) = t.strip_prefix("--hash=") {
                let Some(last) = out.last_mut() else { panic!("a hash before any requirement: {t}") };
                last.1.push(h.to_string());
            } else {
                out.push((t.to_string(), vec![]));
            }
        }
        out
    }

    #[test]
    fn every_locked_requirement_is_pinned_and_hashed() {
        assert_eq!(LOCKED.len(), 3);
        for (platform, text) in LOCKED {
            let reqs = requirements(text);
            assert!(reqs.len() > PACKAGES.len(), "{platform}: the dependencies are locked too");
            for (r, hashes) in &reqs {
                assert!(r.contains("=="), "{platform}: {r} is pinned to one version");
                assert!(!hashes.is_empty(), "{platform}: {r} has hashes");
                for h in hashes {
                    let Some(hex) = h.strip_prefix("sha256:") else { panic!("{platform}: {r}: {h} isn't a sha256") };
                    assert!(hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()), "{platform}: {r}: {h}");
                }
            }
            for p in PACKAGES {
                assert!(reqs.iter().any(|(r, _)| r == p), "{platform}: {p} is in the lock");
            }
        }
    }

    #[test]
    fn the_lock_is_made_from_the_packages() {
        let input = include_str!("../../assets/masks/requirements/requirements.in");
        let listed: Vec<&str> = input.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        assert_eq!(listed, PACKAGES, "requirements.in and PACKAGES agree (regenerate the locks: see LOCKED)");
    }

    #[test]
    fn this_machine_has_a_lock_where_the_component_is_offered() {
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            assert!(locked().is_some_and(|t| t.contains("torch==2.15.0")));
        }
    }
}
