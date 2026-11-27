use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::mpsc;

#[test]
fn names_stay_in_staging() {
    assert_eq!(file_name("/DCIM/100MSDCF/DSC00611.ARW").as_deref(), Some("DSC00611.ARW"));
    assert_eq!(file_name("..\\..\\evil.jpg").as_deref(), Some("evil.jpg"));
    assert_eq!(file_name("../.."), None);
    assert_eq!(file_name(".hidden.part"), None);
    assert_eq!(file_name("C:x.jpg"), None);
    assert_eq!(file_name(""), None);
}

#[test]
fn password_compare() {
    assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
}

struct Client {
    r: BufReader<TcpStream>,
    w: TcpStream,
}

impl Client {
    fn connect(port: u16) -> Client {
        // The listener was bound before the server thread started: connecting just works.
        let s = TcpStream::connect(("127.0.0.1", port)).expect("connect to the test server");
        let mut c = Client { r: BufReader::new(s.try_clone().unwrap()), w: s };
        assert!(c.line().starts_with("220"));
        c
    }
    fn line(&mut self) -> String {
        let mut l = String::new();
        self.r.read_line(&mut l).unwrap();
        l
    }
    fn cmd(&mut self, c: &str) -> String {
        self.w.write_all(format!("{c}\r\n").as_bytes()).unwrap();
        self.line()
    }
    /// A command whose answer may also be the server hanging up (a locked-out login): the reply
    /// line, or None if the connection was closed or reset instead.
    fn try_cmd(&mut self, c: &str) -> Option<String> {
        self.w.write_all(format!("{c}\r\n").as_bytes()).ok()?;
        let mut l = String::new();
        match self.r.read_line(&mut l) {
            Ok(n) if n > 0 => Some(l),
            _ => None,
        }
    }
    fn pasv(&mut self) -> TcpStream {
        let r = self.cmd("EPSV");
        assert!(r.starts_with("229"), "{r}");
        let port: u16 = r.split("|||").nth(1).unwrap().trim_end_matches(|c: char| !c.is_ascii_digit()).parse().unwrap();
        TcpStream::connect(("127.0.0.1", port)).unwrap()
    }
    /// STOR, tolerating a refusal before or after the data connection.
    fn cmd_stor_reply(&mut self, name: &str, bytes: &[u8]) -> String {
        let mut d = self.pasv();
        self.w.write_all(format!("STOR {name}\r\n").as_bytes()).unwrap();
        let first = self.line();
        if !first.starts_with("150") && !first.starts_with("125") {
            return first;
        }
        let _ = d.write_all(bytes);
        drop(d);
        self.line()
    }
    fn stor(&mut self, name: &str, bytes: &[u8]) -> String {
        let mut d = self.pasv();
        self.w.write_all(format!("STOR {name}\r\n").as_bytes()).unwrap();
        assert!(self.line().starts_with("150"));
        d.write_all(bytes).unwrap();
        drop(d);
        self.line()
    }
}

/// libunftp reports a finished upload just after it replies 226: wait for the file to arrive.
fn arrived(p: &Path) -> Vec<u8> {
    for _ in 0..100 {
        if let Ok(b) = std::fs::read(p) {
            return b;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{} never arrived", p.display())
}

fn server_with(staging: &Path, on: Arc<AtomicBool>) -> (u16, Arc<Mutex<Vec<PathBuf>>>) {
    // Bound here, on a port the OS picks: listening before the server thread even starts, and
    // never shared with another test or process.
    let listener = bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(vec![]));
    let g2 = got.clone();
    let t = TetherSettings { enabled: true, port, user: "camera".into(), password: "secret123".into(), ..Default::default() };
    let staging = staging.to_path_buf();
    std::thread::spawn(move || serve_bound(listener, &t, &staging, on, STALL, move |p| g2.lock().unwrap().push(p)));
    (port, got)
}

fn server(staging: &Path) -> (u16, Arc<Mutex<Vec<PathBuf>>>) {
    server_with(staging, Arc::new(AtomicBool::new(true)))
}

#[test]
fn camera_uploads_land_whole_in_staging() {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("staging");
    let (port, got) = server(&staging);
    let mut c = Client::connect(port);
    assert!(c.cmd("STOR x").starts_with("530"), "nothing before login");
    c.cmd("USER camera");
    assert!(c.cmd("PASS secret123").starts_with("230"));
    assert!(c.cmd("TYPE I").starts_with("200"));
    assert!(c.cmd("MKD /DCIM").starts_with("257"));
    assert!(c.cmd("CWD /DCIM/100MSDCF").starts_with("250"));
    assert!(c.cmd("PWD").contains("/DCIM/100MSDCF"));
    let body: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    assert!(c.stor("DSC00611.ARW", &body).starts_with("226"));
    assert_eq!(arrived(&staging.join("DSC00611.ARW")), body);
    assert_eq!(got.lock().unwrap().as_slice(), &[staging.join("DSC00611.ARW")]);
    // A different file under a name still waiting in staging doesn't overwrite it.
    assert!(c.stor("DSC00611.ARW", b"other").starts_with("226"));
    assert_eq!(arrived(&staging.join("DSC00611_1.ARW")), b"other");
    // Path tricks never write outside staging (refused, or kept inside).
    let reply = c.cmd_stor_reply("../../escape.jpg", b"x");
    assert!(reply.starts_with("226") || reply.starts_with('5') || reply.starts_with('4'), "{reply}");
    assert!(!dir.path().join("escape.jpg").exists() && !staging.parent().unwrap().join("escape.jpg").exists());
    // Nothing half-received is left where the importer looks.
    assert!(std::fs::read_dir(&staging).unwrap().flatten().filter(|e| e.path().is_file()).all(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.starts_with("DSC00611") || n == "escape.jpg"
    }));
    assert!(c.cmd("QUIT").starts_with("221"));
}

#[test]
fn wrong_passwords_lock_the_login_for_a_while() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _) = server(&dir.path().join("s"));
    let mut c = Client::connect(port);
    for n in 1..=MAX_LOGIN_TRIES {
        c.cmd("USER camera");
        // The try that triggers the lockout may be answered with 530 or by libunftp hanging up,
        // depending on timing; both refuse the login.
        match c.try_cmd("PASS nope") {
            Some(r) => assert!(r.starts_with("530"), "wrong password {n}: {r:?}"),
            None => assert_eq!(n, MAX_LOGIN_TRIES, "the server hung up after only {n} wrong passwords"),
        }
    }
    // Locked out: even the right password is refused now (from this address, for this user),
    // either with a refusal or by closing the connection; never logged in.
    let mut c = Client::connect(port);
    let refused = match c.try_cmd("USER camera") {
        None => true,
        Some(_) => c.try_cmd("PASS secret123").is_none_or(|r| !r.starts_with("230")),
    };
    assert!(refused, "locked after {MAX_LOGIN_TRIES} wrong passwords");
}

#[test]
fn staged_shots_are_filed_like_a_card_import() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("Library");
    std::fs::create_dir_all(&lib).unwrap();
    let mut s = Settings::default();
    s.photos.dest = Some(lib.clone());
    s.photos.layout = "{year}/{date}".into();
    s.verify = true;
    let staging = staging_dir(&s).unwrap();
    std::fs::create_dir_all(&staging).unwrap();
    let raw = crate::testkit::raw_bytes("2026:11:24 14:00:00", None, b"shot one");
    std::fs::write(staging.join("DSC01000.ARW"), &raw).unwrap();
    let b = import_staged(&staging, &s);
    assert_eq!((b.imported, b.errors.len()), (1, 0), "{b:?}");
    assert_eq!(b.days, vec!["2026/2026-11-24".to_string()]);
    assert_eq!(std::fs::read(lib.join("2026/2026-11-24/DSC01000.ARW")).unwrap(), raw);
    assert!(!staging.join("DSC01000.ARW").exists(), "moved out of staging");
    // The same shot sent again (e.g. the camera re-sends) is recognised, not filed twice.
    std::fs::write(staging.join("DSC01000.ARW"), &raw).unwrap();
    let b = import_staged(&staging, &s);
    assert_eq!((b.imported, b.skipped), (0, 1), "{b:?}");
}

#[test]
fn switched_off_turns_cameras_away() {
    let dir = tempfile::tempdir().unwrap();
    let on = Arc::new(AtomicBool::new(false));
    let (port, _) = server_with(dir.path(), on.clone());
    let mut c = Client::connect(port);
    c.cmd("USER camera");
    assert!(c.cmd("PASS secret123").starts_with("530"), "no login while switched off");
    on.store(true, Ordering::Relaxed);
    let mut c = Client::connect(port);
    c.cmd("USER camera");
    assert!(c.cmd("PASS secret123").starts_with("230"));
}

#[test]
fn camera_address_skips_vpns_and_virtual_adapters() {
    use std::net::{IpAddr, Ipv4Addr};
    let ip = |a, b, c, d| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
    // This Mac on 2026-11-27: a VPN (utun4) was the default route, so the old routing trick chose 172.16.0.2.
    let mac = vec![
        ("lo0".to_string(), ip(127, 0, 0, 1)),
        ("utun4".to_string(), ip(172, 16, 0, 2)),
        ("en0".to_string(), ip(10, 10, 3, 172)),
        ("bridge100".to_string(), ip(192, 168, 64, 1)),
        ("en0".to_string(), "fe80::1".parse().unwrap()),
    ];
    assert_eq!(super::camera_reachable(mac), vec![("en0".to_string(), ip(10, 10, 3, 172))]);
    // Windows friendly names: Wi-Fi and Ethernet kept, VPN / Hyper-V / WSL / Tailscale out, link-local out.
    let win = vec![
        ("Tailscale".to_string(), ip(100, 101, 2, 3)),
        ("vEthernet (WSL (Hyper-V firewall))".to_string(), ip(172, 29, 16, 1)),
        ("NordLynx VPN".to_string(), ip(10, 5, 0, 2)),
        ("Wi-Fi".to_string(), ip(192, 168, 1, 20)),
        ("Ethernet".to_string(), ip(169, 254, 7, 7)),
        ("Ethernet 2".to_string(), ip(192, 168, 50, 4)),
    ];
    let names: Vec<String> = super::camera_reachable(win).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Ethernet 2", "Wi-Fi"]);
    // A public address on a real adapter still counts, after the private ones.
    let mixed = vec![("eth0".to_string(), ip(203, 0, 113, 9)), ("wlan0".to_string(), ip(192, 168, 0, 9))];
    assert_eq!(super::camera_reachable(mixed)[0].1, ip(192, 168, 0, 9));
}

#[test]
fn lockout_is_per_user_and_address_and_ends() {
    use unftp_core::auth::AuthenticationError as E;
    let auth = Auth {
        user: "camera".into(),
        password: "secret123".into(),
        on: Arc::new(AtomicBool::new(true)),
        failures: Mutex::new(HashMap::new()),
        lockout: Duration::from_millis(300),
        events: Arc::new(|_| {}),
    };
    let (a, b): (std::net::IpAddr, std::net::IpAddr) = ("10.0.0.5".parse().unwrap(), "10.0.0.6".parse().unwrap());
    for _ in 0..MAX_LOGIN_TRIES {
        assert!(matches!(auth.check("camera", Some("nope"), a), Err(E::BadPassword)));
    }
    // Locked from that address, even with the right password; another address is fine.
    assert!(matches!(auth.check("camera", Some("secret123"), a), Err(E::IpDisallowed)));
    assert!(auth.check("camera", Some("secret123"), b).is_ok());
    // The lockout ends, and a success clears the count.
    std::thread::sleep(Duration::from_millis(350));
    assert!(auth.check("camera", Some("secret123"), a).is_ok());
    assert!(matches!(auth.check("camera", Some("nope"), a), Err(E::BadPassword)));
    assert!(auth.check("camera", Some("secret123"), a).is_ok());
    // Switched off: nobody gets in.
    auth.on.store(false, Ordering::Relaxed);
    assert!(matches!(auth.check("camera", Some("secret123"), b), Err(E::IpDisallowed)));
}

/// A server like [`server`] that reports its [`FtpEvent`]s, with its own stall limit.
fn events_server(staging: &Path, stall: Duration) -> (u16, mpsc::Receiver<FtpEvent>) {
    let listener = bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let t = TetherSettings { enabled: true, port, user: "camera".into(), password: "secret123".into(), ..Default::default() };
    let staging = staging.to_path_buf();
    let on = Arc::new(AtomicBool::new(true));
    std::thread::spawn(move || {
        serve_bound_with(
            listener,
            &t,
            &staging,
            on,
            stall,
            |_| {},
            move |e| {
                let _ = tx.lock().unwrap().send(e);
            },
        )
    });
    (port, rx)
}

fn next(rx: &mpsc::Receiver<FtpEvent>) -> FtpEvent {
    rx.recv_timeout(Duration::from_secs(10)).expect("an event from the receiver")
}

fn login(port: u16) -> Client {
    let mut c = Client::connect(port);
    c.cmd("USER camera");
    assert!(c.cmd("PASS secret123").starts_with("230"));
    c
}

#[test]
fn logins_and_logouts_are_reported_with_the_camera_address() {
    let dir = tempfile::tempdir().unwrap();
    let (port, rx) = events_server(&dir.path().join("s"), STALL);
    let local: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    // QUIT: libunftp's presence events, in and out.
    let mut c = login(port);
    assert_eq!(next(&rx), FtpEvent::LoggedIn(local));
    assert!(c.cmd("QUIT").starts_with("221"));
    assert_eq!(next(&rx), FtpEvent::LoggedOut(local));
    // The camera just vanishes (no QUIT): still logged out, once.
    let c = login(port);
    assert_eq!(next(&rx), FtpEvent::LoggedIn(local));
    drop(c);
    assert_eq!(next(&rx), FtpEvent::LoggedOut(local));
    // A connection that never logged in reports nothing.
    let c = Client::connect(port);
    drop(c);
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "nothing for a connection without a login");
}

#[test]
fn refused_logins_and_lockouts_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (port, rx) = events_server(&dir.path().join("s"), STALL);
    let local: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let mut c = Client::connect(port);
    for n in 1..=MAX_LOGIN_TRIES {
        c.cmd("USER camera");
        let _ = c.try_cmd("PASS nope");
        let e = next(&rx);
        if n < MAX_LOGIN_TRIES {
            assert_eq!(e, FtpEvent::Refused(local), "wrong password {n}");
        } else {
            assert_eq!(e, FtpEvent::Locked(local, LOCKOUT), "locked after {n}");
        }
    }
    // Trying again while locked says so again, with the time left.
    let mut c = Client::connect(port);
    if c.try_cmd("USER camera").is_some() {
        let _ = c.try_cmd("PASS secret123");
        assert!(matches!(next(&rx), FtpEvent::Locked(ip, left) if ip == local && left <= LOCKOUT && left > Duration::ZERO));
    }
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "never logged in");
}

#[test]
fn a_stalled_upload_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("s");
    let (port, rx) = events_server(&staging, Duration::from_millis(500));
    let mut c = login(port);
    assert!(matches!(next(&rx), FtpEvent::LoggedIn(_)));
    let mut d = c.pasv();
    c.w.write_all(b"STOR DSC00700.ARW\r\n").unwrap();
    assert!(c.line().starts_with("150"));
    d.write_all(b"half a shot").unwrap();
    // The camera goes silent with the data connection open: the upload fails and says why.
    let reply = c.line();
    assert!(reply.starts_with('4') || reply.starts_with('5'), "{reply}");
    let FtpEvent::Stalled(ip, why) = next(&rx) else { panic!("a stall is reported") };
    assert_eq!(ip.to_string(), "127.0.0.1");
    assert!(why.contains("sent nothing"), "{why}");
    drop(d);
    assert!(!staging.join("DSC00700.ARW").exists());
}

#[test]
fn a_port_in_use_is_reported_with_the_os_reason() {
    let taken = bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let port = taken.local_addr().unwrap().port();
    let e = bind(SocketAddr::from(([127, 0, 0, 1], port))).unwrap_err().to_string();
    assert!(e.contains(&format!("can't listen on port {port}")), "{e}");
    // The OS's own words follow ("Address already in use", "Only one usage of each socket address…").
    assert!(e.len() > format!("can't listen on port {port}: ").len(), "{e}");
    // What the bar shows for it.
    let mut t = Tracker::default();
    t.set_on(true);
    t.set_failed(Some(e.clone()));
    assert_eq!(t.status(std::time::SystemTime::now()).state, TetherState::Failed { reason: e });
}
