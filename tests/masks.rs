//! The person cut-out worker (ADR 0033) against the fake one (`shotseer tools fake-masks`): no
//! model, no download. One test, in steps: the worker, the cache and the background queue are one
//! per process, and so are the environment variables that pick them.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test")]

use image::{GrayImage, Rgb, RgbImage};
use shotseer::masks::{self, Concept, cutout};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A picture with a red block (what the fake cuts out) at `x0..x1`, and `seed` in a corner so
/// pictures differ by content.
fn picture(x0: u32, x1: u32, seed: u8) -> RgbImage {
    RgbImage::from_fn(64, 48, |x, y| {
        if (x0..x1).contains(&x) && (8..40).contains(&y) {
            Rgb([255, 40, 40])
        } else if (x, y) == (0, 0) {
            Rgb([0, seed, 0])
        } else {
            Rgb([20, 90, 160])
        }
    })
}

fn expected(img: &RgbImage) -> GrayImage {
    GrayImage::from_fn(img.width(), img.height(), |x, y| image::Luma([if img.get_pixel(x, y)[0] > 127 { 255 } else { 0 }]))
}

fn set(name: &str, v: impl AsRef<std::ffi::OsStr>) {
    // SAFETY: this binary's only test, one thread, before anything reads them.
    unsafe { std::env::set_var(name, v) };
}

#[test]
fn the_worker_stays_loaded_queues_and_degrades() {
    let tmp = tempfile::tempdir().unwrap();
    set("SHOTSEER_MASKS_CACHE", tmp.path().join("cache"));
    set("SHOTSEER_COMPONENTS", tmp.path().join("components")); // nothing installed
    let worker = serde_json::to_string(&[env!("CARGO_BIN_EXE_shotseer"), "tools", "fake-masks"]).unwrap();

    // Not installed: no cut-out, and the subject concept has no other source.
    assert!(matches!(cutout::get(&picture(10, 30, 1), None), cutout::Cut::No));
    assert!(masks::mask(&picture(10, 30, 1), Concept::Subject, None).is_none());
    assert_eq!(masks::person_tag(), "cutout=none");

    // Made on the spot (the CLI's way), by one worker for every picture.
    set("SHOTSEER_TEST_MASK_WORKER", &worker);
    assert_eq!(masks::person_tag(), "cutout=test");
    let a = picture(10, 30, 2);
    let cutout::Cut::Ready(m) = cutout::get(&a, None) else { panic!("a cut-out") };
    assert_eq!(m, expected(&a));
    let pid = cutout::worker_pid().expect("a worker running");
    let b = picture(20, 50, 3);
    let cutout::Cut::Ready(m) = cutout::get(&b, None) else { panic!("a cut-out") };
    assert_eq!(m, expected(&b));
    assert_eq!(cutout::worker_pid(), Some(pid), "the model stays loaded");
    let f = masks::mask(&b, Concept::Subject, None).expect("the subject");
    assert_eq!((f.source, f.provisional), ("birefnet", false));

    // Kept by content: a stopped worker isn't needed for a picture it has done.
    cutout::stop();
    assert!(matches!(cutout::get(&a, None), cutout::Cut::Ready(_)));
    assert_eq!(cutout::worker_pid(), None);

    // In the background (the app's way): queued, then landed, then there.
    masks::work_in_background(true);
    let landed: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let l = landed.clone();
    masks::on_landed(move |p| l.lock().unwrap().push(p.to_path_buf()));
    let c = picture(5, 15, 4);
    let photo = Path::new("/photos/DSC01896.ARW");
    assert!(matches!(cutout::get(&c, Some(photo)), cutout::Cut::Queued));
    assert!(matches!(cutout::get(&c, Some(photo)), cutout::Cut::Queued), "asked twice, queued once");
    let until = Instant::now() + Duration::from_secs(30);
    while landed.lock().unwrap().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(*landed.lock().unwrap(), vec![photo.to_path_buf()], "told once, with the photo");
    assert!(matches!(cutout::get(&c, Some(photo)), cutout::Cut::Ready(_)));
    assert_eq!(cutout::queued(), 0);
    masks::work_in_background(false);

    // A worker that dies mid-session: that picture fails (Vision's stands in, not kept), the next
    // one starts a new worker.
    cutout::stop();
    set("SHOTSEER_FAKE_MASKS", "die-after=1");
    assert!(matches!(cutout::get(&picture(1, 9, 5), None), cutout::Cut::Ready(_)));
    let first = cutout::worker_pid();
    assert!(matches!(cutout::get(&picture(1, 9, 6), None), cutout::Cut::Failed));
    assert!(matches!(cutout::get(&picture(1, 9, 6), None), cutout::Cut::Failed), "not tried again this session");
    assert!(matches!(cutout::get(&picture(1, 9, 7), None), cutout::Cut::Ready(_)), "a new worker");
    assert_ne!(cutout::worker_pid(), first);

    // What the worker wrote can't be used (not a picture, the wrong size): that picture is failed
    // for the session, not asked for again and again, and the worker stays.
    // (The worker exits on its next picture, so asking it again would show as a new worker.)
    for (flag, seed) in [("garbage", 20u8), ("bad-size", 21)] {
        cutout::stop();
        set("SHOTSEER_FAKE_MASKS", format!("{flag},die-after=1"));
        let p = picture(3, 12, seed);
        assert!(matches!(cutout::get(&p, None), cutout::Cut::Failed), "{flag}");
        let pid = cutout::worker_pid();
        assert!(pid.is_some(), "{flag}: the worker answered, so it stays");
        assert!(matches!(cutout::get(&p, None), cutout::Cut::Failed), "{flag}: not tried again this session");
        assert_eq!(cutout::worker_pid(), pid, "{flag}: the worker wasn't asked again");
    }

    // A worker that hangs: the picture fails after the answer timeout, the worker is killed and
    // reaped, and the next picture gets a new one at once instead of waiting it out too.
    cutout::stop();
    set("SHOTSEER_TEST_MASK_ANSWER_MS", "500");
    set("SHOTSEER_FAKE_MASKS", "hang");
    let t = Instant::now();
    assert!(matches!(cutout::get(&picture(4, 14, 30), None), cutout::Cut::Failed));
    let hung = cutout::worker_pid();
    assert!(t.elapsed() < Duration::from_secs(10), "within the timeout");
    assert_eq!(hung, None, "the hung worker is gone");
    set("SHOTSEER_FAKE_MASKS", "");
    let t = Instant::now();
    assert!(matches!(cutout::get(&picture(4, 14, 31), None), cutout::Cut::Ready(_)), "a new worker");
    assert!(t.elapsed() < Duration::from_secs(10));
    set("SHOTSEER_TEST_MASK_ANSWER_MS", "120000");

    // A model that won't load: every picture fails, quickly (not retried for a while).
    cutout::stop();
    set("SHOTSEER_FAKE_MASKS", "no-model");
    assert!(matches!(cutout::get(&picture(2, 8, 8), None), cutout::Cut::Failed));
    let t = Instant::now();
    assert!(matches!(cutout::get(&picture(2, 8, 9), None), cutout::Cut::Failed));
    assert!(t.elapsed() < Duration::from_secs(1), "no second start");
    let f = masks::mask(&picture(2, 8, 9), Concept::Subject, None);
    assert!(f.is_none(), "nothing else offers the subject");
    cutout::stop();
}
