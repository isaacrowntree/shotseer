//! fixture_card <dir>: the synthetic card the Windows UI test imports (`cargo xtask e2e`).
//! 16 RAW+JPEG pairs (real pictures, 3000×2000, with embedded previews) on 8 Nov 2026 and
//! 3 Sony clips (real 2 s H.264 if ffmpeg is installed) on 30 Oct 2026.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: fixture_card <dir>"));
    let _ = std::fs::remove_dir_all(&dir);
    let card = siftshot::testkit::Card::new(&dir);
    for i in 0..16u64 {
        let taken = format!("2026:11:08 {:02}:{:02}:00", 14 + i / 6, (i % 6) * 9);
        card.photo(&format!("DSC{:05}", 9810 + i), &taken, i + 1, (3000, 2000), 8);
    }
    for (i, t) in ["2026-10-30T17:05:12+10:00", "2026-10-30T18:21:40+10:00", "2026-10-30T19:23:11+10:00"].iter().enumerate() {
        // The last clip is 10-bit 4:2:2 HEVC like a Sony A7 V: the player streams a preview for it.
        card.video_as(&format!("C{:04}", 2039 + i), t, 100 + i as u64, i == 2);
    }
    println!("{}: 16 photo pairs + 3 clips", dir.display());
}
