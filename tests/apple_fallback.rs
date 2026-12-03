//! macOS: with the Apple-framework routes off (`SIFTSHOT_APPLE=0`), everything degrades instead of
//! failing: HEIF is read by the pure-Rust `craft-heif` (the route Windows and Linux take), clips fall back to ffmpeg, card events to the poll.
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
    let img = siftshot::preview::decode(&heic, 64).expect("craft-heif reads Apple's HEIC without ImageIO");
    assert_eq!(img.dimensions(), (64, 48));
    let p = img.get_pixel(32, 24).0;
    assert!(p[0].abs_diff(200) < 12 && p[1].abs_diff(100) < 12 && p[2].abs_diff(50) < 12, "colours kept: {p:?}");
    assert_eq!(siftshot::preview::undecodable(&heic), None);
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
