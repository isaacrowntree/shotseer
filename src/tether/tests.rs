use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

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
        // The server starts on its own thread: give it a moment to listen.
        let s = (0..100)
            .find_map(|_| {
                TcpStream::connect(("127.0.0.1", port)).ok().or_else(|| {
                    std::thread::sleep(Duration::from_millis(50));
                    None
                })
            })
            .expect("the server never started listening");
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

/// [stream V: flaky tether tests] Control ports for test servers come from 20000–31999, below
/// every OS's ephemeral range (macOS/Windows 49152+, Linux 32768+). `free_port()` handed out an
/// ephemeral port, which another test's FTP server could take as a passive data port or a client
/// as its local port before this server bound it: the test then talked to the wrong socket
/// ("connection reset" on the greeting, ~15% of parallel tether runs on a loaded Mac).
fn next_port() -> u16 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    // Each test process starts somewhere else in the range (other worktrees run these tests too).
    let base = (std::process::id() % 600) * 20;
    loop {
        let k = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = 20000 + ((base + k) % 12000) as u16;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// Start a server and return its port once it has greeted us: the port is then this server's.
fn server_with(staging: &Path, on: Arc<AtomicBool>) -> (u16, Arc<Mutex<Vec<PathBuf>>>) {
    let got = Arc::new(Mutex::new(vec![]));
    loop {
        let port = next_port();
        let g2 = got.clone();
        let t = TetherSettings { enabled: true, port, user: "camera".into(), password: "secret123".into(), ..Default::default() };
        let staging = staging.to_path_buf();
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let on = on.clone();
        let (tx, failed) = mpsc::channel();
        std::thread::spawn(move || {
            let r = serve_on(addr, &t, &staging, on, move |p| g2.lock().unwrap().push(p));
            let _ = tx.send(r);
        });
        for _ in 0..200 {
            if failed.try_recv().is_ok() {
                break; // couldn't bind after all (taken since): next port
            }
            if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) {
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut hello = String::new();
                if BufReader::new(s).read_line(&mut hello).is_ok() && hello.starts_with("220 siftshot ready") {
                    return (port, got);
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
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
    for _ in 0..MAX_LOGIN_TRIES {
        c.cmd("USER camera");
        assert!(c.cmd("PASS nope").starts_with("530"));
    }
    // Locked out: even the right password is refused now (from this address, for this user).
    let mut c = Client::connect(port);
    c.cmd("USER camera");
    assert!(!c.cmd("PASS secret123").starts_with("230"), "locked after {MAX_LOGIN_TRIES} wrong passwords");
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
