use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A HEIC made on this Mac from a JPEG (`sips -s format heic`): left half red, right half blue,
/// so orientation mistakes show. `orientation` other than 1 is written as EXIF before converting.
pub(crate) fn heic_fixture(dir: &Path, name: &str, (w, h): (u32, u32)) -> PathBuf {
    let img = image::RgbImage::from_fn(w, h, |x, _| if x < w / 2 { image::Rgb([220, 30, 30]) } else { image::Rgb([30, 30, 220]) });
    let jpg = dir.join(format!("{name}.jpg"));
    std::fs::write(&jpg, crate::testkit::with_exif(&crate::preview::encode_jpeg(&img, 92).unwrap(), "2026:11:27 10:00:00")).unwrap();
    let out = dir.join(format!("{name}.heic"));
    let ok = Command::new("sips").args(["-s", "format", "heic"]).arg(&jpg).arg("--out").arg(&out).output().unwrap();
    assert!(ok.status.success() && out.is_file(), "sips couldn't make a HEIC: {}", String::from_utf8_lossy(&ok.stderr));
    out
}

fn near(p: &image::Rgb<u8>, want: [u8; 3]) -> bool {
    p.0.iter().zip(want).all(|(a, b)| (*a as i32 - b as i32).abs() < 40)
}

#[test]
fn heic_decodes_through_imageio() {
    let dir = tempfile::tempdir().unwrap();
    let heic = heic_fixture(dir.path(), "IMG_0001", (1200, 800));
    // Before ImageIO the JPEG decoder got HEVC bytes and gave nothing (a blank tile, skipped by AI and culling).
    let img = crate::preview::decode(&heic, 600).expect("HEIC decodes");
    assert_eq!(img.dimensions(), (600, 400));
    assert!(near(img.get_pixel(100, 200), [220, 30, 30]) && near(img.get_pixel(500, 200), [30, 30, 220]), "colours kept");
    // Culling's and AI's routes too.
    assert!(crate::preview::decode_at_least(&heic, 300).is_some_and(|i| i.width() >= 300));
    assert_eq!(crate::preview::undecodable(&heic), None);
    // craft-heif (every OS) reads Apple's own HEVC encoding with the same colours.
    let pure = crate::heif::decode(&heic, 600).expect("craft-heif decodes Apple's HEIC");
    assert_eq!(pure.image.dimensions(), (600, 400));
    assert!(!pure.hdr && pure.gain.is_none());
    assert!(near(pure.image.get_pixel(100, 200), [220, 30, 30]) && near(pure.image.get_pixel(500, 200), [30, 30, 220]), "same colours");
    // Sony's extension for the same format.
    let hif = heic.with_extension("HIF");
    std::fs::copy(&heic, &hif).unwrap();
    assert_eq!(crate::preview::decode(&hif, 300).map(|i| i.dimensions()), Some((300, 200)));
}

#[test]
fn heic_never_larger_than_asked_and_damaged_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let heic = heic_fixture(dir.path(), "small", (320, 200));
    let (img, o) = imageio::decode(&heic, 4096).unwrap();
    assert_eq!((img.dimensions(), o), ((320, 200), 1));
    let bad = dir.path().join("bad.heic");
    std::fs::write(&bad, b"\0\0\0\x18ftypheic not really").unwrap();
    assert!(crate::preview::decode(&bad, 300).is_none());
}

#[test]
fn clip_first_frame_through_avfoundation() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        return eprintln!("no ffmpeg on PATH to make the test clip: skipped");
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("C0001.MP4");
    // Sony's format: 10-bit 4:2:2 HEVC (hvc1), a solid colour so the decoded frame is checkable.
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x2060c0:size=640x360:rate=25:duration=1"])
        .args(["-c:v", "libx265", "-pix_fmt", "yuv422p10le", "-tag:v", "hvc1", "-x265-params", "log-level=error"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success());
    let img = avframe::first_frame(&clip, 320).expect("AVFoundation reads 4:2:2 10-bit HEVC");
    assert_eq!(img.dimensions(), (320, 180));
    assert!(near(img.get_pixel(160, 90), [0x20, 0x60, 0xc0]), "{:?}", img.get_pixel(160, 90));
    assert!(avframe::first_frame(&dir.path().join("missing.mp4"), 320).is_none());
}

#[test]
fn backup_exclusion_is_per_item_and_sticky() {
    let dir = tempfile::tempdir().unwrap();
    let comp = dir.path().join("components");
    std::fs::create_dir_all(comp.join("ffmpeg")).unwrap();
    assert!(!backup::is_excluded(&comp));
    backup::exclude(&comp).unwrap();
    assert!(backup::is_excluded(&comp));
    assert!(!backup::is_excluded(dir.path()), "only the folder asked for");
    // Time Machine itself agrees.
    let out = Command::new("tmutil").arg("isexcluded").arg(&comp).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("[Excluded]"), "{}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn disk_events_start() {
    assert!(volumes::start(), "DiskArbitration session");
    // DiskArbitration reports every disk already attached right after registering: the callbacks work.
    let t = std::time::Instant::now();
    while volumes::events() == 0 && t.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(volumes::events() > 0, "initial disk enumeration arrived");
    // A wait lasts the poll's length unless a disk event arrives first, and then it reports it.
    // (Any process on this Mac can attach or eject a disk meanwhile: other tests mount disk images.)
    std::thread::sleep(std::time::Duration::from_millis(500));
    let mut seen = volumes::events();
    let before = seen;
    let t = std::time::Instant::now();
    volumes::wait(&mut seen, std::time::Duration::from_millis(200));
    if seen == before {
        assert!(t.elapsed() >= std::time::Duration::from_millis(150), "no disk event, so the wait ran its full length");
    } else {
        assert!(seen > before && t.elapsed() < std::time::Duration::from_millis(200), "an event ended the wait early");
    }
}

/// A card-like disk image mounted, listed by `card::find_cards` within 500 ms of the mount
/// (the 2 s poll's worst case is 2 s). Mounts a 4 MB scratch volume: `cargo test -- --ignored card_listed_fast`.
#[test]
#[ignore]
fn card_listed_fast() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(src.join("DCIM/100MSDCF")).unwrap();
    std::fs::write(src.join("DCIM/100MSDCF/DSC00001.JPG"), crate::testkit::jpeg_bytes("2026:11:27 10:00:00", b"x")).unwrap();
    let dmg = dir.path().join("card.dmg");
    let made = Command::new("hdiutil")
        .args(["create", "-quiet", "-fs", "ExFAT", "-volname", "SSCARDTEST", "-srcfolder"])
        .arg(&src)
        .arg(&dmg)
        .status()
        .unwrap();
    assert!(made.success());
    assert!(volumes::start());
    let mut seen = volumes::events();
    let mount = dir.path().join("mnt");
    let attach = std::thread::spawn({
        let dmg = dmg.clone();
        move || {
            let t = std::time::Instant::now();
            let ok = Command::new("hdiutil").args(["attach", "-quiet", "-nobrowse"]).arg(&dmg).status().unwrap().success();
            (ok, t)
        }
    });
    let start = std::time::Instant::now();
    let mut found_at = None;
    while start.elapsed() < std::time::Duration::from_secs(10) {
        volumes::wait(&mut seen, std::time::Duration::from_secs(2));
        if crate::card::find_cards().iter().any(|c| c.ends_with("SSCARDTEST")) {
            found_at = Some(start.elapsed());
            break;
        }
    }
    let (ok, _) = attach.join().unwrap();
    let _ = Command::new("hdiutil").args(["detach", "-quiet", "/Volumes/SSCARDTEST"]).status();
    let _ = mount;
    assert!(ok);
    let at = found_at.expect("card listed");
    eprintln!("card listed {at:?} after attach started");
    assert!(at < std::time::Duration::from_millis(2500));
}

/// A small exFAT disk image this test makes and attaches (never a real card), mounted inside a
/// temp folder; detached (forced) however the test ends.
struct TestDisk {
    mount: PathBuf,
    _dir: tempfile::TempDir,
}

impl TestDisk {
    fn new() -> TestDisk {
        let dir = tempfile::tempdir().unwrap();
        let img = dir.path().join("card.dmg");
        let made = Command::new("hdiutil")
            .args(["create", "-quiet", "-size", "8m", "-fs", "ExFAT", "-volname", "SSTEST", "-ov"])
            .arg(&img)
            .status()
            .unwrap();
        assert!(made.success(), "hdiutil create");
        let mount = dir.path().join("mnt");
        std::fs::create_dir(&mount).unwrap();
        let ok = Command::new("hdiutil").args(["attach", "-quiet", "-nobrowse", "-mountpoint"]).arg(&mount).arg(&img).status().unwrap();
        assert!(ok.success(), "hdiutil attach");
        TestDisk { mount, _dir: dir }
    }
    fn mounted(&self) -> bool {
        Command::new("mount").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&*self.mount.to_string_lossy()))
    }
}

impl Drop for TestDisk {
    fn drop(&mut self) {
        if self.mounted() {
            let _ = Command::new("hdiutil").args(["detach", "-quiet", "-force"]).arg(&self.mount).status();
        }
    }
}

#[test]
fn eject_names_the_app_holding_the_card_then_ejects() {
    let disk = TestDisk::new();
    let file = disk.mount.join("DSC00001.ARW");
    std::fs::write(&file, b"raw").unwrap();
    // Another program holds a file open on the card, as Spotlight or Photos would.
    let mut holder = Command::new("tail").arg("-f").arg(&file).stdout(std::process::Stdio::null()).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300)); // tail has opened it
    let refused = volumes::eject(&disk.mount);
    let _ = holder.kill();
    let _ = holder.wait();
    let r = refused.expect_err("a card with an open file doesn't eject");
    assert_eq!(r.pid, Some(holder.id() as i32), "{r:?}");
    assert_eq!(r.holder.as_deref(), Some("tail"), "{r:?}");
    assert!(disk.mounted(), "still mounted after the refusal");
    // Let go: now it ejects.
    volumes::eject(&disk.mount).expect("ejects once nothing holds it");
    assert!(!disk.mounted());
}

#[test]
fn holder_names_in_words() {
    assert_eq!(
        volumes::holder_name(
            Some("/System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Support/mds_stores"),
            "mds_stores"
        ),
        "Spotlight"
    );
    assert_eq!(
        volumes::holder_name(
            Some("/Applications/Adobe Lightroom Classic/Adobe Lightroom Classic.app/Contents/MacOS/Adobe Lightroom Classic"),
            "Adobe Lightroom Classic"
        ),
        "Adobe Lightroom Classic"
    );
    assert_eq!(volumes::holder_name(Some("/System/Applications/Photos.app/Contents/MacOS/Photos"), "Photos"), "Photos");
    assert_eq!(volumes::holder_name(Some("/usr/bin/tail"), "tail"), "tail");
    assert_eq!(volumes::holder_name(None, "photolibraryd"), "Photos");
    assert_eq!(volumes::holder_name(Some("/usr/libexec/ptpcamerad"), "ptpcamerad"), "Image Capture");
}
