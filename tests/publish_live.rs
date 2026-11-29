//! Live publishing while tethering (stream LIVEPUB, ADR 0021 addendum) against the in-process fake
//! Nexxara (`publish::fake`, loopback only). Frames arrive as the tether importer files them; only
//! picks go by default, or what the cull calls nothing on; a reject never goes; pausing cancels an
//! upload and resuming sends it once; offline failures are tried again; a sign-in that stops
//! working stops sending and says why; stopping finishes the queue or leaves a resumable job; a
//! restart mid-shoot carries on the same job. Every test owns its library, secrets, jobs and fake,
//! and waits on the session's own status reports, never on time.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use siftshot::publish::fake::{EDITION, FakeNexxara};
use siftshot::publish::live::{FrameState, Judge, Live, LiveStatus, Options, Which, session_job};
use siftshot::publish::nexxara::Nexxara;
use siftshot::publish::secrets::FileStore;
use siftshot::publish::{self, Backoff, Cancel, Destination, Job, Publisher, SendAs, Share, State};
use siftshot::testkit::{Exif, photo_in, picture};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const FAST: Backoff = Backoff { tries: 2, first: Duration::from_millis(5), max: Duration::from_millis(10) };
/// Only a failing test ever waits this long.
const PATIENCE: Duration = Duration::from_secs(60);

struct World {
    _dir: tempfile::TempDir,
    day: PathBuf,
    secrets: PathBuf,
    jobs: PathBuf,
    cull: PathBuf,
    fake: FakeNexxara,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Photos");
    let day = root.join("2026").join("2026-11-29");
    std::fs::create_dir_all(root.join(".siftshot")).unwrap();
    std::fs::create_dir_all(&day).unwrap();
    World {
        secrets: dir.path().join("secrets.json"),
        jobs: dir.path().join("jobs"),
        cull: dir.path().join("cull.json"),
        day,
        fake: FakeNexxara::start(),
        _dir: dir,
    }
}

/// What the session last reported, and a way to wait for a report.
#[derive(Clone, Default)]
struct Seen(Arc<(Mutex<LiveStatus>, Condvar)>);

impl Seen {
    fn hear(&self) -> impl Fn(&LiveStatus) + Send + Sync + 'static {
        let me = self.clone();
        move |s| {
            *me.0.0.lock().unwrap() = s.clone();
            me.0.1.notify_all();
        }
    }
    fn until(&self, what: &str, ok: impl Fn(&LiveStatus) -> bool) -> LiveStatus {
        let (m, cv) = &*self.0;
        let (g, t) = cv.wait_timeout_while(m.lock().unwrap(), PATIENCE, |s| !ok(s)).unwrap();
        assert!(!t.timed_out(), "never reported {what}: {:#?}", *g);
        g.clone()
    }
}

impl World {
    fn nexxara(&self) -> Nexxara {
        Nexxara::new(&self.fake.url, Box::new(FileStore::new(self.secrets.clone()))).with_backoff(FAST).with_poll(Duration::from_millis(20))
    }
    fn sign_in(&self) -> Nexxara {
        let n = self.nexxara();
        let code = n.begin_sign_in("Siftshot on test").unwrap();
        assert!(self.fake.approve(&code.user_code, true));
        n.finish_sign_in(&code, &Cancel::new()).unwrap();
        n
    }
    fn day1(&self, n: &Nexxara) -> Destination {
        n.destinations().unwrap().into_iter().find(|d| d.id == EDITION).unwrap()
    }
    /// A tether session: signed in, a new job for Day 1, the photos' original files, default metadata.
    fn start(&self, which: Which, judge: Option<Judge>, seen: &Seen) -> Live {
        let n = self.sign_in();
        let job = Job::new("nexxara", &self.fake.url, self.day1(&n), SendAs::Original, Share::default(), &[]);
        self.resume(n, job, which, judge, seen)
    }
    fn resume(&self, n: Nexxara, job: Job, which: Which, judge: Option<Judge>, seen: &Seen) -> Live {
        let opts = Options { which, judge, cull_cache: Some(self.cull.clone()), retry: Duration::from_millis(30), recheck: None };
        Live::start(Box::new(n), job, self.jobs.clone(), opts, seen.hear())
    }
    /// A frame as the importer files it: a RAW+JPEG pair (`raw`) or a JPEG alone, taken now-ish.
    fn shoot(&self, name: &str, seed: u64, raw: bool) -> Vec<PathBuf> {
        photo_in(&self.day, name, &picture(seed, 320, 240), &Exif::at("2026:11:29 19:30:00").ms(seed as u32 * 10));
        let jpg = self.day.join(format!("{name}.JPG"));
        let arw = self.day.join(format!("{name}.ARW"));
        if raw {
            vec![arw, jpg]
        } else {
            std::fs::remove_file(arw).unwrap();
            vec![jpg]
        }
    }
    fn flag(&self, file: &Path, f: Option<&str>) {
        siftshot::library::set_flag(file, f).unwrap();
    }
}

fn frame<'a>(s: &'a LiveStatus, name: &str) -> Option<&'a siftshot::publish::live::Frame> {
    s.frames.iter().find(|f| f.name == name)
}

/// The photos' bytes (sidecars and Siftshot's records aside): live publishing only reads them.
fn photo_bytes(day: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(day)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "JPG" || e == "ARW"))
        .map(|p| (p.clone(), std::fs::read(&p).unwrap()))
        .collect();
    v.sort();
    v
}

#[test]
fn only_picked_frames_go_and_a_raw_with_its_jpeg_goes_once() {
    let w = world();
    let seen = Seen::default();
    let live = w.start(Which::Picks, None, &seen);
    let a = w.shoot("DSC00001", 1, true);
    let b = w.shoot("DSC00002", 2, false);
    let mut batch = a.clone();
    batch.extend(b.clone());
    let before = photo_bytes(&w.day);
    live.arrived(&batch);
    let s = seen.until("two frames waiting", |s| s.waiting == 2);
    assert_eq!(s.frames.len(), 2, "the RAW and its JPEG are one frame: {:?}", s.frames);
    assert_eq!(frame(&s, "DSC00001.ARW").unwrap().why.as_deref(), Some("not picked yet"));
    assert_eq!(w.fake.hits("/api/photos/"), 0, "nothing goes before a pick");

    // The pick sits on the JPEG (the shot's thumbnail file): the frame goes, once, as its JPEG.
    w.flag(&a[1], Some("pick"));
    live.recheck();
    let s = seen.until("the pick sent", |s| s.sent == 1);
    assert_eq!(frame(&s, "DSC00001.ARW").unwrap().state, FrameState::Sent);
    assert_eq!(frame(&s, "DSC00002.JPG").unwrap().state, FrameState::Waiting);
    let photos = w.fake.photos();
    assert_eq!(photos.len(), 1);
    assert_eq!(photos[0].file_name, "DSC00001.JPG", "a RAW goes as its JPEG twin");
    assert!(photos[0].metadata["capturedAt"].as_str().is_some_and(|t| t.starts_with("2026-11-29T19:30:00")), "{}", photos[0].metadata);
    assert!(photos[0].metadata.get("people").is_none(), "names stay home unless shared");

    // The JPEG arriving again in a later batch is the same frame: nothing more goes.
    live.arrived(&a[1..]);
    live.recheck();
    let s = seen.until("still one frame sent, one waiting", |s| s.sent == 1 && s.waiting == 1);
    assert_eq!(s.frames.len(), 2);
    let job = live.stop(true).join().unwrap();
    assert_eq!(w.fake.photos().len(), 1);
    assert_eq!(photo_bytes(&w.day), before, "no photo changed");
    assert!(job.held.is_empty(), "waiting frames are let go when the session ends");
    assert!(publish::unfinished_jobs(&w.jobs).is_empty(), "a finished session leaves no job behind");
}

#[test]
fn passing_sends_what_the_cull_calls_nothing_on_and_never_a_reject() {
    let w = world();
    let seen = Seen::default();
    // The cull: DSC00012 is soft; DSC00013 isn't looked at.
    let judge: Judge = Arc::new(|ps: &[PathBuf]| {
        ps.iter()
            .filter(|p| !p.to_string_lossy().contains("DSC00013"))
            .map(|p| (p.clone(), if p.to_string_lossy().contains("DSC00012") { vec!["Soft".to_string()] } else { vec![] }))
            .collect()
    });
    let live = w.start(Which::Passing, Some(judge), &seen);
    // A reject before it arrives in the session (marked as it landed) never goes.
    let r = w.shoot("DSC00014", 14, false);
    w.flag(&r[0], Some("reject"));
    let mut batch = vec![];
    for (n, s) in [("DSC00011", 11), ("DSC00012", 12), ("DSC00013", 13)] {
        batch.extend(w.shoot(n, s, false));
    }
    batch.extend(r.clone());
    live.arrived(&batch);
    let s = seen.until("the passing frame sent", |s| s.sent == 1 && s.held == 2 && s.waiting == 1);
    assert_eq!(frame(&s, "DSC00011.JPG").unwrap().state, FrameState::Sent);
    let soft = frame(&s, "DSC00012.JPG").unwrap();
    assert_eq!((soft.state, soft.why.as_deref()), (FrameState::Held, Some("Soft: pick it to send it anyway")));
    assert_eq!(frame(&s, "DSC00014.JPG").unwrap().why.as_deref(), Some("rejected"));
    assert_eq!(frame(&s, "DSC00013.JPG").unwrap().state, FrameState::Waiting, "not looked at by the cull: it waits");

    // A pick overrides the cull's call.
    w.flag(&batch[1], Some("pick"));
    live.recheck();
    seen.until("the soft pick sent", |s| s.sent == 2);
    let names: Vec<String> = w.fake.photos().into_iter().map(|p| p.file_name).collect();
    assert_eq!(names, ["DSC00011.JPG", "DSC00012.JPG"]);
    live.stop(false).join().unwrap();
}

#[test]
fn a_frame_rejected_before_it_goes_leaves_the_queue() {
    let w = world();
    let seen = Seen::default();
    let live = w.start(Which::Picks, None, &seen);
    live.pause(true);
    let f = w.shoot("DSC00021", 21, false);
    live.arrived(&f);
    w.flag(&f[0], Some("pick"));
    live.recheck();
    seen.until("queued while paused", |s| s.paused && s.queued == 1);
    w.flag(&f[0], Some("reject"));
    live.recheck();
    seen.until("back out of the queue", |s| s.queued == 0 && s.held == 1);
    live.pause(false);
    let job = live.stop(true).join().unwrap();
    assert_eq!(w.fake.hits("/api/photos/"), 0, "a reject never goes");
    assert!(job.items.is_empty());
}

#[test]
fn pausing_cancels_the_upload_under_way_and_resuming_sends_it_once() {
    let w = world();
    let seen = Seen::default();
    let live = w.start(Which::Picks, None, &seen);
    // Big enough that a slow upload is still under way when the pause comes.
    let f = w.shoot("DSC00031", 31, false);
    let big = picture(31, 2400, 1600);
    photo_in(&w.day, "DSC00031", &big, &Exif::at("2026:11:29 19:31:00"));
    std::fs::remove_file(w.day.join("DSC00031.ARW")).unwrap();
    w.fake.slow_uploads(Some(Duration::from_millis(200)));
    live.arrived(&f);
    w.flag(&f[0], Some("pick"));
    live.recheck();
    seen.until("sending", |s| s.frames.first().is_some_and(|f| f.state == FrameState::Sending));
    live.pause(true);
    let s = seen.until("paused with the frame still queued", |s| s.paused && s.queued == 1 && s.sent == 0);
    assert_eq!(frame(&s, "DSC00031.JPG").unwrap().state, FrameState::Queued);
    assert!(w.fake.photos().is_empty(), "nothing half-added");
    w.fake.slow_uploads(None);
    live.pause(false);
    seen.until("sent after resuming", |s| s.sent == 1);
    assert_eq!(w.fake.photos().len(), 1, "sent once");
    live.stop(true).join().unwrap();
}

#[test]
fn offline_frames_fail_with_the_reason_and_go_once_the_network_is_back() {
    let w = world();
    let seen = Seen::default();
    let live = w.start(Which::Picks, None, &seen);
    w.fake.offline(true);
    let mut batch = w.shoot("DSC00041", 41, false);
    batch.extend(w.shoot("DSC00042", 42, false));
    live.arrived(&batch);
    for f in &batch {
        w.flag(f, Some("pick"));
    }
    live.recheck();
    let s = seen.until("both failed", |s| s.failed == 2);
    let why = frame(&s, "DSC00041.JPG").unwrap().why.clone().unwrap_or_default();
    assert!(why.contains("can't be reached"), "{why}");
    w.fake.offline(false);
    // Tried again by itself after the wait (30 ms here, growing to 5 min).
    seen.until("both sent when back", |s| s.sent == 2 && s.failed == 0);
    let photos = w.fake.photos();
    assert_eq!(photos.len(), 2);
    let mut hashes: Vec<_> = photos.iter().map(|p| p.content_hash.clone()).collect();
    hashes.dedup();
    assert_eq!(hashes.len(), 2, "no photo twice");
    live.stop(true).join().unwrap();
}

#[test]
fn a_sign_in_revoked_mid_shoot_stops_sending_and_says_why() {
    let w = world();
    let seen = Seen::default();
    let live = w.start(Which::Picks, None, &seen);
    w.fake.revoke_all();
    let f = w.shoot("DSC00051", 51, false);
    live.arrived(&f);
    w.flag(&f[0], Some("pick"));
    live.recheck();
    let s = seen.until("the problem", |s| s.problem.is_some());
    assert!(s.problem.as_deref().unwrap().contains("sign in again"), "{:?}", s.problem);
    assert_eq!(s.queued, 1, "the frame stays queued");
    let job = live.stop(true).join().unwrap();
    assert_eq!(job.count(State::Pending), 1);
    assert_eq!(publish::unfinished_jobs(&w.jobs).len(), 1, "resumable after signing in again");
}

#[test]
fn stopping_leaves_a_resumable_job_that_sends_the_rest_once() {
    let w = world();
    let seen = Seen::default();
    let live = w.start(Which::Picks, None, &seen);
    live.pause(true);
    let mut batch = w.shoot("DSC00061", 61, false);
    batch.extend(w.shoot("DSC00062", 62, false));
    batch.extend(w.shoot("DSC00063", 63, false));
    live.arrived(&batch);
    w.flag(&batch[0], Some("pick"));
    w.flag(&batch[1], Some("pick"));
    live.recheck();
    seen.until("two queued, one waiting", |s| s.queued == 2 && s.waiting == 1);
    // Stopped while paused: nothing could go; the job stays for the Publish sheet's Resume.
    let job = live.stop(true).join().unwrap();
    let left = publish::unfinished_jobs(&w.jobs);
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].id.as_str(), left[0].count(State::Pending), left[0].held.len()), (job.id.as_str(), 2, 0));
    let n = w.sign_in();
    let mut job = publish::load_job(&w.jobs, &job.id).unwrap();
    let rep = publish::run(&n, &mut job, &w.jobs, &mut |_| {}, &Cancel::new());
    assert_eq!((rep.sent, rep.duplicates, rep.failed), (2, 0, 0));
    assert!(publish::unfinished_jobs(&w.jobs).is_empty());
}

#[test]
fn a_restart_mid_shoot_carries_on_the_same_job() {
    let w = world();
    let seen = Seen::default();
    let live = w.start(Which::Picks, None, &seen);
    let mut batch = w.shoot("DSC00071", 71, false);
    batch.extend(w.shoot("DSC00072", 72, false));
    live.arrived(&batch);
    w.flag(&batch[0], Some("pick"));
    live.recheck();
    let s = seen.until("one sent, one waiting", |s| s.sent == 1 && s.waiting == 1);
    let id = s.job.clone().unwrap();
    // Siftshot quits mid-shoot, the session never ended: the job file as it was saved then.
    let file = w.jobs.join(format!("{id}.json"));
    let as_saved = std::fs::read(&file).unwrap();
    assert_eq!(publish::load_job(&w.jobs, &id).unwrap().held, [batch[1].display().to_string()]);
    live.stop(false).join().unwrap();
    std::fs::write(&file, as_saved).unwrap();

    let n = w.sign_in();
    let dest = w.day1(&n);
    let job = session_job(Some(&id), &w.jobs, "nexxara", &w.fake.url, dest.clone(), SendAs::Original, Share::default());
    assert_eq!(job.id, id, "the same job carries on");
    let other = session_job(Some(&id), &w.jobs, "nexxara", "http://elsewhere", dest, SendAs::Original, Share::default());
    assert_ne!(other.id, id, "another site starts afresh");
    let seen2 = Seen::default();
    let live = w.resume(n, job, Which::Picks, None, &seen2);
    seen2.until("the waiting frame is known again", |s| s.waiting == 1 && s.sent == 1);
    w.flag(&batch[1], Some("pick"));
    live.recheck();
    seen2.until("the later pick sent", |s| s.sent == 2);
    assert_eq!(w.fake.photos().len(), 2, "nothing twice");
    live.stop(true).join().unwrap();
}
