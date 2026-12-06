//! The USB receiver with a fake camera: what the platform camera stacks report, without one.

use super::*;
use crate::config::Settings;
use std::time::Duration;

/// Object id → (file name, contents).
type Objects = HashMap<String, (Option<String>, Vec<u8>)>;

/// A camera's storage: object id → (file name, contents). `None` name: a folder. Objects listed in
/// `unplug` fail half-way, as when the cable is pulled mid-download.
#[derive(Clone, Default)]
struct FakeCamera {
    objects: Arc<Mutex<Objects>>,
    unplug: Arc<Mutex<HashSet<String>>>,
    downloads: Arc<Mutex<u32>>,
}

impl FakeCamera {
    fn add(&self, object: &str, name: Option<&str>, bytes: &[u8]) {
        self.objects.lock().unwrap().insert(object.into(), (name.map(str::to_string), bytes.to_vec()));
    }
}

impl Backend for FakeCamera {
    fn download(&self, _device: &str, object: &str, to: &Path) -> Result<Option<String>> {
        *self.downloads.lock().unwrap() += 1;
        let (name, bytes) = self.objects.lock().unwrap().get(object).cloned().ok_or_else(|| anyhow!("no object {object}"))?;
        if self.unplug.lock().unwrap().contains(object) {
            std::fs::write(to, &bytes[..bytes.len() / 2])?;
            return Err(anyhow!("the device was disconnected"));
        }
        if name.is_some() {
            std::fs::write(to, &bytes)?;
        }
        Ok(name)
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    lib: PathBuf,
    staging: PathBuf,
    cam: FakeCamera,
    events: mpsc::Sender<UsbEvent>,
    files: mpsc::Receiver<PathBuf>,
    rx: UsbReceiver,
    on: Arc<AtomicBool>,
    config: PathBuf,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("Photos");
    std::fs::create_dir_all(&lib).unwrap();
    let mut s = Settings::default();
    s.photos.dest = Some(lib.clone());
    s.photos.layout = "{year}/{date}".into();
    s.photos.keep_companions = false;
    s.videos.enabled = false;
    s.verify = true;
    let config = dir.path().join("settings.json");
    s.save_to(&config).unwrap();
    let staging = crate::tether::staging_dir(&s).unwrap();
    let cam = FakeCamera::default();
    let (events, erx) = mpsc::channel();
    let (ftx, files) = mpsc::channel();
    let on = Arc::new(AtomicBool::new(true));
    let rx = UsbReceiver::with_backend(staging.clone(), Box::new(cam.clone()), erx, on.clone(), move |p| {
        let _ = ftx.send(p);
    });
    Rig { _dir: dir, lib, staging, cam, events, files, rx, on, config }
}

impl Rig {
    fn send(&self, e: UsbEvent) {
        self.events.send(e).unwrap();
    }
    fn connect(&self, device: &str, name: &str) {
        self.send(UsbEvent::Connected { device: device.into(), name: name.into() });
    }
    fn added(&self, device: &str, object: &str) {
        self.send(UsbEvent::Added { device: device.into(), object: object.into() });
    }
    fn file(&self) -> PathBuf {
        self.files.recv_timeout(Duration::from_secs(10)).expect("a file was received")
    }
    fn none(&self) {
        assert!(self.files.recv_timeout(Duration::from_millis(300)).is_err(), "nothing more received");
    }
    /// Wait until every event sent so far has been handled (they're handled in order: once a probe
    /// camera connected after them shows up, and is gone again, they're done).
    fn settle(&self) -> UsbStatus {
        let probe = |present: bool| {
            for _ in 0..1000 {
                if self.rx.status().cameras.iter().any(|c| c.name == "probe") == present {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("the receiver is stuck");
        };
        self.connect("__probe", "probe");
        probe(true);
        self.send(UsbEvent::Disconnected { device: "__probe".into() });
        probe(false);
        self.rx.status()
    }
    fn staged(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.staging)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
}

fn raw(taken: &str, seed: &str) -> Vec<u8> {
    crate::testkit::raw_bytes(taken, None, seed.repeat(2000).as_bytes())
}
fn jpeg(taken: &str, seed: &str) -> Vec<u8> {
    crate::testkit::jpeg_bytes(taken, seed.repeat(500).as_bytes())
}

#[test]
fn shots_land_whole_under_the_camera_name() {
    let r = rig();
    r.connect("usb1", "Nikon Z 8");
    let body = raw("2026:11:24 10:00:00", "a");
    r.cam.add("h1", Some("DSC_0001.NEF"), &body);
    r.added("usb1", "h1");
    let p = r.file();
    assert_eq!(p, r.staging.join("DSC_0001.NEF"));
    assert_eq!(std::fs::read(&p).unwrap(), body);
    assert_eq!(r.staged(), vec!["DSC_0001.NEF"], "no .part left behind");
    let s = r.settle();
    assert!(s.available);
    assert_eq!(s.cameras.len(), 1);
    assert_eq!((s.cameras[0].name.as_str(), s.cameras[0].received), ("Nikon Z 8", 1));
}

#[test]
fn folders_and_repeats_are_not_files() {
    let r = rig();
    r.connect("usb1", "Canon EOS R6m2");
    r.cam.add("dir", None, b"");
    r.cam.add("h1", Some("IMG_0001.CR3"), b"one");
    r.added("usb1", "dir");
    r.added("usb1", "h1");
    r.added("usb1", "h1"); // reported twice (some cameras do)
    assert_eq!(r.file(), r.staging.join("IMG_0001.CR3"));
    r.none();
    assert_eq!(*r.cam.downloads.lock().unwrap(), 2, "the repeat isn't fetched again");
    // Hidden or path-like names from the camera never leave staging or hide themselves.
    r.cam.add("h2", Some("../../evil.JPG"), b"x");
    r.cam.add("h3", Some(".hidden"), b"x");
    r.added("usb1", "h2");
    r.added("usb1", "h3");
    assert_eq!(r.file(), r.staging.join("evil.JPG"));
    r.none();
    assert_eq!(r.staged(), vec!["IMG_0001.CR3", "evil.JPG"]);
}

#[test]
fn unplugged_mid_download_leaves_nothing_and_replug_starts_afresh() {
    let r = rig();
    r.connect("usb1", "Sony ILCE-7M5");
    r.cam.add("h1", Some("DSC00001.ARW"), &[7u8; 4096]);
    r.cam.unplug.lock().unwrap().insert("h1".into());
    r.added("usb1", "h1");
    r.none();
    assert!(r.staged().is_empty(), "no partial file: {:?}", r.staged());
    let s = r.settle();
    assert!(s.cameras[0].error.as_deref().unwrap().contains("disconnected"));
    r.send(UsbEvent::Disconnected { device: "usb1".into() });
    assert!(r.settle().cameras.is_empty());
    // Plugged back in: object handles start over, so the same id is a new shot.
    r.cam.unplug.lock().unwrap().clear();
    r.connect("usb1", "Sony ILCE-7M5");
    r.added("usb1", "h1");
    assert_eq!(std::fs::read(r.file()).unwrap(), vec![7u8; 4096]);
    let s = r.settle();
    assert_eq!((s.cameras.len(), s.cameras[0].received, s.cameras[0].error.clone()), (1, 1, None));
}

#[test]
fn two_cameras_and_name_clashes() {
    let r = rig();
    r.connect("a", "Nikon Z 8");
    r.connect("b", "Nikon Z 6_3");
    r.cam.add("a1", Some("DSC_0001.NEF"), b"from a");
    r.cam.add("b1", Some("DSC_0001.NEF"), b"from b");
    r.added("a", "a1");
    r.added("b", "b1");
    let (x, y) = (r.file(), r.file());
    assert_eq!((std::fs::read(&x).unwrap(), std::fs::read(&y).unwrap()), (b"from a".to_vec(), b"from b".to_vec()));
    assert_eq!(r.staged(), vec!["DSC_0001.NEF", "DSC_0001_1.NEF"], "a waiting file is never overwritten");
    let s = r.settle();
    assert_eq!(s.cameras.iter().map(|c| (c.name.as_str(), c.received)).collect::<Vec<_>>(), vec![("Nikon Z 8", 1), ("Nikon Z 6_3", 1)]);
}

#[test]
fn switched_off_ignores_new_shots() {
    let r = rig();
    r.connect("usb1", "Fujifilm X-H2");
    r.on.store(false, Ordering::Relaxed);
    r.cam.add("h1", Some("DSCF0001.RAF"), b"x");
    r.added("usb1", "h1");
    r.none();
    assert_eq!(*r.cam.downloads.lock().unwrap(), 0);
}

#[test]
fn unavailable_platform_reports_why() {
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let rx = UsbReceiver::start(std::env::temp_dir(), Arc::new(AtomicBool::new(true)), |_| {});
        let s = rx.status();
        assert!(!s.available && s.error.is_some(), "{s:?}");
    }
}

/// RAW+JPEG arrive as two objects; the importer files them like a card import (RAW only here),
/// and a shot that's already in the library (the card imported first) is set aside, not filed twice.
#[test]
fn raw_jpeg_pairs_go_through_the_importer() {
    let r = rig();
    let (btx, batches) = mpsc::channel();
    let imp = crate::tether::Importer::start(r.staging.clone(), r.config.clone(), move |b| {
        let _ = btx.send(b);
    });
    r.connect("usb1", "Nikon Z 8");
    let (arw, jpg) = (raw("2026:11:24 10:00:00", "p1"), jpeg("2026:11:24 10:00:00", "p1"));
    r.cam.add("h1", Some("DSC_0001.NEF"), &arw);
    r.cam.add("h2", Some("DSC_0001.JPG"), &jpg);
    r.added("usb1", "h1");
    r.added("usb1", "h2");
    // Both received before the importer hears of either: told of the RAW alone, it could file it
    // before the JPEG landed on a slow machine (its pause is short), which isn't what's tested here.
    let (first, second) = (r.file(), r.file());
    imp.uploaded(first);
    imp.uploaded(second);
    let b = batches.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!((b.imported, b.skipped, b.days.clone()), (1, 1, vec!["2026/2026-11-24".to_string()]), "{b:?}");
    let day = r.lib.join("2026/2026-11-24");
    assert_eq!(std::fs::read(day.join("DSC_0001.NEF")).unwrap(), arw);
    assert!(!day.join("DSC_0001.JPG").exists(), "JPEG twin left out (RAW only)");
    // The same shot again (FTP and USB both on, or a replug): recognised, not filed twice.
    r.cam.add("h3", Some("DSC_0001.NEF"), &arw);
    r.added("usb1", "h3");
    imp.uploaded(r.file());
    let b = batches.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!((b.imported, b.skipped), (0, 1), "{b:?}");
    assert!(!day.join("DSC_0001_1.NEF").exists());
}

/// The tether bar's status from the USB receiver: the camera's model while it's plugged in (asking
/// for a test shot until one arrives: J7-04), its failed download in red, back to waiting when it's
/// unplugged.
#[test]
fn usb_status_drives_the_tether_bar() {
    use crate::tether::{TetherState, Tracker};
    let r = rig();
    let mut t = Tracker::default();
    t.set_on(true);
    let now = std::time::SystemTime::now();
    let state = |t: &mut Tracker, s: UsbStatus| {
        t.usb(&s);
        t.status(now).state
    };
    assert_eq!(state(&mut t, r.settle()), TetherState::Waiting);
    r.connect("usb1", "ILCE-7M5");
    assert_eq!(state(&mut t, r.settle()), TetherState::UsbNoShotYet { cameras: vec!["ILCE-7M5".into()] });
    r.cam.add("h0", Some("DSC00000.ARW"), &[6u8; 4096]);
    r.added("usb1", "h0");
    assert_eq!(state(&mut t, r.settle()), TetherState::Connected { via: vec!["ILCE-7M5 on USB".into()] }, "proved by a shot");
    r.cam.add("h1", Some("DSC00001.ARW"), &[7u8; 4096]);
    r.cam.unplug.lock().unwrap().insert("h1".into());
    r.added("usb1", "h1");
    let TetherState::Failed { reason } = state(&mut t, r.settle()) else { panic!("a failed download shows") };
    assert!(reason.starts_with("ILCE-7M5 on USB:") && reason.contains("disconnected"), "{reason}");
    r.send(UsbEvent::Disconnected { device: "usb1".into() });
    assert_eq!(state(&mut t, r.settle()), TetherState::Waiting);
}

/// M17: iPhones, iPads and iPods present themselves as cameras on both platforms; they're never opened.
#[test]
fn phones_and_tablets_are_never_opened() {
    assert!(not_a_camera(Some(APPLE_USB_VENDOR), None, Some("Camera"), "Isaac's camera"));
    assert!(not_a_camera(None, None, Some("iPhone"), "Isaac's phone"));
    assert!(not_a_camera(None, None, Some("iPad"), "Studio"));
    assert!(not_a_camera(None, Some("Apple Inc."), None, "Apple iPhone"));
    assert!(not_a_camera(None, None, None, "Isaac's iPhone"));
    // Cameras are opened.
    assert!(!not_a_camera(Some(0x054C), None, Some("Camera"), "ILCE-7M4")); // Sony
    assert!(!not_a_camera(None, Some("Nikon"), None, "Z 8"));
    assert!(!not_a_camera(Some(0x04A9), Some("Canon Inc."), Some("Camera"), "Canon EOS R5"));
}
