use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};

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
fn virtual_dirs_and_port() {
    assert_eq!(join_virtual("/", "DCIM/100"), "/DCIM/100");
    assert_eq!(join_virtual("/DCIM/100", ".."), "/DCIM");
    assert_eq!(join_virtual("/DCIM", "/x/../y"), "/y");
    assert_eq!(join_virtual("/", "../../.."), "/");
    assert_eq!(parse_port("192,168,1,5,4,1"), Some("192.168.1.5:1025".parse().unwrap()));
    assert_eq!(parse_port("300,1,1,1,1,1"), None);
    assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
}

struct Client {
    r: BufReader<TcpStream>,
    w: TcpStream,
}

impl Client {
    fn connect(port: u16) -> Client {
        let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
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
    fn stor(&mut self, name: &str, bytes: &[u8]) -> String {
        let mut d = self.pasv();
        self.w.write_all(format!("STOR {name}\r\n").as_bytes()).unwrap();
        assert!(self.line().starts_with("150"));
        d.write_all(bytes).unwrap();
        drop(d);
        self.line()
    }
}

fn server(staging: &Path) -> (u16, Arc<Mutex<Vec<PathBuf>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let got = Arc::new(Mutex::new(vec![]));
    let g2 = got.clone();
    let t = TetherSettings { enabled: true, port, user: "camera".into(), password: "secret123".into(), ..Default::default() };
    let staging = staging.to_path_buf();
    std::thread::spawn(move || serve_listener(l, &t, &staging, move |p| g2.lock().unwrap().push(p)));
    (port, got)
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
    assert_eq!(std::fs::read(staging.join("DSC00611.ARW")).unwrap(), body);
    assert_eq!(got.lock().unwrap().as_slice(), &[staging.join("DSC00611.ARW")]);
    assert_eq!(c.cmd("SIZE DSC00611.ARW").trim(), "213 3000000");
    // A different file under a name still waiting in staging doesn't overwrite it.
    assert!(c.stor("DSC00611.ARW", b"other").starts_with("226"));
    assert_eq!(std::fs::read(staging.join("DSC00611_1.ARW")).unwrap(), b"other");
    // Path tricks stay inside staging.
    assert!(c.stor("../../escape.jpg", b"x").starts_with("226"));
    assert!(staging.join("escape.jpg").is_file() && !dir.path().join("escape.jpg").exists());
    // No leftovers from the .part names.
    assert!(std::fs::read_dir(&staging).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".part")));
    assert!(c.cmd("QUIT").starts_with("221"));
}

#[test]
fn wrong_password_is_refused_then_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _) = server(&dir.path().join("s"));
    let mut c = Client::connect(port);
    for _ in 0..MAX_LOGIN_TRIES {
        c.cmd("USER camera");
        assert!(c.cmd("PASS nope").starts_with("530"));
    }
    let mut rest = String::new();
    c.r.read_to_string(&mut rest).unwrap();
    assert!(rest.is_empty(), "connection closed after {MAX_LOGIN_TRIES} tries");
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
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let on = Arc::new(AtomicBool::new(false));
    let t = TetherSettings { enabled: true, port, user: "camera".into(), password: "pw".into(), ..Default::default() };
    let (staging, o2) = (dir.path().to_path_buf(), on.clone());
    std::thread::spawn(move || serve_gated(l, &t, &staging, |_| {}, o2));
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut first = String::new();
    BufReader::new(&mut s).read_line(&mut first).unwrap();
    assert!(first.starts_with("421"));
    on.store(true, Ordering::Relaxed);
    Client::connect(port);
}
