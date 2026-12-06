//! Publishing to Nexxara (stream PUBLISH, ADR 0021 §3) against the in-process fake Nexxara
//! (`publish::fake`): loopback only, no network. Sign-in by device code, the galleries a user may
//! upload to, uploads with Shotseer's metadata, resume after an interrupted upload and after a
//! cancel, idempotency by content hash, retries, the errors that end a job, and local files never
//! changed. Every test owns its library, secrets file, jobs folder and fake.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use shotseer::publish::fake::{COMPANY, EDITION, FakeNexxara, OTHER_COMPANY, OTHER_EDITION};
use shotseer::publish::gather::Context;
use shotseer::publish::nexxara::Nexxara;
use shotseer::publish::secrets::FileStore;
use shotseer::publish::{
    self, Backoff, Bracket, Cancel, Destination, EditionWatermark, Job, NewEdition, Publisher, SecretStore, SendAs, Share, State,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    day: PathBuf,
    secrets: PathBuf,
    jobs: PathBuf,
    cull: PathBuf,
    fake: FakeNexxara,
}

const FAST: Backoff = Backoff { tries: 3, first: Duration::from_millis(5), max: Duration::from_millis(20) };

/// A JPEG with a shot time (and an offset when given), `w`×`h`, pixels varied by `seed`.
fn jpeg(p: &Path, seed: u8, w: u32, h: u32, taken: &str, offset: Option<&str>) {
    let img =
        image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x as u8).wrapping_add(seed), (y as u8).wrapping_mul(3), seed.wrapping_mul(7)]));
    img.save_with_format(p, image::ImageFormat::Jpeg).unwrap();
    use little_exif::exif_tag::ExifTag;
    let mut md = little_exif::metadata::Metadata::new();
    md.set_tag(ExifTag::DateTimeOriginal(taken.into()));
    if let Some(o) = offset {
        md.set_tag(ExifTag::OffsetTimeOriginal(o.into()));
    }
    md.write_to_file(p).unwrap();
}

fn world(photos: usize) -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Photos");
    let day = root.join("2026").join("2026-11-08");
    std::fs::create_dir_all(root.join(".shotseer")).unwrap();
    std::fs::create_dir_all(&day).unwrap();
    for i in 0..photos {
        jpeg(
            &day.join(format!("DSC{:05}.JPG", 100 + i)),
            i as u8 * 31,
            320,
            240,
            &format!("2026:11:08 18:3{i}:12"),
            (i == 0).then_some("+10:00"),
        );
    }
    let rel = |i: usize| format!("2026/2026-11-08/DSC{:05}.JPG", 100 + i);
    let keywords = serde_json::json!({ rel(0): ["Places|Town Hall", "ceremony", "Ceremony"] });
    std::fs::write(root.join(".shotseer").join("keywords.json"), keywords.to_string()).unwrap();
    let iptc = serde_json::json!({ rel(0): { "title": "First kiss", "caption": "Anna and Ben at the Town Hall" } });
    std::fs::write(root.join(".shotseer").join("iptc.json"), iptc.to_string()).unwrap();
    let flags: serde_json::Map<String, serde_json::Value> = (0..photos).filter(|i| i % 2 == 0).map(|i| (rel(i), "pick".into())).collect();
    std::fs::write(root.join(".shotseer").join("flags.json"), serde_json::Value::Object(flags).to_string()).unwrap();
    let secrets = dir.path().join("secrets.json");
    let jobs = dir.path().join("jobs");
    let cull = dir.path().join("cull.json");
    World { root, day, secrets, jobs, cull, fake: FakeNexxara::start(), _dir: dir }
}

impl World {
    fn nexxara(&self) -> Nexxara {
        Nexxara::new(&self.fake.url, Box::new(FileStore::new(self.secrets.clone()))).with_backoff(FAST).with_poll(Duration::from_millis(20))
    }
    fn photos(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(&self.day).unwrap().flatten().map(|e| e.path()).collect();
        v.sort();
        v
    }
    /// Sign in through the device flow, approving on the fake as the user would.
    fn sign_in(&self) -> Nexxara {
        let n = self.nexxara();
        let code = n.begin_sign_in("Shotseer on test").unwrap();
        assert!(self.fake.approve(&code.user_code, true));
        n.finish_sign_in(&code, &Cancel::new()).unwrap();
        n
    }
    fn day1(&self, n: &Nexxara) -> Destination {
        n.destinations().unwrap().into_iter().find(|d| d.id == EDITION).unwrap()
    }
    fn run(&self, n: &Nexxara, job: &mut Job, cancel: &Cancel, on: &mut dyn FnMut(&publish::Progress)) -> publish::Report {
        publish::run_with(n, job, &self.jobs, &mut Context::with_cull_cache(self.cull.clone()), on, cancel)
    }
}

/// Every file under `root` (with `.shotseer`) and its bytes and modification time.
fn snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut v: Vec<_> = walkdir::WalkDir::new(root)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap(), e.metadata().unwrap().modified().unwrap()))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

#[test]
fn sign_in_by_device_code_keeps_the_token_and_lists_only_galleries_the_user_may_upload_to() {
    let w = world(0);
    let n = w.nexxara();
    assert!(n.account().unwrap().is_none());
    let code = n.begin_sign_in("Shotseer on test").unwrap();
    assert!(code.verification_uri_complete.ends_with(&format!("?code={}", code.user_code)));
    // Approved a moment later, while Shotseer waits.
    let user_code = code.user_code.clone();
    let fake_url = w.fake.url.clone();
    std::thread::scope(|s| {
        s.spawn(|| {
            // Approve only once Shotseer has asked at least once, so it must wait and ask again (a fixed
            // sleep raced a slow runner: its first ask came after the approval).
            let start = std::time::Instant::now();
            while w.fake.hits("/api/device/token") == 0 && start.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(w.fake.approve(&user_code.to_lowercase().replace('-', ""), true), "codes are case and hyphen blind");
        });
        let acc = n.finish_sign_in(&code, &Cancel::new()).unwrap();
        assert_eq!(acc.email, "photographer@example.test");
        assert_eq!(acc.server, fake_url);
    });
    assert!(w.fake.hits("/api/device/token") >= 2, "it waited for approval");
    let saved = std::fs::read_to_string(&w.secrets).unwrap();
    assert!(saved.contains("nxd_"), "the token is in the secrets store");
    let acc = n.account().unwrap().unwrap();
    assert_eq!(acc.name.as_deref(), Some("Test Photographer"));

    let d = n.destinations().unwrap();
    let ids: Vec<&str> = d.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, [EDITION, "ed-day-2"], "only the user's own company's editions");
    assert!(!ids.contains(&OTHER_EDITION));
    assert_eq!((d[0].group.as_str(), d[0].subgroup.as_str(), d[0].name.as_str()), ("Zack Events", "Summer Gala", "Day 1"));
    assert!(d[1].protected);

    n.sign_out().unwrap();
    assert!(n.account().unwrap().is_none());
    assert!(n.destinations().is_err());
}

#[test]
fn a_refused_or_cancelled_sign_in_keeps_nothing() {
    let w = world(0);
    let n = w.nexxara();
    let code = n.begin_sign_in("x").unwrap();
    w.fake.approve(&code.user_code, false);
    let e = n.finish_sign_in(&code, &Cancel::new()).unwrap_err();
    assert!(e.to_string().contains("refused"), "{e}");

    let code = n.begin_sign_in("x").unwrap();
    let c = Cancel::new();
    let c2 = c.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        c2.cancel();
    });
    let e = n.finish_sign_in(&code, &c).unwrap_err();
    assert!(e.is::<publish::Cancelled>());
    t.join().unwrap();
    assert!(FileStore::new(w.secrets.clone()).get(&format!("nexxara {}", w.fake.url)).unwrap().is_none());
    assert!(n.account().unwrap().is_none());
}

#[test]
fn upload_sends_each_photo_once_with_the_metadata_the_user_allowed_and_changes_no_local_file() {
    let w = world(3);
    let before = snapshot(&w.root);
    let n = w.sign_in();
    let dest = w.day1(&n);
    let mut job = Job::new("nexxara", &w.fake.url, dest, SendAs::Original, Share::default(), &w.photos());
    let mut seen = vec![];
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |p| seen.push(p.clone()));
    assert_eq!((rep.sent, rep.duplicates, rep.failed, rep.pending), (3, 0, 0, 0), "{rep:?}");
    assert!(!rep.cancelled && rep.problem.is_none());
    assert_eq!(rep.url.as_deref(), Some(format!("{}/events/summer-gala/day-1", w.fake.url).as_str()));
    assert!(seen.iter().any(|p| p.stage == "Uploading" && p.bytes > 0.0 && p.file_bytes > 0.0), "byte progress");
    assert_eq!(seen.last().unwrap().done, 3);

    let photos = w.fake.photos();
    assert_eq!(photos.len(), 3);
    let first = photos.iter().find(|p| p.file_name == "DSC00100.JPG").unwrap();
    let m = &first.metadata;
    assert_eq!(m["capturedAt"], "2026-11-08T18:30:12.000", "the camera's wall clock");
    assert_eq!(m["captureOffsetMinutes"], 600, "with its own EXIF offset");
    assert_eq!(m["keywords"], serde_json::json!(["Town Hall", "ceremony"]), "leaves, deduplicated");
    assert!(m.get("people").is_none(), "names only when ticked");
    assert_eq!(first.title.as_deref(), Some("First kiss"));
    assert!(first.use_ai, "Nexxara's AI fills in the rest");
    assert!(first.content_hash.as_deref().unwrap().starts_with("blake3:"));
    let other = photos.iter().find(|p| p.file_name == "DSC00101.JPG").unwrap();
    assert!(other.metadata.get("captureOffsetMinutes").is_none(), "no offset tag, none sent");
    assert_eq!(other.bytes as u64, std::fs::metadata(w.day.join("DSC00101.JPG")).unwrap().len(), "the original's bytes");

    assert!(!w.jobs.join(format!("{}.json", job.id)).exists(), "a finished job is forgotten");
    assert_eq!(snapshot(&w.root), before, "nothing in the library changed");
}

#[test]
fn unticked_metadata_stays_home() {
    let w = world(1);
    let n = w.sign_in();
    let share = Share { capture_time: false, keywords: false, names: false, quality: false, faces: false, captions: false, ai: false };
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, share, &w.photos());
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.sent, 1);
    let p = &w.fake.photos()[0];
    assert_eq!(p.metadata, serde_json::json!({}));
    assert_eq!(p.title, None);
    assert!(!p.use_ai);
}

#[test]
fn people_names_go_only_when_shared_and_faces_come_with_their_boxes() {
    let w = world(1);
    let photo = w.photos()[0].clone();
    {
        let st = shotseer::people::Store::open(&w.root).unwrap();
        let face =
            |x: f32| shotseer::people::store::NewFace { rect: [x, 0.2, 0.1, 0.15], eye_px: 40.0, score: 0.9, crop: vec![], vec: vec![] };
        let ids = st.put_photo(&photo, "test", "sface", vec![face(0.1), face(0.6)]).unwrap();
        let anna = st.new_person().unwrap();
        st.rename(anna, Some("Anna Smith")).unwrap();
        st.set_persons(&[(ids[0], Some(anna))]).unwrap();
    }
    let n = w.sign_in();
    let mut job = Job::new(
        "nexxara",
        &w.fake.url,
        w.day1(&n),
        SendAs::Original,
        Share { names: true, ..Share::default() },
        std::slice::from_ref(&photo),
    );
    w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    let m = &w.fake.photos()[0].metadata;
    assert_eq!(m["people"], serde_json::json!(["Anna Smith"]), "named people only");
    assert_eq!(m["faces"]["count"], 2);
    assert_eq!(m["faces"]["boxes"][1]["x"].as_f64().unwrap() as f32, 0.6);

    // Without the tick, no names (the faces still go).
    let w2 = world(1);
    let photo2 = w2.photos()[0].clone();
    {
        let st = shotseer::people::Store::open(&w2.root).unwrap();
        let ids = st
            .put_photo(
                &photo2,
                "test",
                "sface",
                vec![shotseer::people::store::NewFace { rect: [0.1, 0.1, 0.1, 0.1], eye_px: 40.0, score: 0.9, crop: vec![], vec: vec![] }],
            )
            .unwrap();
        let p = st.new_person().unwrap();
        st.rename(p, Some("Ben")).unwrap();
        st.set_persons(&[(ids[0], Some(p))]).unwrap();
    }
    let n2 = w2.sign_in();
    let mut job = Job::new("nexxara", &w2.fake.url, w2.day1(&n2), SendAs::Original, Share::default(), &[photo2]);
    w2.run(&n2, &mut job, &Cancel::new(), &mut |_| {});
    let m = &w2.fake.photos()[0].metadata;
    assert!(m.get("people").is_none());
    assert_eq!(m["faces"]["count"], 1);
}

#[test]
fn sending_again_adds_nothing_twice() {
    let w = world(2);
    let n = w.sign_in();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    assert_eq!(w.run(&n, &mut job, &Cancel::new(), &mut |_| {}).sent, 2);
    let puts = w.fake.puts();
    // A new job with the same photos (someone pressed Publish again).
    let mut again = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    let rep = w.run(&n, &mut again, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.sent, rep.duplicates), (0, 2), "{rep:?}");
    assert_eq!(w.fake.puts(), puts, "not even uploaded again");
    assert_eq!(w.fake.photos().len(), 2);
    assert!(rep.results.iter().all(|r| r.duplicate && r.remote_id.is_some()));
}

#[test]
fn an_upload_cut_off_midway_resumes_without_duplicates() {
    let w = world(3);
    let n = w.sign_in();
    let n1 = w.nexxara().with_backoff(Backoff { tries: 1, ..FAST }); // no retry: the cut-off fails the file
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    w.fake.drop_next_upload_after(1000);
    let rep = w.run(&n1, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.sent, rep.failed), (2, 1), "{rep:?}");
    assert!(rep.results.iter().any(|r| r.error.as_deref().is_some_and(|e| e.contains("interrupted"))));
    // The job is on disk with the failure, and resumes from there.
    let mut saved = publish::load_job(&w.jobs, &job.id).unwrap();
    assert_eq!(saved.count(State::Done), 2);
    assert_eq!(saved.count(State::Failed), 1);
    assert_eq!(publish::unfinished_jobs(&w.jobs).len(), 1, "kept to try again");
    let rep = w.run(&n, &mut saved, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.sent, rep.failed), (1, 0), "only the failed one goes again: {rep:?}");
    assert_eq!(w.fake.photos().len(), 3);
    let mut hashes: Vec<_> = w.fake.photos().into_iter().map(|p| p.content_hash).collect();
    hashes.dedup();
    assert_eq!(hashes.len(), 3);

    // With retries on (the default), a dropped connection is simply sent again.
    let w = world(1);
    let n = w.sign_in();
    w.fake.drop_next_upload_after(1000);
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    assert_eq!(w.run(&n, &mut job, &Cancel::new(), &mut |_| {}).sent, 1);
    assert_eq!(w.fake.puts(), 2);
}

#[test]
fn cancel_stops_mid_upload_and_the_rest_resumes_later() {
    let w = world(4);
    let n = w.sign_in();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    let n_small = Nexxara::new(&w.fake.url, Box::new(FileStore::new(w.secrets.clone()))).with_backoff(FAST);
    w.fake.slow_uploads(Some(Duration::from_millis(400)));
    let cancel = Cancel::new();
    let c2 = cancel.clone();
    let rep = w.run(&n_small, &mut job, &cancel, &mut |p| {
        if p.bytes > 0.0 {
            c2.cancel();
        }
    });
    assert!(rep.cancelled, "{rep:?}");
    assert_eq!(rep.sent, 0);
    assert_eq!(rep.pending, 4);
    assert!(w.fake.photos().is_empty(), "nothing half-added");
    let mut saved = publish::unfinished_jobs(&w.jobs).into_iter().next().expect("the job waits to be resumed");
    assert_eq!(saved.id, job.id);
    w.fake.slow_uploads(None);
    let rep = w.run(&n, &mut saved, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.sent, rep.pending, rep.cancelled), (4, 0, false));
    assert_eq!(w.fake.photos().len(), 4);
}

#[test]
fn busy_answers_are_retried_and_errors_that_end_a_job_say_why() {
    let w = world(2);
    let n = w.sign_in();
    // Two 503s then fine: retried with backoff.
    w.fake.fail_next("/api/photos/presigned-url", 503, 2);
    w.fake.fail_next("/api/photos/confirm-upload", 429, 1);
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.sent, 2, "{rep:?}");
    assert_eq!(w.fake.hits("/api/photos/presigned-url"), 3);

    // Always down: the batch fails with the reason, the job stays to resume.
    let w = world(1);
    let n = w.sign_in();
    w.fake.fail_next("/api/photos/presigned-url", 502, 99);
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.failed, 1);
    assert!(rep.results[0].error.as_deref().unwrap().contains("gave up after 3 tries"), "{rep:?}");

    // Another company's gallery: refused, and the job says so.
    let w = world(1);
    let n = w.sign_in();
    let other = Destination {
        id: OTHER_EDITION.into(),
        name: "Private".into(),
        group: "Other".into(),
        subgroup: "x".into(),
        date: None,
        url: None,
        admin_url: None,
        protected: false,
    };
    let mut job = Job::new("nexxara", &w.fake.url, other, SendAs::Original, Share::default(), &w.photos());
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert!(rep.problem.as_deref().unwrap().contains("do not have access"), "{rep:?}");
    assert_eq!(rep.pending, 1);
    assert!(w.fake.photos().is_empty());

    // Revoked in the profile: the job stops, asks to sign in again, and the token is forgotten.
    let w = world(2);
    let n = w.sign_in();
    let dest = w.day1(&n);
    w.fake.revoke_all();
    let mut job = Job::new("nexxara", &w.fake.url, dest, SendAs::Original, Share::default(), &w.photos());
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert!(rep.problem.as_deref().unwrap().contains("sign in again"), "{rep:?}");
    assert!(n.account().unwrap().is_none());

    // A photo gone from the disk fails alone.
    let w = world(2);
    let n = w.sign_in();
    let mut photos = w.photos();
    photos.push(w.day.join("GONE.JPG"));
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &photos);
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.sent, rep.failed), (2, 1));
    assert!(rep.results.iter().any(|r| r.photo.ends_with("GONE.JPG") && r.error.as_deref().unwrap().contains("isn't there")));
}

#[test]
fn a_web_size_render_goes_in_place_of_the_original_and_leaves_no_temporary_file() {
    let w = world(0);
    jpeg(&w.day.join("BIG.JPG"), 9, 3000, 2000, "2026:11:08 10:00:00", None);
    let n = w.sign_in();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Web, Share::default(), &w.photos());
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.sent, 1, "{rep:?}");
    assert_eq!(rep.results[0].note.as_deref(), Some("rendered as a JPEG"));
    let p = &w.fake.photos()[0];
    let st = w.fake.state();
    let bytes = st.objects.get(&p.key).unwrap();
    let img = image::load_from_memory(bytes).unwrap();
    assert_eq!((img.width(), img.height()), (2560, 1707), "long edge 2560");
    assert_eq!(p.metadata["capturedAt"], "2026-11-08T10:00:00.000");
    drop(st);
    let leftovers: Vec<_> =
        std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(&job.id)).collect();
    assert!(leftovers.is_empty(), "the render folder is gone");
    // The same render again is recognised without a second photo.
    let mut again = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Web, Share::default(), &w.photos());
    assert_eq!(w.run(&n, &mut again, &Cancel::new(), &mut |_| {}).duplicates, 1);
}

/// With "watermarks" ticked, the rendered JPEG carries the saved watermarks in its corner (bottom left
/// here) and is a different upload from the same render without it; an original that goes as it is
/// never has it.
#[test]
fn a_ticked_watermark_goes_on_the_rendered_jpeg_only() {
    use shotseer::develop::export::{Corner, watermark::SavedWatermark};
    let w = world(0);
    let grey = image::RgbImage::from_pixel(600, 400, image::Rgb([128, 128, 128]));
    grey.save_with_format(w.day.join("GREY.JPG"), image::ImageFormat::Jpeg).unwrap();
    let logo = w.root.parent().unwrap().join("logo.png");
    image::RgbaImage::from_pixel(60, 20, image::Rgba([255, 0, 0, 255])).save(&logo).unwrap();
    let kept = shotseer::develop::export::watermark::store_picture(&logo, &w.root.parent().unwrap().join("watermarks")).unwrap();
    let mark = vec![
        SavedWatermark { image: kept.display().to_string(), corner: Corner::BottomLeft, size: 0.2, opacity: 1.0, ..Default::default() }
            .watermark(),
    ];
    let n = w.sign_in();
    let fetch = |i: usize| {
        let p = &w.fake.photos()[i];
        image::load_from_memory(w.fake.state().objects.get(&p.key).unwrap()).unwrap().to_rgb8()
    };
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Full, Share::default(), &w.photos()).with_watermarks(mark.clone());
    assert_eq!(w.run(&n, &mut job, &Cancel::new(), &mut |_| {}).sent, 1);
    let img = fetch(0);
    let red = |x: u32, y: u32| {
        let p = img.get_pixel(x, y);
        p[0] > 200 && p[1] < 80
    };
    assert!(red(12 + 30, 400 - 12 - 10), "the logo bottom left");
    assert!(!red(600 - 12 - 30, 400 - 12 - 10) && !red(42, 22), "nowhere else");
    let mut plain = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Full, Share::default(), &w.photos());
    let rep = w.run(&n, &mut plain, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.sent, rep.duplicates), (1, 0), "without the watermark it's another picture: {rep:?}");
    let mut orig = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos()).with_watermarks(mark);
    let rep = w.run(&n, &mut orig, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.results[0].note, None, "the original went as it is");
}

/// Contract v1.1: the companies a gallery can be created in, and creating one is idempotent on
/// company + event + gallery names (case and spacing blind); another company's is refused.
#[test]
fn create_edition_is_idempotent_and_only_where_the_user_may() {
    let w = world(0);
    let n = w.sign_in();
    let companies = n.companies().unwrap();
    assert_eq!(
        companies.iter().map(|c| (c.id.as_deref(), c.name.as_str())).collect::<Vec<_>>(),
        [(Some(COMPANY), "Zack Events"), (None, "No company")]
    );
    let new = NewEdition {
        company_id: Some(COMPANY.into()),
        event_name: Some("Winter Ball".into()),
        edition_name: "Night 1".into(),
        starts_at: Some("2026-12-05".into()),
        timezone: Some("Australia/Sydney".into()),
        ..Default::default()
    };
    let first = n.create_edition(&new).unwrap();
    assert!(first.created && first.event_created, "{first:?}");
    assert_eq!(first.company_id.as_deref(), Some(COMPANY));
    let again =
        n.create_edition(&NewEdition { event_name: Some("winter  BALL".into()), edition_name: "night 1".into(), ..new.clone() }).unwrap();
    assert_eq!(again.id, first.id, "the same names give the same gallery");
    assert!(!again.created && !again.event_created);
    let night2 = n.create_edition(&NewEdition { edition_name: "Night 2".into(), ..new.clone() }).unwrap();
    assert!(night2.created && !night2.event_created, "a second gallery of the same event");
    assert_eq!(night2.event_id, first.event_id);
    assert_eq!(w.fake.made().len(), 2);
    assert_eq!(w.fake.made()[0].starts.as_deref(), Some("2026-12-05"));

    // The gallery is then one the user can upload to.
    let d = n.destinations().unwrap();
    let made = d.iter().find(|d| d.id == first.id).expect("listed");
    assert_eq!((made.group.as_str(), made.subgroup.as_str(), made.name.as_str()), ("Zack Events", "Winter Ball", "Night 1"));

    // An existing seeded gallery comes back as it is.
    let day1 =
        n.create_edition(&NewEdition { event_name: Some("Summer Gala".into()), edition_name: "Day 1".into(), ..new.clone() }).unwrap();
    assert_eq!((day1.id.as_str(), day1.created), (EDITION, false));

    let refused = n.create_edition(&NewEdition { company_id: Some(OTHER_COMPANY.into()), ..new.clone() }).unwrap_err();
    assert!(refused.to_string().contains("can't create galleries"), "{refused}");
    assert_eq!(w.fake.made().len(), 2, "nothing created where refused");
}

fn png_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(40, 20, |x, _| image::Rgba([255, 255, 255, (x * 6) as u8]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Contract v1.1: a gallery's watermark goes as PNG/JPEG/WebP with its corner and opacity; an SVG
/// is refused by Nexxara, so Shotseer draws it as a PNG first; another company's gallery refuses.
#[test]
fn gallery_watermark_is_set_and_an_svg_goes_as_a_png() {
    let w = world(0);
    let n = w.sign_in();
    let png = png_bytes();
    let mark = EditionWatermark {
        bytes: png.clone(),
        mime: "image/png".into(),
        file_name: "Studio Logo.png".into(),
        position: "bottom-left".into(),
        opacity: 0.9,
    };
    let set = n.set_edition_watermark(EDITION, &mark).unwrap();
    assert_eq!((set.position.as_str(), set.content_type.as_str(), set.file_name.as_str()), ("bottom-left", "image/png", "Studio Logo.png"));
    assert!((set.opacity - 0.9).abs() < 1e-6);
    let stored = w.fake.mark(EDITION).unwrap();
    assert_eq!(stored.bytes, png, "the picture's bytes, as they were");
    assert_eq!((stored.position.as_str(), stored.file_name.as_str()), ("bottom-left", "Studio Logo.png"));

    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" rx="20" fill="white" fill-opacity="0.8"/></svg>"#;
    let raw = EditionWatermark { bytes: svg.to_vec(), mime: "image/svg+xml".into(), file_name: "logo.svg".into(), ..mark.clone() };
    let e = n.set_edition_watermark(EDITION, &raw).unwrap_err();
    assert!(e.to_string().contains("SVG"), "{e}");
    let drawn = shotseer::develop::export::watermark::svg_to_png(svg, 800).unwrap();
    let img = image::load_from_memory(&drawn).unwrap();
    assert_eq!((img.width(), img.height()), (800, 400), "drawn at the asked width, its shape kept");
    let set =
        n.set_edition_watermark("ed-day-2", &EditionWatermark { bytes: drawn, file_name: "logo.png".into(), ..mark.clone() }).unwrap();
    assert_eq!(set.content_type, "image/png");

    let e = n.set_edition_watermark(OTHER_EDITION, &mark).unwrap_err();
    assert!(e.to_string().contains("permission"), "{e}");
    assert!(w.fake.mark(OTHER_EDITION).is_none());
}

/// Contract v1.1: each photo carries the bracket it was given (decided per photo), photos given
/// none carry none, and a resumed job keeps them.
#[test]
fn brackets_go_per_photo_and_are_absent_when_not_given() {
    let w = world(3);
    let n = w.sign_in();
    let photos = w.photos();
    let dance = Bracket::named("First Dance!").unwrap();
    assert_eq!(dance.key, "first-dance");
    let speeches = Bracket { order: Some(2), ..Bracket::named("Speeches").unwrap() };
    let map: std::collections::HashMap<PathBuf, Bracket> =
        [(photos[0].clone(), dance.clone()), (photos[1].clone(), speeches.clone())].into_iter().collect();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &photos).with_brackets(&map);
    // Interrupted after the first batch would leave this on disk: the brackets are in the job.
    publish::save_job(&w.jobs, &job).unwrap();
    let saved = publish::load_job(&w.jobs, &job.id).unwrap();
    assert_eq!(saved.items[1].bracket.as_ref(), Some(&speeches));
    assert!(saved.items[2].bracket.is_none());

    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.sent, 3, "{rep:?}");
    let sent = w.fake.photos();
    let by = |name: &str| sent.iter().find(|p| p.file_name == name).unwrap().metadata.clone();
    assert_eq!(by("DSC00100.JPG")["bracket"], serde_json::json!({ "key": "first-dance", "name": "First Dance!" }));
    assert_eq!(by("DSC00101.JPG")["bracket"], serde_json::json!({ "key": "speeches", "name": "Speeches", "order": 2 }));
    assert!(by("DSC00102.JPG").get("bracket").is_none(), "no bracket given, none sent");
}

#[test]
fn bracket_keys_are_stable_ascii() {
    assert_eq!(publish::bracket_key("  First Dance – Town Hall! "), "first-dance-town-hall");
    assert_eq!(publish::bracket_key("Café"), "cafu00e9");
    assert_eq!(publish::bracket_key("!!!"), "");
    assert!(Bracket::named("   ").is_none());
    assert!(publish::bracket_key(&"a b ".repeat(80)).len() <= 100);
}

/// Contract v1.2: the photos a gallery has, listed with the names and keys they went with.
#[test]
fn a_gallerys_photos_are_listed_with_their_names_and_keys() {
    let w = world(2);
    let n = w.sign_in();
    let seeded = w.fake.seed_photo(EDITION, "DSC09999.jpg", "blake3:seeded", serde_json::json!({}));
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &w.photos());
    assert_eq!(w.run(&n, &mut job, &Cancel::new(), &mut |_| {}).sent, 2);
    let listed = n.edition_photos(EDITION).unwrap();
    assert_eq!(listed.len(), 3);
    assert!(listed.iter().any(|p| p.id == seeded && p.content_hash.as_deref() == Some("blake3:seeded")));
    let sent = w.fake.photos();
    for p in &listed {
        let f = sent.iter().find(|s| s.id == p.id).unwrap();
        assert_eq!((&p.file_name, &p.content_hash), (&f.file_name, &f.content_hash));
    }
    assert!(n.edition_photos(OTHER_EDITION).is_err(), "not a gallery the user may upload to");
}

/// Contract v1.2: a re-edited photo takes over its gallery photo (same id, bracket kept, old
/// object gone); unchanged ones are skipped; the record of what each photo became is kept, and a
/// photo sent before Shotseer kept records is matched by its name.
#[test]
fn a_changed_photo_replaces_its_gallery_photo_and_an_unchanged_one_is_skipped() {
    use shotseer::publish::records;
    use shotseer::publish::replace::{self, Action, Local, MatchedBy};
    let w = world(3);
    let n = w.sign_in();
    let photos = w.photos();
    let dance = Bracket::named("First Dance").unwrap();
    let map: std::collections::HashMap<PathBuf, Bracket> = [(photos[0].clone(), dance.clone())].into_iter().collect();
    // Two photos went through Shotseer; the third was in the gallery already, from elsewhere.
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &photos[..2]).with_brackets(&map);
    assert_eq!(w.run(&n, &mut job, &Cancel::new(), &mut |_| {}).sent, 2);
    let third = w.fake.seed_photo(EDITION, "dsc00102.jpg", "blake3:from-the-web", serde_json::json!({}));
    let recs = records::for_edition(&records::path_beside(&w.jobs), &w.fake.url, EDITION);
    assert_eq!(recs.len(), 2, "each photo sent is remembered: {recs:?}");
    let before = w.fake.photos();
    let id0 = before.iter().find(|p| p.file_name == "DSC00100.JPG").unwrap().id.clone();
    let key0 = before.iter().find(|p| p.id == id0).unwrap().key.clone();

    // A new look for the first photo (its file changes); the second is as it was.
    jpeg(&photos[0], 99, 320, 240, "2026:11:08 18:30:12", Some("+10:00"));
    let locals: Vec<Local> = photos
        .iter()
        .map(|p| {
            let (as_is, content_hash, _) = publish::gather::content_key(p, SendAs::Original, &[]).unwrap();
            Local { photo: p.clone(), content_hash, file_name: publish::gather::sent_name(p, as_is.as_deref()) }
        })
        .collect();
    let remote = n.edition_photos(EDITION).unwrap();
    let plan = replace::plan(&locals, &remote, &recs, true);
    assert_eq!(plan.iter().map(|i| i.action).collect::<Vec<_>>(), [Action::Replace, Action::Skip, Action::Replace]);
    assert_eq!((plan[0].remote_id.as_deref(), plan[0].matched_by), (Some(id0.as_str()), Some(MatchedBy::Record)));
    assert_eq!((plan[2].remote_id.as_deref(), plan[2].matched_by), (Some(third.as_str()), Some(MatchedBy::Name)));

    let going: Vec<PathBuf> = plan.iter().filter(|i| i.action != Action::Skip).map(|i| PathBuf::from(&i.photo)).collect();
    let replaces: std::collections::HashMap<PathBuf, String> =
        plan.iter().filter(|i| i.action == Action::Replace).map(|i| (PathBuf::from(&i.photo), i.remote_id.clone().unwrap())).collect();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &going).with_replacements(&replaces);
    // Interrupted jobs keep what each photo replaces.
    publish::save_job(&w.jobs, &job).unwrap();
    assert_eq!(publish::load_job(&w.jobs, &job.id).unwrap().items[0].replaces.as_deref(), Some(id0.as_str()));
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.sent, rep.replaced, rep.duplicates, rep.failed), (0, 2, 0, 0), "{rep:?}");
    assert!(rep.results.iter().all(|r| r.replaced));

    let after = w.fake.photos();
    assert_eq!(after.len(), 3, "replaced in place, nothing added");
    let p0 = after.iter().find(|p| p.id == id0).unwrap();
    assert_eq!(p0.replaced, 1);
    assert_eq!(p0.content_hash.as_deref(), Some(locals[0].content_hash.as_str()));
    assert_eq!(p0.metadata["bracket"]["key"], "first-dance", "its bracket stays");
    assert!(!w.fake.state().objects.contains_key(&key0), "the old file is gone");
    assert_eq!(after.iter().find(|p| p.id == third).unwrap().replaced, 1);
    // What each photo is now is remembered (the third by its record from now on).
    let recs = records::for_edition(&records::path_beside(&w.jobs), &w.fake.url, EDITION);
    assert_eq!(recs.len(), 3);
    assert_eq!(recs.iter().find(|r| r.remote_id == third).unwrap().content_hash, locals[2].content_hash);

    // Sending the same replacement again changes nothing.
    let mut again = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &going).with_replacements(&replaces);
    let rep = w.run(&n, &mut again, &Cancel::new(), &mut |_| {});
    assert_eq!((rep.replaced, rep.duplicates), (0, 2), "{rep:?}");
    assert_eq!(w.fake.photos().iter().find(|p| p.id == id0).unwrap().replaced, 1);
}

/// A bracket given with a replacement moves the photo there; replacing a photo that isn't in the
/// gallery, or with a file that is another of its photos, fails that batch and adds nothing.
#[test]
fn a_replacement_with_a_bracket_moves_and_bad_replacements_fail() {
    let w = world(2);
    let n = w.sign_in();
    let photos = w.photos();
    let a = w.fake.seed_photo(EDITION, "DSC00100.jpg", "blake3:old-a", serde_json::json!({ "bracket": { "key": "old", "name": "Old" } }));
    let encore = Bracket::named("Encore").unwrap();
    let map: std::collections::HashMap<PathBuf, Bracket> = [(photos[0].clone(), encore)].into_iter().collect();
    let reps: std::collections::HashMap<PathBuf, String> = [(photos[0].clone(), a.clone())].into_iter().collect();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &photos[..1])
        .with_brackets(&map)
        .with_replacements(&reps);
    assert_eq!(w.run(&n, &mut job, &Cancel::new(), &mut |_| {}).replaced, 1);
    assert_eq!(w.fake.photos().iter().find(|p| p.id == a).unwrap().metadata["bracket"]["key"], "encore");

    // A photo the gallery doesn't have: 404 for the batch.
    let gone: std::collections::HashMap<PathBuf, String> = [(photos[1].clone(), "ph-nowhere".to_string())].into_iter().collect();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &photos[1..]).with_replacements(&gone);
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.failed, 1, "{rep:?}");
    assert!(rep.results[0].error.as_deref().unwrap_or("").contains("not found"));

    // The file of photo a, sent as a replacement of another photo: a conflict.
    let b = w.fake.seed_photo(EDITION, "DSC00101.jpg", "blake3:old-b", serde_json::json!({}));
    let clash: std::collections::HashMap<PathBuf, String> = [(photos[0].clone(), b)].into_iter().collect();
    let mut job = Job::new("nexxara", &w.fake.url, w.day1(&n), SendAs::Original, Share::default(), &photos[..1]).with_replacements(&clash);
    let rep = w.run(&n, &mut job, &Cancel::new(), &mut |_| {});
    assert_eq!(rep.failed, 1, "{rep:?}");
    assert!(rep.results[0].error.as_deref().unwrap_or("").contains("already photo"));
    assert_eq!(w.fake.photos().len(), 2, "nothing added");
}
