//! macOS: with the Apple-framework routes off (`SIFTSHOT_APPLE=0`), everything degrades instead of
//! failing: HEIF says why it has no preview, clips fall back to ffmpeg, card events to the poll.
#![cfg(target_os = "macos")]

use std::process::Command;

#[test]
fn apple_routes_off_degrade() {
    // SAFETY: this test binary has one test; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("SIFTSHOT_APPLE", "0") };
    let dir = tempfile::tempdir().unwrap();
    let jpg = dir.path().join("a.jpg");
    std::fs::write(&jpg, siftshot::preview::encode_jpeg(&image::RgbImage::from_pixel(64, 48, image::Rgb([200, 100, 50])), 90).unwrap())
        .unwrap();
    let heic = dir.path().join("a.heic");
    assert!(Command::new("sips").args(["-s", "format", "heic"]).arg(&jpg).arg("--out").arg(&heic).output().unwrap().status.success());
    assert!(siftshot::preview::decode(&heic, 64).is_none());
    assert!(siftshot::preview::undecodable(&heic).is_some_and(|m| m.contains("HEIF")), "a plain sentence instead of a blank tile");
    assert!(siftshot::apple::avframe::first_frame(&dir.path().join("x.mp4"), 64).is_none());
    // The card watcher's wait is the old poll.
    assert!(!siftshot::apple::volumes::start());
    let t = std::time::Instant::now();
    let mut seen = 0;
    siftshot::apple::volumes::wait(&mut seen, std::time::Duration::from_millis(100));
    assert!(t.elapsed() >= std::time::Duration::from_millis(100));
    // Clips still get a frame through ffmpeg when one is installed.
    if Command::new("ffmpeg").arg("-version").output().is_ok() {
        let clip = dir.path().join("c.mp4");
        assert!(
            Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=c=red:size=320x180:rate=25:duration=1", "-pix_fmt", "yuv420p"])
                .arg(&clip)
                .status()
                .unwrap()
                .success()
        );
        assert!(siftshot::preview::decode(&clip, 160).is_some(), "ffmpeg fallback");
    }
}
