//! fixture_card <dir>: the synthetic card the Windows UI test imports (`cargo xtask e2e`).
//! 16 RAW+JPEG pairs (real pictures, 3000×2000, with embedded previews; five with GPS) on 8 Nov 2026 and
//! 3 Sony clips (real 6 s H.264 if ffmpeg is installed, the middle one red after 3 s) on 30 Oct 2026.
//!
//! With `SHOTSEER_FIXTURE_PHOTOS=<dir>` (the website's screenshots, `cargo xtask site-shots`) the 16 pairs are
//! real photographs instead: `<dir>/site-photos.json` (a copy of e2e/site-photos.json) lists them in order,
//! each downloaded as `<dir>/<sha1>.jpg`; they keep their own time of day on the same date, and the same
//! five carry the GPS of the place they were taken. Its `clips` (excerpts of public-domain films, downloaded as
//! `<dir>/<sha256>.webm`) replace the 3 synthetic clips, encoded the same way (the last as 10-bit 4:2:2 HEVC).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use shotseer::testkit::{Card, Exif};

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: fixture_card <dir>"));
    let _ = std::fs::remove_dir_all(&dir);
    let card = Card::new(&dir);
    let real = std::env::var_os("SHOTSEER_FIXTURE_PHOTOS").map(std::path::PathBuf::from);
    match &real {
        Some(photos) => real_photos(&card, photos),
        None => synthetic_photos(&card),
    }
    for (i, t) in ["2026-10-30T17:05:12+10:00", "2026-10-30T18:21:40+10:00", "2026-10-30T19:23:11+10:00"].iter().enumerate() {
        // The last clip is 10-bit 4:2:2 HEVC like a Sony A7 V: the player streams a preview for it.
        // The middle one turns red after 3 s: clip search (G-X5) finds that moment by look.
        let name = format!("C{:04}", 2039 + i);
        match (&real, i) {
            (Some(dir), _) => real_clip(&card, dir, i, &name, t),
            (None, 1) => card.video_red_after(&name, t, 100 + i as u64, 3),
            (None, _) => card.video_as(&name, t, 100 + i as u64, i == 2),
        };
    }
    println!("{}: 16 photo pairs + 3 clips", dir.display());
}

fn synthetic_photos(card: &Card) {
    for i in 0..16u64 {
        let taken = format!("2026:11:08 {:02}:{:02}:00", 14 + i / 6, (i % 6) * 9);
        let name = format!("DSC{:05}", 9810 + i);
        // Stream MAP: five were taken with GPS, three on Bondi Beach and two in Lisbon (the map, place names).
        match i {
            2..=4 => card.photo_at(&name, &taken, i + 1, (3000, 2000), 8, [-33.8915 + i as f64 * 1e-4, 151.2767]),
            5 | 6 => card.photo_at(&name, &taken, i + 1, (3000, 2000), 8, [38.7139, -9.1394 + i as f64 * 1e-4]),
            _ => card.photo(&name, &taken, i + 1, (3000, 2000), 8),
        };
    }
}

fn real_photos(card: &Card, dir: &std::path::Path) {
    let list: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("site-photos.json")).expect("site-photos.json")).expect("site-photos.json is JSON");
    let photos = list["photos"].as_array().expect("photos");
    assert_eq!(photos.len(), 16, "the fixture is 16 pairs");
    let gps = &list["place"]["gps"];
    let (lat, lon) = (gps[0].as_f64().expect("latitude"), gps[1].as_f64().expect("longitude"));
    for (i, p) in photos.iter().enumerate() {
        let sha1 = p["sha1"].as_str().expect("sha1");
        let bytes = std::fs::read(dir.join(format!("{sha1}.jpg"))).unwrap_or_else(|e| panic!("{sha1}.jpg: {e}"));
        let img = image::load_from_memory(&bytes).unwrap_or_else(|e| panic!("{sha1}.jpg: {e}")).to_rgb8();
        let time = &p["taken"].as_str().expect("taken")[11..];
        let mut exif = Exif::at(&format!("2026:11:08 {time}"));
        if (2..=6).contains(&i) {
            exif = exif.gps(lat + i as f64 * 1e-4, lon);
        }
        card.photo_of(&format!("DSC{:05}", 9810 + i), &img, &exif, i as u64 + 1, 8);
    }
}

/// The `i`th of the list's clips (an excerpt of a film), encoded like the synthetic one in its place.
fn real_clip<'a>(card: &'a Card, dir: &std::path::Path, i: usize, name: &str, created: &str) -> &'a Card {
    let list: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("site-photos.json")).expect("site-photos.json")).expect("site-photos.json is JSON");
    let clips = list["clips"].as_array().expect("clips");
    assert_eq!(clips.len(), 3, "the fixture has 3 clips");
    let c = &clips[i];
    let excerpt = &c["excerpt"];
    let source = dir.join(format!("{}.webm", excerpt["sha256"].as_str().expect("sha256")));
    let num = |k: &str| excerpt[k].as_f64().unwrap_or_else(|| panic!("excerpt.{k}"));
    card.video_from(name, created, &source, num("from"), num("secs"), num("centre_y"), i == 2)
}
