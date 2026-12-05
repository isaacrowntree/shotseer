//! Live publishing while tethering (ADR 0021 §3 follow-on, addendum "Live publishing"): frames
//! that arrive from the camera or phone during a tether session go to a chosen gallery as soon as
//! they qualify, through the same resumable [`Job`] as the Publish sheet (one job per session),
//! with its idempotency keys, retries and the metadata the Publish sheet allows.
//!
//! - **What qualifies**: only the frames the photographer picks (owner's decision: on a good day
//!   about one frame in five is worth publishing). A reject never goes; a frame queued but not yet
//!   sent that is rejected or un-picked goes back to waiting. Nothing is ever unpublished.
//! - **Pause, offline, stop**: while paused nothing is sent (an upload under way is cancelled and
//!   stays queued); failures (offline, the site busy) are tried again after a growing wait, or as
//!   soon as anything new happens; an error that ends a job (signed out, no access, storage full)
//!   stops sending and says why. The site knows each photo by its content hash, so a frame sent
//!   again is never added twice. Stopping finishes what's queued, or leaves the job resumable from
//!   the Publish sheet (`shotseer publish nexxara upload --resume`).
//! - Only reads the library (flags, the cull, the photos); the job lives beside the settings.

use super::{Cancel, Destination, Job, Publisher, SendAs, Share, State};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

/// The live-publish choice, kept beside the settings (`publish-live.json`; apart from the settings
/// so the Settings sheet's save never overwrites it).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default, rename = "LivePublishSettings")]
pub struct LiveSettings {
    /// Publish while tethering.
    pub on: bool,
    pub destination: Option<Destination>,
    /// The session's job while one runs (resumed after a restart mid-shoot).
    pub job: Option<String>,
}

impl LiveSettings {
    pub fn path() -> PathBuf {
        crate::config::Settings::path().with_file_name("publish-live.json")
    }
    pub fn load() -> LiveSettings {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) -> Result<()> {
        let p = Self::path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::records::write_atomic(&p, &serde_json::to_vec_pretty(self)?)
    }
}

/// The job a live session publishes through: the saved one if it's for the same gallery and site
/// (a restart mid-shoot carries on), else a new, empty one.
pub fn session_job(saved: Option<&str>, jobs: &Path, publisher: &str, server: &str, dest: Destination, send: SendAs, share: Share) -> Job {
    if let Some(j) = saved.and_then(|id| super::load_job(jobs, id).ok())
        && j.destination.id == dest.id
        && j.server == server
        && j.publisher == publisher
    {
        return j;
    }
    Job::new(publisher, server, dest, send, share, &[])
}

/// Where a frame stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", rename = "LiveFrameState")]
pub enum FrameState {
    /// Not picked yet.
    Waiting,
    /// Rejected: it goes only if you pick it after all.
    Held,
    Queued,
    Sending,
    Sent,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "LiveFrame")]
pub struct Frame {
    pub photo: String,
    pub name: String,
    pub state: FrameState,
    /// Why it waits, is held or failed ("not picked yet", "rejected", the site's answer).
    pub why: Option<String>,
    /// It was already in the gallery (nothing added twice).
    pub duplicate: bool,
}

/// What the tether bar shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "LivePublishStatus")]
pub struct LiveStatus {
    /// A session is running (tethering with live publishing on).
    pub running: bool,
    pub paused: bool,
    /// Tethering stopped: finishing what's queued.
    pub finishing: bool,
    #[schemars(with = "Option<serde_json::Value>")]
    pub destination: Option<Destination>,
    pub job: Option<String>,
    pub waiting: u32,
    pub held: u32,
    pub queued: u32,
    pub sent: u32,
    pub failed: u32,
    /// What stopped sending (signed out, no access, storage full).
    pub problem: Option<String>,
    /// When failed frames are tried again (Unix ms), if any are waiting for that.
    pub retry_at_ms: Option<f64>,
    /// Newest first, at most [`FRAMES_SHOWN`].
    pub frames: Vec<Frame>,
}

pub const FRAMES_SHOWN: usize = 40;

pub struct Options {
    /// Read the cull measurements (faces, quality) from this file (tests).
    pub cull_cache: Option<PathBuf>,
    /// The first wait before trying failures again; it doubles up to [`MAX_RETRY`].
    pub retry: Duration,
    /// Look at the flags this often for marks made elsewhere (another window, the CLI, Lightroom).
    pub recheck: Option<Duration>,
}

impl Default for Options {
    fn default() -> Self {
        Options { cull_cache: None, retry: Duration::from_secs(15), recheck: Some(Duration::from_secs(2)) }
    }
}

pub const MAX_RETRY: Duration = Duration::from_secs(300);

enum Msg {
    Arrived(Vec<PathBuf>),
    /// Look again: `force` reads the flags even if their file seems unchanged.
    Recheck(bool),
    /// Try failures now.
    Retry,
    Stop(bool),
}

struct Shared {
    paused: AtomicBool,
    /// The run under way (a pause or stop cancels it).
    cancel: Mutex<Cancel>,
    status: Mutex<LiveStatus>,
    on_status: Box<dyn Fn(&LiveStatus) + Send + Sync>,
}

/// A running live session. Dropping it finishes what's queued in the background.
pub struct Live {
    tx: mpsc::Sender<Msg>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<Job>>,
}

impl Live {
    /// Start publishing `job`'s queue and whatever qualifies from now on. `on_status` hears every change.
    pub fn start(
        publisher: Box<dyn Publisher>,
        job: Job,
        jobs: PathBuf,
        opts: Options,
        on_status: impl Fn(&LiveStatus) + Send + Sync + 'static,
    ) -> Live {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            paused: AtomicBool::new(false),
            cancel: Mutex::new(Cancel::new()),
            status: Mutex::new(LiveStatus::default()),
            on_status: Box::new(on_status),
        });
        let sh = shared.clone();
        let thread = std::thread::spawn(move || Worker::new(publisher, job, jobs, opts, sh).run(rx));
        Live { tx, shared, thread: Some(thread) }
    }
    /// Files the importer just filed (a batch's paths).
    pub fn arrived(&self, paths: &[PathBuf]) {
        let _ = self.tx.send(Msg::Arrived(paths.to_vec()));
    }
    /// A mark changed: look at the waiting frames again.
    pub fn recheck(&self) {
        let _ = self.tx.send(Msg::Recheck(true));
    }
    /// Try failed frames now (back online).
    pub fn retry(&self) {
        let _ = self.tx.send(Msg::Retry);
    }
    /// Pause (an upload under way is cancelled and stays queued) or resume.
    pub fn pause(&self, paused: bool) {
        if self.shared.paused.swap(paused, Ordering::SeqCst) != paused && paused {
            lock(&self.shared.cancel).cancel();
        }
        let _ = self.tx.send(Msg::Recheck(false));
    }
    pub fn status(&self) -> LiveStatus {
        lock(&self.shared.status).clone()
    }
    /// End the session: `finish` sends what's queued first (in the background); otherwise it stops
    /// now. Either way frames not sent stay in the job, resumable. Waiting frames are let go.
    pub fn stop(mut self, finish: bool) -> std::thread::JoinHandle<Job> {
        if !finish {
            lock(&self.shared.cancel).cancel();
        }
        let _ = self.tx.send(Msg::Stop(finish));
        #[expect(clippy::unwrap_used, reason = "the thread is taken only here and in Drop, which can't both run")]
        self.thread.take().unwrap()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.tx.send(Msg::Stop(true));
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A frame's files: the photo that goes (the RAW of a RAW+JPEG shot) and its companions, whose
/// marks count too (a mark sits on the shot's thumbnail file).
fn frame_key(p: &Path) -> (PathBuf, String) {
    (p.parent().map(Path::to_path_buf).unwrap_or_default(), p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default())
}

fn is_photo(p: &Path) -> bool {
    matches!(crate::media::classify(p), Some(crate::media::Kind::Raw | crate::media::Kind::Jpeg))
}

fn name_of(p: &str) -> String {
    Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A library's flags, read again only when the file changed (or when forced).
struct Flags {
    stamp: Option<(SystemTime, u64)>,
    map: HashMap<String, String>,
}

struct Worker {
    p: Box<dyn Publisher>,
    job: Job,
    jobs: PathBuf,
    opts: Options,
    shared: Arc<Shared>,
    /// Arrival order of every frame this session (its photo path).
    order: Vec<String>,
    /// Frame key → photo path, and each photo's companion files.
    by_key: HashMap<(PathBuf, String), String>,
    companions: HashMap<String, Vec<PathBuf>>,
    flags: HashMap<PathBuf, Flags>,
    retry_at: Option<Instant>,
    retry_wait: Duration,
    problem: Option<String>,
    sending: HashSet<String>,
    finishing: bool,
}

impl Worker {
    fn new(p: Box<dyn Publisher>, job: Job, jobs: PathBuf, opts: Options, shared: Arc<Shared>) -> Worker {
        let mut w = Worker {
            p,
            jobs,
            retry_wait: opts.retry,
            opts,
            shared,
            order: vec![],
            by_key: HashMap::new(),
            companions: HashMap::new(),
            flags: HashMap::new(),
            retry_at: None,
            problem: None,
            sending: HashSet::new(),
            finishing: false,
            job,
        };
        // A resumed session: its frames, queued or waiting.
        let known: Vec<String> = w.job.items.iter().map(|i| i.photo.clone()).chain(w.job.held.iter().cloned()).collect();
        for p in known {
            w.know(&p);
        }
        w
    }

    fn know(&mut self, photo: &str) {
        if !self.order.iter().any(|o| o == photo) {
            self.order.push(photo.to_string());
        }
        self.by_key.insert(frame_key(Path::new(photo)), photo.to_string());
    }

    fn in_job(&self, photo: &str) -> bool {
        self.job.items.iter().any(|i| i.photo == photo)
    }

    /// New files: one frame per shot (the RAW of a RAW+JPEG pair), photos only.
    fn arrive(&mut self, paths: Vec<PathBuf>) {
        let mut groups: Vec<((PathBuf, String), Vec<PathBuf>)> = vec![];
        for p in paths.into_iter().filter(|p| is_photo(p)) {
            let k = frame_key(&p);
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, v)) => v.push(p),
                None => groups.push((k, vec![p])),
            }
        }
        for (k, files) in groups {
            let raw = files.iter().find(|f| crate::media::classify(f) == Some(crate::media::Kind::Raw)).cloned();
            let photo = raw.clone().unwrap_or_else(|| files[0].clone());
            let photo_s = photo.display().to_string();
            if let Some(old) = self.by_key.get(&k).cloned() {
                // The same shot again (its JPEG or RAW in a later batch): a RAW takes over a waiting JPEG.
                let comp = self.companions.entry(old.clone()).or_default();
                comp.extend(files.iter().cloned());
                if raw.is_some() && old != photo_s && !self.in_job(&old) {
                    self.job.held.retain(|h| h != &old);
                    self.order.retain(|o| o != &old);
                    let mut comp = self.companions.remove(&old).unwrap_or_default();
                    comp.push(PathBuf::from(&old));
                    self.companions.insert(photo_s.clone(), comp);
                    self.job.held.push(photo_s.clone());
                    self.know(&photo_s);
                }
                continue;
            }
            self.companions.insert(photo_s.clone(), files.into_iter().filter(|f| *f != photo).collect());
            self.job.held.push(photo_s.clone());
            self.know(&photo_s);
        }
        let _ = super::save_job(&self.jobs, &self.job);
    }

    /// The flag on a frame (any of its files): "pick", "reject" or none.
    fn flag(&mut self, photo: &str, force: bool) -> Option<String> {
        let p = PathBuf::from(photo);
        let root = crate::library::root_of(&p)?;
        let file = root.join(crate::library::STATE_DIR).join("flags.json");
        let stamp = std::fs::metadata(&file).ok().map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
        let f = self.flags.entry(root.clone()).or_insert(Flags { stamp: None, map: HashMap::new() });
        if force || f.stamp != stamp || f.stamp.is_none() {
            f.map = crate::library::load_flags(&root);
            f.stamp = stamp;
        }
        let files = std::iter::once(p.clone()).chain(self.companions.get(photo).cloned().unwrap_or_default());
        let mut out = None;
        for file in files {
            if let Some(rel) = crate::relpath::RelPath::from_abs(&root, &file)
                && let Some(v) = self.flags.get(&root).and_then(|f| f.map.get(rel.as_str()))
            {
                if v == "reject" {
                    return Some(v.clone());
                }
                out = Some(v.clone());
            }
        }
        out
    }

    /// Whether a frame goes now (it's picked), or why it waits (and whether that's "held": rejected).
    fn verdict(&mut self, photo: &str, force: bool) -> Result<(), (bool, String)> {
        match self.flag(photo, force).as_deref() {
            Some("pick") => Ok(()),
            Some("reject") => Err((true, "rejected".into())),
            _ => Err((false, "not picked yet".into())),
        }
    }

    /// Move waiting frames that now qualify into the queue, and queued ones that no longer do back.
    fn evaluate(&mut self, force: bool) {
        let mut changed = false;
        let back: Vec<String> = self
            .job
            .items
            .iter()
            .filter(|i| i.state != State::Done)
            .map(|i| i.photo.clone())
            .collect::<Vec<_>>()
            .into_iter()
            .filter(|p| self.verdict(p, force).is_err())
            .collect();
        if !back.is_empty() {
            self.job.items.retain(|i| !back.contains(&i.photo));
            self.job.held.extend(back);
            changed = true;
        }
        let held = std::mem::take(&mut self.job.held);
        for h in held {
            if self.verdict(&h, force).is_ok() {
                self.job.add(Path::new(&h));
                changed = true;
            } else {
                self.job.held.push(h);
            }
        }
        if changed {
            let _ = super::save_job(&self.jobs, &self.job);
        }
    }

    fn can_send(&self) -> bool {
        !self.shared.paused.load(Ordering::SeqCst) && self.problem.is_none()
    }

    fn work(&self) -> bool {
        let failed_due = self.job.count(State::Failed) > 0 && self.retry_at.is_none_or(|t| Instant::now() >= t);
        self.can_send() && (self.job.count(State::Pending) > 0 || failed_due)
    }

    fn status(&mut self) -> LiveStatus {
        let mut s = LiveStatus {
            running: !self.finishing,
            paused: self.shared.paused.load(Ordering::SeqCst),
            finishing: self.finishing,
            destination: Some(self.job.destination.clone()),
            job: Some(self.job.id.clone()),
            problem: self.problem.clone(),
            retry_at_ms: self.retry_at.filter(|_| self.job.count(State::Failed) > 0).map(|t| {
                let left = t.saturating_duration_since(Instant::now());
                (SystemTime::now() + left).duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
            }),
            ..Default::default()
        };
        let order = self.order.clone();
        let mut frames = vec![];
        for photo in order.iter().rev() {
            let item = self.job.items.iter().find(|i| &i.photo == photo).cloned();
            let (state, why, duplicate) = match item {
                Some(i) => match i.state {
                    State::Done => (FrameState::Sent, None, i.duplicate),
                    State::Failed => (FrameState::Failed, i.error.clone(), false),
                    State::Pending if self.sending.contains(photo) => (FrameState::Sending, None, false),
                    State::Pending => (FrameState::Queued, None, false),
                },
                None if self.job.held.contains(photo) => match self.verdict(photo, false) {
                    Err((true, why)) => (FrameState::Held, Some(why), false),
                    Err((false, why)) => (FrameState::Waiting, Some(why), false),
                    Ok(()) => (FrameState::Queued, None, false),
                },
                None => continue,
            };
            match state {
                FrameState::Waiting => s.waiting += 1,
                FrameState::Held => s.held += 1,
                FrameState::Queued | FrameState::Sending => s.queued += 1,
                FrameState::Sent => s.sent += 1,
                FrameState::Failed => s.failed += 1,
            }
            if frames.len() < FRAMES_SHOWN {
                frames.push(Frame { name: name_of(photo), photo: photo.clone(), state, why, duplicate });
            }
        }
        s.frames = frames;
        s
    }

    fn tell(&mut self) {
        let st = self.status();
        let changed = {
            let mut cur = lock(&self.shared.status);
            let c = *cur != st;
            *cur = st.clone();
            c
        };
        if changed {
            (self.shared.on_status)(&st);
        }
    }

    /// One pass of the queue through [`super::run_with`].
    fn send(&mut self) {
        let cancel = Cancel::new();
        *lock(&self.shared.cancel) = cancel.clone();
        if self.shared.paused.load(Ordering::SeqCst) {
            return;
        }
        let mut ctx = match &self.opts.cull_cache {
            Some(c) => super::gather::Context::with_cull_cache(c.clone()),
            None => super::gather::Context::new(),
        };
        let pending: Vec<(String, String)> =
            self.job.items.iter().filter(|i| i.state != State::Done).map(|i| (i.photo.clone(), frame_key(Path::new(&i.photo)).1)).collect();
        let shared = self.shared.clone();
        let mut last_current: Option<String> = None;
        let mut sending: HashSet<String> = HashSet::new();
        let rep = {
            let mut on = |pr: &super::Progress| {
                if pr.current == last_current {
                    return;
                }
                last_current = pr.current.clone();
                sending.clear();
                if let Some(cur) = &pr.current {
                    let stem = Path::new(cur).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
                    if let Some((p, _)) = pending.iter().find(|(_, s)| *s == stem || stem.starts_with(s.as_str())) {
                        sending.insert(p.clone());
                    }
                }
                // Status during the run: the frame being prepared or uploaded is "sending".
                let st = {
                    let mut st = lock(&shared.status);
                    for f in st.frames.iter_mut() {
                        match f.state {
                            FrameState::Queued | FrameState::Failed if sending.contains(&f.photo) => f.state = FrameState::Sending,
                            FrameState::Sending if !sending.contains(&f.photo) => f.state = FrameState::Queued,
                            _ => {}
                        }
                    }
                    st.clone()
                };
                (shared.on_status)(&st);
            };
            super::run_with(self.p.as_ref(), &mut self.job, &self.jobs, &mut ctx, &mut on, &cancel)
        };
        self.sending.clear();
        if let Some(p) = rep.problem {
            self.problem = Some(p);
        }
        if self.job.count(State::Failed) > 0 {
            self.retry_at = Some(Instant::now() + self.retry_wait);
            self.retry_wait = (self.retry_wait * 2).min(MAX_RETRY);
        } else {
            self.retry_at = None;
            self.retry_wait = self.opts.retry;
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Msg>) -> Job {
        let mut stop: Option<bool> = None;
        self.evaluate(true);
        self.tell();
        loop {
            // Wait for something to do: a message, a retry coming due, the flags' recheck.
            let msg = if self.work() {
                rx.try_recv().ok()
            } else {
                let mut wait: Option<Duration> = None;
                if self.can_send()
                    && self.job.count(State::Failed) > 0
                    && let Some(t) = self.retry_at
                {
                    wait = Some(t.saturating_duration_since(Instant::now()));
                }
                if !self.job.held.is_empty()
                    && let Some(r) = self.opts.recheck
                {
                    wait = Some(wait.map_or(r, |w| w.min(r)));
                }
                match wait {
                    Some(w) => match rx.recv_timeout(w) {
                        Ok(m) => Some(m),
                        Err(mpsc::RecvTimeoutError::Timeout) => Some(Msg::Recheck(false)),
                        Err(mpsc::RecvTimeoutError::Disconnected) => Some(Msg::Stop(true)),
                    },
                    None => Some(rx.recv().unwrap_or(Msg::Stop(true))),
                }
            };
            let mut force = false;
            let mut next = msg;
            while let Some(m) = next.take() {
                match m {
                    Msg::Arrived(paths) => self.arrive(paths),
                    Msg::Recheck(f) => force |= f,
                    Msg::Retry => self.retry_at = None,
                    Msg::Stop(finish) => stop = Some(stop.unwrap_or(true) && finish),
                }
                next = rx.try_recv().ok();
            }
            self.evaluate(force);
            if let Some(finish) = stop {
                // Waiting frames are let go (not picked during the session); the rest stays resumable.
                self.job.held.clear();
                self.finishing = true;
                self.tell();
                if finish && self.can_send() && (self.job.count(State::Pending) + self.job.count(State::Failed) > 0) {
                    self.retry_at = None;
                    self.send();
                }
                let _ = super::save_job(&self.jobs, &self.job);
                if self.job.finished() && self.job.count(State::Failed) == 0 {
                    super::forget_job(&self.jobs, &self.job.id);
                }
                let mut st = self.status();
                st.running = false;
                st.finishing = false;
                *lock(&self.shared.status) = st.clone();
                (self.shared.on_status)(&st);
                return self.job;
            }
            self.tell();
            if self.work() {
                self.send();
                self.evaluate(false);
                self.tell();
            }
        }
    }
}
