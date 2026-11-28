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

fn server_with(staging: &Path, control: Control) -> (u16, Arc<Mutex<Vec<PathBuf>>>) {
    // Bound here, on a port the OS picks: listening before the server thread even starts, and
    // never shared with another test or process.
    let listener = bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(vec![]));
    let g2 = got.clone();
    let staging = staging.to_path_buf();
    std::thread::spawn(move || serve_bound(listener, &control, &staging, STALL, move |p| g2.lock().unwrap().push(p)));
    (port, got)
}

fn server(staging: &Path) -> (u16, Arc<Mutex<Vec<PathBuf>>>) {
    server_with(staging, Control::new("camera", "secret123"))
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
    assert_eq!((b.imported, b.skipped, b.waiting), (0, 1, 0), "{b:?}");
}

/// J7-09: shots that couldn't be filed are counted as waiting (the bar says so).
#[test]
fn shots_that_cannot_be_filed_are_counted_as_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Settings::default();
    // The library is a file, not a folder: nothing can be filed into it.
    let lib = dir.path().join("Library");
    std::fs::write(&lib, b"not a folder").unwrap();
    s.photos.dest = Some(lib);
    s.photos.layout = "{year}/{date}".into();
    let staging = dir.path().join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    for n in 0..2 {
        let raw = crate::testkit::raw_bytes("2026:11:24 14:00:00", None, format!("shot {n}").as_bytes());
        std::fs::write(staging.join(format!("DSC0100{n}.ARW")), &raw).unwrap();
    }
    let b = import_staged(&staging, &s);
    assert!(!b.errors.is_empty(), "{b:?}");
    assert_eq!((b.imported, b.waiting), (0, 2), "{b:?}");
}

#[test]
fn switched_off_turns_cameras_away() {
    let dir = tempfile::tempdir().unwrap();
    let control = Control::new("camera", "secret123");
    control.set_on(false);
    let (port, _) = server_with(dir.path(), control.clone());
    let mut c = Client::connect(port);
    c.cmd("USER camera");
    assert!(c.cmd("PASS secret123").starts_with("530"), "no login while switched off");
    control.set_on(true);
    let mut c = Client::connect(port);
    c.cmd("USER camera");
    assert!(c.cmd("PASS secret123").starts_with("230"));
}

fn reachable(all: Vec<(&str, std::net::IpAddr)>) -> Vec<(String, String, AddressKind)> {
    super::camera_reachable(all.into_iter().map(|(n, ip)| (n.to_string(), ip)).collect())
        .into_iter()
        .map(|a| (a.adapter, a.ip, a.kind))
        .collect()
}

#[test]
fn camera_address_skips_vpns_and_virtual_adapters() {
    use std::net::{IpAddr, Ipv4Addr};
    let ip = |a, b, c, d| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
    // This Mac on 2026-11-27: a VPN (utun4) was the default route, so the old routing trick chose 172.16.0.2.
    let mac =
        vec![("lo0", ip(127, 0, 0, 1)), ("utun4", ip(172, 16, 0, 2)), ("en0", ip(10, 10, 3, 172)), ("en0", "fe80::1".parse().unwrap())];
    assert_eq!(reachable(mac), vec![("en0".into(), "10.10.3.172".into(), AddressKind::Network)]);
    // Windows friendly names: Wi-Fi and Ethernet kept, VPN / Hyper-V / WSL / Tailscale out.
    let win = vec![
        ("Tailscale", ip(100, 101, 2, 3)),
        ("vEthernet (WSL (Hyper-V firewall))", ip(172, 29, 16, 1)),
        ("NordLynx VPN", ip(10, 5, 0, 2)),
        ("Wi-Fi", ip(192, 168, 1, 20)),
        ("Ethernet 2", ip(192, 168, 50, 4)),
        // Windows Mobile Hotspot: the camera joins the laptop's own Wi-Fi.
        ("Local Area Connection* 10", ip(192, 168, 137, 1)),
    ];
    let names: Vec<String> = reachable(win).into_iter().map(|(n, ..)| n).collect();
    assert_eq!(names, ["Ethernet 2", "Local Area Connection* 10", "Wi-Fi"]);
    // A public address on a real adapter still counts, after the private ones.
    let mixed = vec![("eth0", ip(203, 0, 113, 9)), ("wlan0", ip(192, 168, 0, 9))];
    assert_eq!(reachable(mixed)[0].1, "192.168.0.9");
}

/// J7-07: setups without a router. macOS Internet Sharing's bridge (a private address) and a
/// self-assigned link-local address (a camera cabled straight in) are offered, after real networks.
#[test]
fn camera_address_offers_internet_sharing_and_direct_cable_last() {
    use std::net::{IpAddr, Ipv4Addr};
    let ip = |a, b, c, d| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
    let all = vec![
        ("bridge100", ip(192, 168, 2, 1)),
        ("en5", ip(169, 254, 7, 7)),
        ("en0", ip(10, 0, 0, 4)),
        // A bridge without a private address isn't Internet Sharing.
        ("bridge0", ip(203, 0, 113, 1)),
    ];
    assert_eq!(
        reachable(all),
        vec![
            ("en0".into(), "10.0.0.4".into(), AddressKind::Network),
            ("bridge100".into(), "192.168.2.1".into(), AddressKind::Sharing),
            ("en5".into(), "169.254.7.7".into(), AddressKind::DirectCable),
        ]
    );
    // With only a direct cable, that's the address to give the camera.
    assert_eq!(reachable(vec![("Ethernet", ip(169, 254, 9, 1))])[0].2, AddressKind::DirectCable);
}

/// J7-06: a password typed with a camera's dial: 8 letters in two groups, nothing that reads as a digit.
#[test]
fn new_passwords_are_easy_to_type_on_a_camera() {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..200 {
        let p = new_password();
        assert_eq!(p.len(), 9, "{p}");
        assert_eq!(p.as_bytes()[4], b'-', "{p}");
        assert!(p.chars().filter(|c| *c != '-').all(|c| PASSWORD_LETTERS.contains(&(c as u8))), "{p}");
        assert!(!p.contains(['l', 'i', 'o']), "{p}");
        seen.insert(p);
    }
    assert!(seen.len() > 190, "random: {} distinct of 200", seen.len());
    let mut t = TetherSettings::default();
    assert!(ensure_password(&mut t) && t.password.len() == 9);
    assert!(!ensure_password(&mut t), "an existing password is kept");
}

#[test]
fn lockout_is_per_user_and_address_and_ends() {
    use unftp_core::auth::AuthenticationError as E;
    let auth = Auth { control: Control::with_lockout("camera", "secret123", Duration::from_millis(300)), events: Arc::new(|_| {}) };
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
    auth.control.set_on(false);
    assert!(matches!(auth.check("camera", Some("secret123"), b), Err(E::IpDisallowed)));
    // No password set (never made): nobody gets in, even with an empty one.
    let auth = Auth { control: Control::new("camera", ""), events: Arc::new(|_| {}) };
    assert!(auth.check("camera", Some(""), a).is_err());
    assert!(auth.check("camera", None, a).is_err());
}

/// J7-01: a login changed in Settings reaches the running receiver: the old password is refused
/// and the new one accepted at once, and lockouts earned with the old login are forgotten.
#[test]
fn login_changes_apply_to_the_running_receiver() {
    let dir = tempfile::tempdir().unwrap();
    let control = Control::new("camera", "secret123");
    let (port, _) = server_with(&dir.path().join("s"), control.clone());
    let mut kept = login(port); // a camera logged in before the change carries on
    // Lock this address out with the old login.
    let mut c = Client::connect(port);
    for _ in 0..MAX_LOGIN_TRIES {
        if c.try_cmd("USER camera").is_none() || c.try_cmd("PASS nope").is_none() {
            c = Client::connect(port);
        }
    }
    assert!(control.set_login("studio", "kmrt-vbza"), "changed");
    assert!(!control.set_login("studio", "kmrt-vbza"), "the same login again is no change");
    assert_eq!(control.user(), "studio");
    let mut c = Client::connect(port);
    c.cmd("USER camera");
    assert!(c.cmd("PASS secret123").starts_with("530"), "the old login is refused");
    let mut c = Client::connect(port);
    c.cmd("USER studio");
    assert!(c.cmd("PASS kmrt-vbza").starts_with("230"), "the new login works without a restart, lockout forgotten");
    assert!(kept.cmd("TYPE I").starts_with("200"), "a session from before the change carries on");
}

/// J7-08: "Let the camera try again" lifts a lockout at once.
#[test]
fn unlock_lets_a_locked_camera_try_again() {
    use unftp_core::auth::AuthenticationError as E;
    let auth = Auth { control: Control::new("camera", "secret123"), events: Arc::new(|_| {}) };
    let a: std::net::IpAddr = "10.0.0.5".parse().unwrap();
    for _ in 0..MAX_LOGIN_TRIES {
        let _ = auth.check("camera", Some("nope"), a);
    }
    assert!(matches!(auth.check("camera", Some("secret123"), a), Err(E::IpDisallowed)), "locked for 5 minutes");
    auth.control.unlock();
    assert!(auth.check("camera", Some("secret123"), a).is_ok());
}

/// A new port: the running receiver stops and frees its port, so the app can listen again.
#[test]
fn stopping_frees_the_port() {
    let dir = tempfile::tempdir().unwrap();
    let control = Control::new("camera", "secret123");
    let listener = bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (c2, staging) = (control.clone(), dir.path().join("s"));
    let done = std::thread::spawn(move || serve_bound(listener, &c2, &staging, STALL, |_| {}));
    let mut open = login(port);
    control.stop();
    done.join().unwrap().unwrap();
    assert!(open.try_cmd("NOOP").is_none_or(|r| !r.starts_with("200")), "connections end with the receiver");
    // Listening again the way the app does (Tether's Start, a port changed back).
    let again = bind(SocketAddr::from(([127, 0, 0, 1], port)));
    assert!(again.is_ok(), "port {port} is free again: {:?}; holders: {}", again.err(), holders(port));
    // Stopping when nothing is serving doesn't stop the next receiver.
    control.stop();
    let (port, _) = server_with(&dir.path().join("s2"), control.clone());
    login(port);
}

/// Who has `port` open (lsof), for a failure message.
fn holders(port: u16) -> String {
    std::process::Command::new("lsof")
        .args(["-nP", &format!("-iTCP:{port}")])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// A server like [`server`] that reports its [`FtpEvent`]s, with its own stall limit.
fn events_server(staging: &Path, stall: Duration) -> (u16, mpsc::Receiver<FtpEvent>) {
    let listener = bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let staging = staging.to_path_buf();
    std::thread::spawn(move || {
        serve_bound_with(
            listener,
            &Control::new("camera", "secret123"),
            &staging,
            stall,
            |_| {},
            move |e| {
                let _ = tx.lock().unwrap().send(e);
            },
        )
    });
    (port, rx)
}

/// The next event that isn't about a connection opening (reported for every connection).
fn next(rx: &mpsc::Receiver<FtpEvent>) -> FtpEvent {
    loop {
        match rx.recv_timeout(Duration::from_secs(10)).expect("an event from the receiver") {
            FtpEvent::Opened { .. } => {}
            e => return e,
        }
    }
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
    // J7-03: a connection that never tries to log in (a camera set to FTPS gives up after AUTH TLS
    // is refused) is reported opened, with the address it reached, then closed without trying.
    let mut c = Client::connect(port);
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), FtpEvent::Opened { camera: local, host: local });
    let auth = c.cmd("AUTH TLS");
    assert!(auth.starts_with('5'), "no FTPS here: {auth}");
    drop(c);
    assert_eq!(next(&rx), FtpEvent::Closed { camera: local, tried: false });
    // A refused login, then closed: tried.
    let mut c = Client::connect(port);
    c.cmd("USER ftpuser");
    let _ = c.try_cmd("PASS secret123");
    assert_eq!(next(&rx), FtpEvent::Refused(local, Refusal::UnknownUser("ftpuser".into())), "J7-08: the user name was the wrong part");
    drop(c);
    assert_eq!(next(&rx), FtpEvent::Closed { camera: local, tried: true });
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
            assert_eq!(e, FtpEvent::Refused(local, Refusal::WrongPassword), "wrong password {n}");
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
    drop(c);
    while let Ok(e) = rx.recv_timeout(Duration::from_millis(300)) {
        assert!(matches!(e, FtpEvent::Opened { .. } | FtpEvent::Closed { tried: true, .. }), "never logged in: {e:?}");
    }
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
