//! fixture_card <dir>: the synthetic card the Windows UI test imports (`cargo xtask e2e`).
//! 16 RAW+JPEG pairs (real pictures, 3000×2000, with embedded previews; five with GPS) on 8 Nov 2026 and
//! 3 Sony clips (real 6 s H.264 if ffmpeg is installed, the middle one red after 3 s) on 30 Oct 2026.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: fixture_card <dir>"));
    let _ = std::fs::remove_dir_all(&dir);
    let card = siftshot::testkit::Card::new(&dir);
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
    for (i, t) in ["2026-10-30T17:05:12+10:00", "2026-10-30T18:21:40+10:00", "2026-10-30T19:23:11+10:00"].iter().enumerate() {
        // The last clip is 10-bit 4:2:2 HEVC like a Sony A7 V: the player streams a preview for it.
        // The middle one turns red after 3 s: clip search (G-X5) finds that moment by look.
        match i {
            1 => card.video_red_after(&format!("C{:04}", 2039 + i), t, 100 + i as u64, 3),
            _ => card.video_as(&format!("C{:04}", 2039 + i), t, 100 + i as u64, i == 2),
        };
    }
    println!("{}: 16 photo pairs + 3 clips", dir.display());
}
