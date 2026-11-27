//! Tethered shooting, end to end: a simulated camera sends shots over FTP the way the A7 V's
//! FTP transfer does, and they must end up filed in the library, once, whole.
//!
//! Two connection variants, which differ only in how the camera reaches this computer:
//! - **Wi-Fi** (the venue network or the laptop's hotspot): the camera connects to the computer's
//!   network address. Tested on this machine's LAN address when it has one.
//! - **USB** (the camera appears as a network adapter on its own point-to-point link): the camera
//!   connects to a different address of this computer than the LAN one. Simulated with a second
//!   loopback address (127.0.0.2), a separate address the camera alone uses.
//!
//! In both, passive mode must hand the camera the address it actually reached (never 0.0.0.0, or
//! the Wi-Fi address on the USB link), and only that camera may open the data connection.

use siftshot::config::{Settings, TetherSettings};
use siftshot::tether;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const USER: &str = "camera";
const PASS: &str = "s3cret-pw";

/// The variants: the address the camera dials. `None` when this machine can't offer it.
fn wifi_addr() -> Option<IpAddr> {
    tether::local_ip().filter(|ip| TcpListener::bind((*ip, 0)).is_ok())
}
fn usb_addr() -> Option<IpAddr> {
    let ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    TcpListener::bind((ip, 0)).is_ok().then_some(ip) // Linux/Windows: all of 127/8; macOS needs an alias
}

/// A short stall limit, so a camera that goes silent fails its upload within the test.
const STALL: Duration = Duration::from_secs(2);

/// One library + receiver, as the app runs it.
struct Rig {
    _dir: tempfile::TempDir,
    lib: PathBuf,
    staging: PathBuf,
    port: u16,
    batches: mpsc::Receiver<tether::Batch>,
    uploads: Arc<Mutex<Vec<PathBuf>>>,
    importer: Arc<tether::Importer>,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("Photos");
    std::fs::create_dir_all(&lib).unwrap();
    let mut s = Settings::default();
    s.photos.dest = Some(lib.clone());
    s.photos.layout = "{year}/{date}".into();
    s.photos.keep_companions = false; // RAW+JPEG: the RAW is filed, its JPEG stays out
    s.videos.enabled = false;
    s.verify = true;
    s.tether = TetherSettings { enabled: true, port: 0, user: USER.into(), password: PASS.into(), ..Default::default() };
    let config = dir.path().join("settings.json");
    s.save_to(&config).unwrap();
    let staging = tether::staging_dir(&s).unwrap();
    // Listen on every address, as the app does: the camera may come in over any interface.
    // A free port: listen on every address, as the app does (the camera may come in over any interface).
    // Bound here, on a port the OS picks: listening before the server thread starts, never shared.
    let listener = tether::bind(std::net::SocketAddr::from(([0, 0, 0, 0], 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, batches) = mpsc::channel();
    let importer = Arc::new(tether::Importer::start(staging.clone(), config, move |b| {
        let _ = tx.send(b);
    }));
    let imp2 = importer.clone();
    let uploads = Arc::new(Mutex::new(vec![]));
    let (u2, t, st) = (uploads.clone(), s.tether.clone(), staging.clone());
    std::thread::spawn(move || {
        tether::serve_bound(listener, &t, &st, Arc::new(AtomicBool::new(true)), STALL, move |p| {
            u2.lock().unwrap().push(p.clone());
            imp2.uploaded(p);
        })
    });
    Rig { _dir: dir, lib, staging, port, batches, uploads, importer }
}

impl Rig {
    /// Wait for the importer to file what arrived.
    fn batch(&self) -> tether::Batch {
        self.batches.recv_timeout(Duration::from_secs(30)).expect("the importer filed nothing")
    }
    fn day(&self, day: &str) -> PathBuf {
        self.lib.join(day)
    }
}

/// A camera's FTP client, as the A7 V drives it: log in, binary, change into its folder
/// (creating it), passive mode, one STOR per file.
struct Camera {
    r: BufReader<TcpStream>,
    w: TcpStream,
    server: IpAddr,
}

impl Camera {
    fn connect(server: IpAddr, port: u16) -> Camera {
        // The server starts on its own thread: give it a moment to listen.
        let s = (0..100)
            .find_map(|_| {
                TcpStream::connect((server, port)).ok().or_else(|| {
                    std::thread::sleep(Duration::from_millis(50));
                    None
                })
            })
            .expect("the server never started listening");
        Camera::over(s, server)
    }
    fn over(s: TcpStream, server: IpAddr) -> Camera {
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut c = Camera { r: BufReader::new(s.try_clone().unwrap()), w: s, server };
        c.expect("220");
        c
    }
    fn login(server: IpAddr, port: u16) -> Camera {
        let mut c = Camera::connect(server, port);
        c.send("USER camera", "331");
        c.send(&format!("PASS {PASS}"), "230");
        c.send("TYPE I", "200");
        c.send("CWD /", "250");
        c.send("MKD DCIM", "257");
        c.send("CWD DCIM/100MSDCF", "250");
        c
    }
    fn line(&mut self) -> String {
        let mut l = String::new();
        self.r.read_line(&mut l).unwrap();
        l
    }
    fn expect(&mut self, code: &str) -> String {
        let l = self.line();
        assert!(l.starts_with(code), "expected {code}, got {l:?}");
        l
    }
    fn send(&mut self, cmd: &str, code: &str) -> String {
        self.w.write_all(format!("{cmd}\r\n").as_bytes()).unwrap();
        self.expect(code)
    }
    /// PASV, and check it hands back the address this camera dialled.
    fn pasv(&mut self) -> TcpStream {
        let r = self.send("PASV", "227");
        let nums: Vec<u16> = r[r.find('(').unwrap() + 1..r.find(')').unwrap()].split(',').map(|n| n.trim().parse().unwrap()).collect();
        let ip = IpAddr::V4(Ipv4Addr::new(nums[0] as u8, nums[1] as u8, nums[2] as u8, nums[3] as u8));
        assert_eq!(ip, self.server, "passive mode must point the camera back at the address it reached");
        TcpStream::connect((ip, nums[4] << 8 | nums[5])).unwrap()
    }
    fn stor(&mut self, name: &str, body: &[u8]) {
        let mut d = self.pasv();
        self.send(&format!("STOR {name}"), "150");
        for chunk in body.chunks(64 * 1024) {
            d.write_all(chunk).unwrap();
        }
        drop(d);
        self.expect("226");
    }
    fn quit(mut self) {
        self.send("QUIT", "221");
    }
}

fn raw(taken: &str, seed: &str) -> Vec<u8> {
    let mut payload = seed.repeat(2000).into_bytes();
    payload.extend(std::iter::repeat_n(0xA5u8, 4 << 20)); // a few MB, so transfers take several reads
    siftshot::testkit::raw_bytes(taken, None, &payload)
}

fn jpeg(taken: &str, seed: &str) -> Vec<u8> {
    siftshot::testkit::jpeg_bytes(taken, seed.repeat(500).as_bytes())
}

fn staged(staging: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        std::fs::read_dir(staging).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// What every variant must do: a burst of RAW+JPEG shots arrives over one connection, a single
/// shot over a fresh connection (the camera reconnects between shots after idling), a shot
/// re-sent after a drop, and everything is filed once, whole, into the shooting day.
fn shoot(server: IpAddr) {
    let r = rig();
    let burst: Vec<(String, Vec<u8>, Vec<u8>)> = (0..3)
        .map(|i| {
            let t = format!("2026:11:24 15:00:0{i}");
            (format!("DSC0200{i}"), raw(&t, &format!("burst{i}")), jpeg(&t, &format!("burst{i}")))
        })
        .collect();
    let mut cam = Camera::login(server, r.port);
    for (name, arw, jpg) in &burst {
        cam.stor(&format!("{name}.ARW"), arw);
        cam.stor(&format!("{name}.JPG"), jpg);
    }
    cam.quit();
    let b = r.batch();
    assert_eq!((b.imported, b.days.clone(), b.errors.len()), (3, vec!["2026/2026-11-24".to_string()], 0), "{b:?}");
    for (name, arw, _) in &burst {
        assert_eq!(&std::fs::read(r.day("2026/2026-11-24").join(format!("{name}.ARW"))).unwrap(), arw, "{name} filed whole");
        assert!(!r.day("2026/2026-11-24").join(format!("{name}.JPG")).exists(), "JPEG twin left out (RAW only)");
    }
    // The JPEG twins are kept aside in staging (the import rules left them out), not filed later.
    assert_eq!(staged(&r.staging.join(tether::LEFT_OUT)), vec!["DSC02000.JPG", "DSC02001.JPG", "DSC02002.JPG"]);
    assert!(staged(&r.staging).iter().all(|n| n.starts_with('.') || n == tether::LEFT_OUT), "{:?}", staged(&r.staging));

    // Next shot after a pause: the camera reconnects.
    let later = raw("2026:11:24 15:20:00", "later");
    let mut cam = Camera::login(server, r.port);
    cam.stor("DSC02003.ARW", &later);
    cam.quit();
    let b = r.batch();
    assert_eq!(b.imported, 1, "{b:?}");
    assert_eq!(std::fs::read(r.day("2026/2026-11-24/DSC02003.ARW")).unwrap(), later);
    // Its JPEG twin comes through only after the RAW was filed (a slow link): still a twin, not filed.
    let mut cam = Camera::login(server, r.port);
    cam.stor("DSC02003.JPG", &jpeg("2026:11:24 15:20:00", "later"));
    cam.quit();
    let b = r.batch();
    assert_eq!((b.imported, b.skipped), (0, 1), "{b:?}");
    assert!(!r.day("2026/2026-11-24/DSC02003.JPG").exists());
    assert!(r.staging.join(tether::LEFT_OUT).join("DSC02003.JPG").is_file());

    // The link drops halfway through a shot (Wi-Fi out of range, cable pulled): nothing is filed
    // and nothing half-received is left behind.
    let dropped = raw("2026:11:24 15:30:00", "dropped");
    let mut cam = Camera::login(server, r.port);
    let mut d = cam.pasv();
    cam.send("STOR DSC02004.ARW", "150");
    d.write_all(&dropped[..dropped.len() / 2]).unwrap();
    // The camera goes silent mid-shot (out of Wi-Fi range: no reset arrives, the link just stops).
    // The upload fails after the stall limit and the camera is told so; the connection is then
    // dropped for good.
    let reply = cam.line();
    reset(d);

    assert!(reply.starts_with('4') || reply.starts_with('5'), "a dropped transfer is reported as failed: {reply:?}");
    drop(cam);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!staged(&r.staging).iter().any(|n| n.contains("DSC02004")), "no partial file: {:?}", staged(&r.staging));
    assert!(!r.day("2026/2026-11-24/DSC02004.ARW").exists());
    assert!(r.batches.recv_timeout(Duration::from_secs(4)).is_err(), "nothing to file after a dropped shot");

    // Back in range, the camera re-sends it, and an already-filed shot again: one new file, no copy.
    let mut cam = Camera::login(server, r.port);
    cam.stor("DSC02004.ARW", &dropped);
    cam.stor("DSC02003.ARW", &later);
    cam.quit();
    let b = r.batch();
    assert_eq!((b.imported, b.errors.len()), (1, 0), "{b:?}");
    assert_eq!(std::fs::read(r.day("2026/2026-11-24/DSC02004.ARW")).unwrap(), dropped);
    let filed: Vec<_> = std::fs::read_dir(r.day("2026/2026-11-24")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(filed.len(), 5, "five shots, each once: {filed:?}");
    assert_eq!(r.uploads.lock().unwrap().len(), 3 * 2 + 1 + 1 + 2, "every completed upload was handed to the importer");
}

/// Close a socket with a TCP reset (linger 0), the way a vanished peer looks.
fn reset(s: TcpStream) {
    socket2::SockRef::from(&s).set_linger(Some(Duration::ZERO)).unwrap();
    drop(s);
}

/// A TCP connection to `to` from a chosen local `from` address (another device on the link).
fn dial_from(from: IpAddr, to: std::net::SocketAddr) -> std::io::Result<TcpStream> {
    use socket2::{Domain, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    s.bind(&std::net::SocketAddr::new(from, 0).into())?;
    s.connect_timeout(&to.into(), Duration::from_secs(5))?;
    Ok(s.into())
}

#[test]
fn wifi_camera_on_the_network() {
    let Some(ip) = wifi_addr() else {
        eprintln!("skipped: no LAN address on this machine");
        return;
    };
    shoot(ip);
}

#[test]
fn usb_camera_on_its_own_link() {
    let Some(ip) = usb_addr() else {
        eprintln!("skipped: no second loopback address (macOS: sudo ifconfig lo0 alias 127.0.0.2)");
        return;
    };
    shoot(ip);
}

/// The USB link is a different address of this computer: passive mode there must not hand out the
/// Wi-Fi address (the camera can't reach it over USB), and the reverse.
#[test]
fn each_link_gets_its_own_passive_address() {
    let (Some(wifi), Some(usb)) = (wifi_addr(), usb_addr()) else {
        eprintln!("skipped: needs both a LAN address and 127.0.0.2");
        return;
    };
    let r = rig();
    let mut a = Camera::login(wifi, r.port);
    let mut b = Camera::login(usb, r.port);
    drop(a.pasv()); // each asserts it got its own address back
    drop(b.pasv());
    a.quit();
    b.quit();
}

/// Only the camera that asked may connect to a passive port: another device on the venue's
/// network that races to it is turned away, and the camera's own transfer still goes through.
#[test]
fn a_stranger_cannot_take_the_data_connection() {
    let Some(server) = usb_addr() else {
        eprintln!("skipped: needs loopback addresses beyond 127.0.0.1");
        return;
    };
    let (camera_ip, stranger_ip) = (IpAddr::V4(Ipv4Addr::new(127, 0, 0, 4)), IpAddr::V4(Ipv4Addr::new(127, 0, 0, 5)));
    let r = rig();
    let ctl = (0..100)
        .find_map(|_| {
            dial_from(camera_ip, (server, r.port).into()).ok().or_else(|| {
                std::thread::sleep(Duration::from_millis(50));
                None
            })
        })
        .expect("the server never started listening");
    let mut cam = Camera::over(ctl, server);
    cam.send("USER camera", "331");
    cam.send("PASV", "530"); // nothing before login
    cam.send(&format!("PASS {PASS}"), "230");
    let reply = cam.send("PASV", "227");
    let nums: Vec<u16> =
        reply[reply.find('(').unwrap() + 1..reply.find(')').unwrap()].split(',').map(|n| n.trim().parse().unwrap()).collect();
    let data_addr: std::net::SocketAddr = (server, nums[4] << 8 | nums[5]).into();
    cam.w.write_all(b"STOR DSC03000.ARW\r\n").unwrap();
    // The stranger gets there first with its own file: it's dropped without a byte being kept.
    let mut stranger = dial_from(stranger_ip, data_addr).unwrap();
    let _ = stranger.write_all(b"not the camera's picture");
    let body = raw("2026:11:24 16:00:00", "mine");
    // libunftp turns the stranger away and closes that passive port, so the camera's first attempt
    // may fail; like a real camera, it then simply sends again. Nothing of the stranger's is kept.
    match dial_from(camera_ip, data_addr) {
        Ok(mut d) => {
            cam.expect("150");
            d.write_all(&body).unwrap();
            drop(d);
            cam.expect("226");
        }
        Err(_) => {
            // The camera gives up on that attempt, reconnects and sends it again.
            drop(cam);
            let ctl = dial_from(camera_ip, (server, r.port).into()).unwrap();
            cam = Camera::over(ctl, server);
            cam.send("USER camera", "331");
            cam.send(&format!("PASS {PASS}"), "230");
            let reply = cam.send("PASV", "227");
            let n: Vec<u16> =
                reply[reply.find('(').unwrap() + 1..reply.find(')').unwrap()].split(',').map(|x| x.trim().parse().unwrap()).collect();
            let mut d = dial_from(camera_ip, (server, n[4] << 8 | n[5]).into()).unwrap();
            cam.send("STOR DSC03000.ARW", "150");
            d.write_all(&body).unwrap();
            drop(d);
            cam.expect("226");
        }
    }
    cam.quit();
    let b = r.batch();
    assert_eq!(b.imported, 1, "{b:?}");
    assert_eq!(std::fs::read(r.day("2026/2026-11-24/DSC03000.ARW")).unwrap(), body, "the camera's file, not the stranger's");
    let mut buf = [0u8; 1];
    stranger.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    assert!(matches!(stranger.read(&mut buf), Ok(0) | Err(_)), "the stranger was hung up on");
}

/// Splitting a tethered shoot into segments: Space starts the next one (unnamed: name it later),
/// shots already received stay in the segment they arrived in, a stray Space doesn't skip a
/// number, and naming a segment after shots are in it renames its folder, which keeps receiving.
#[test]
fn segments_split_a_tethered_day() {
    let Some(server) = usb_addr().or_else(wifi_addr) else {
        eprintln!("skipped: no address to dial");
        return;
    };
    let r = rig();
    // Shots taken now, so they land in today's folder (the one segments are numbered in).
    let now = chrono::Local::now().naive_local();
    let t = |s: i64| (now + chrono::Duration::seconds(s)).format("%Y:%m:%d %H:%M:%S").to_string();
    let day_dir = || -> PathBuf {
        let d = now - chrono::Duration::hours(5); // the default "day starts at 05:00"
        r.lib.join(d.format("%Y").to_string()).join(d.format("%Y-%m-%d").to_string())
    };
    let send = |name: &str, secs: i64| {
        let mut cam = Camera::login(server, r.port);
        cam.stor(name, &raw(&t(secs), name));
        cam.quit();
    };

    send("DSC04000.ARW", 0);
    assert_eq!(r.batch().imported, 1);
    assert!(day_dir().join("DSC04000.ARW").is_file(), "before any segment: the day folder itself");

    // Space: a shot that's still waiting to be filed belongs to the segment it arrived in.
    let mut cam = Camera::login(server, r.port);
    cam.stor("DSC04001.ARW", &raw(&t(1), "DSC04001"));
    cam.quit();
    let first = r.importer.new_segment(None, None).unwrap();
    assert_eq!(first.number, 1);
    assert!(day_dir().join("DSC04001.ARW").is_file(), "filed before the switch");
    let _ = r.batch();

    send("DSC04002.ARW", 2);
    r.batch();
    assert!(day_dir().join("01/DSC04002.ARW").is_file(), "after Space: segment 01, unnamed");

    // Name it later: the folder is renamed and keeps receiving.
    let named = r.importer.name_segment(Some("Ceremony".into()), Some("St Mary's".into())).unwrap();
    assert_eq!(named.folder_name(), "01 Ceremony - St Mary's");
    assert!(day_dir().join("01 Ceremony - St Mary's/DSC04002.ARW").is_file());
    send("DSC04003.ARW", 3);
    let b = r.batch();
    let filed = day_dir().join("01 Ceremony - St Mary's/DSC04003.ARW");
    assert!(filed.is_file());
    // The batch says where each file went and how many shots the segment holds now.
    assert_eq!((b.paths.clone(), b.in_segment), (vec![filed.display().to_string()], Some(2)), "{b:?}");

    // Two presses of Space with nothing in between: one new segment, not a gap.
    assert_eq!(r.importer.new_segment(None, None).unwrap().number, 2);
    assert_eq!(r.importer.new_segment(Some("Portraits".into()), None).unwrap().number, 2);
    send("DSC04004.ARW", 4);
    r.batch();
    assert!(day_dir().join("02 Portraits/DSC04004.ARW").is_file());

    // Back to the plain day folder.
    r.importer.end_segments();
    send("DSC04005.ARW", 5);
    r.batch();
    assert!(day_dir().join("DSC04005.ARW").is_file());
}
