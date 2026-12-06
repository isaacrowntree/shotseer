//! Main library ⇄ travel machine, end to end over a real HTTP server on localhost:
//! pairing (wrong code refused, five attempts per code), sending (content dedupe, renamed day
//! folder reused, new day folder keeps the travel name, non-ASCII and Windows-illegal names),
//! every byte verified, flags and edits remapped, a second send that sends nothing, freeing the
//! travel copies; and the safety rails: a relaying impostor can't make anything be freed, a
//! missing library folder is never recreated, overlapping libraries are refused, a stalled
//! client doesn't block the server.

use shotseer::config::{Keep, Role, Settings};
use shotseer::sync;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// The device id lives beside the settings file `SHOTSEER_CONFIG` names, and is read on every
/// call: set it once for the whole process (never while another test reads it), and run the
/// sync tests one at a time.
fn serial() -> MutexGuard<'static, ()> {
    static CONFIG: OnceLock<tempfile::TempDir> = OnceLock::new();
    static LOCK: Mutex<()> = Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(|p| p.into_inner());
    CONFIG.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        // SAFETY: set once, under LOCK, before any test in this binary reads the environment.
        unsafe { std::env::set_var("SHOTSEER_CONFIG", d.path().join("this-process.json")) };
        d
    });
    guard
}

fn write(p: &Path, bytes: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

/// A main library's settings at `cfg`.
fn main_settings(cfg: &Path, photos: Option<PathBuf>, videos: Option<PathBuf>) {
    let mut ms = Settings::default();
    ms.photos.dest = photos;
    ms.videos.dest = videos;
    ms.sync.role = Role::Main;
    ms.sync.device_name = "Main".into();
    ms.save_to(cfg).unwrap();
}

struct Served {
    addr: String,
    pair: Arc<Mutex<sync::PairWindow>>,
    events: Arc<Mutex<Vec<sync::ServerEvent>>>,
}

/// Serve the main library whose settings are at `cfg` on a free localhost port.
fn serve(cfg: &Path, idle: Duration) -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let pair = Arc::new(Mutex::new(sync::PairWindow::default()));
    let events = Arc::new(Mutex::new(Vec::new()));
    {
        let (pair, events, cfg) = (pair.clone(), events.clone(), cfg.to_path_buf());
        std::thread::spawn(move || sync::serve_listener(listener, idle, cfg, pair, Arc::new(move |e| events.lock().unwrap().push(e))));
    }
    assert_eq!(sync::get_hello(&addr).unwrap().role, Role::Main);
    Served { addr, pair, events }
}

fn travel_settings(photos: PathBuf, videos: Option<PathBuf>) -> Settings {
    let mut ts = Settings::default();
    ts.photos.dest = Some(photos);
    ts.videos.dest = videos;
    ts.sync.device_name = "Travel".into();
    ts
}

fn pair(srv: &Served, ts: &mut Settings) -> shotseer::config::Peer {
    let code = srv.pair.lock().unwrap().open();
    sync::pair_settings(&srv.addr, &code, ts).unwrap()
}

fn push(addr: &str, peer: &shotseer::config::Peer, ts: &Settings) -> anyhow::Result<sync::Report> {
    sync::push(addr, peer, ts, &mut |_, _, _, _, _| {}, &AtomicBool::new(false))
}

#[test]
fn travel_machine_hands_everything_to_the_main_library() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();

    // Main library: already has DSC1 (in a day folder renamed after the shoot).
    let main = t.path().join("main");
    let main_cfg = t.path().join("main.json");
    write(&main.join("Photos/2026/2026-11-21 Wedding/DSC1.ARW"), b"raw one");
    write(&main.join("Videos/.shotseer/library-id"), b"main-videos");
    main_settings(&main_cfg, Some(main.join("Photos")), Some(main.join("Videos")));

    // Travel machine: DSC1 (same bytes), DSC2 + JPEG twin (a flag and an edit), a clip on a new day.
    let trav = t.path().join("travel");
    let day = "2026/2026-11-21 Byron Bay";
    write(&trav.join(format!("Photos/{day}/DSC1.ARW")), b"raw one");
    write(&trav.join(format!("Photos/{day}/DSC2.ARW")), b"raw two");
    write(&trav.join(format!("Photos/{day}/DSC2.JPG")), b"jpeg two");
    write(&trav.join("Videos/2026/2026-11-22 Surf/C0001.MP4"), &vec![7u8; 3 << 20]);
    write(&trav.join("Photos/.shotseer/flags.json"), format!(r#"{{"{day}/DSC2.ARW": "pick"}}"#).as_bytes());
    write(&trav.join("Photos/.shotseer/edits.json"), format!(r#"{{"{day}/DSC2.ARW": {{"exposure": 0.5}}}}"#).as_bytes());
    let mut ts = travel_settings(trav.join("Photos"), Some(trav.join("Videos")));

    let srv = serve(&main_cfg, sync::IDLE_TIMEOUT);
    let addr = srv.addr.clone();
    let code = srv.pair.lock().unwrap().open();

    // An impostor (no pairing secret) gets no signed answer; a made-up secret is refused.
    let fake = shotseer::config::Peer { id: shotseer::config::device_id(), name: "Main".into(), token: "not-the-token".into(), addr: None };
    assert!(sync::prove(&addr, &fake).is_err(), "unpaired: nothing to prove against");

    // Pairing: a wrong code is refused, the shown code works.
    assert!(sync::pair_settings(&addr, "000000", &mut ts).is_err());
    let peer = sync::pair_settings(&addr, &code, &mut ts).unwrap();
    assert_eq!((peer.name.as_str(), ts.sync.role), ("Main", Role::Travel));
    assert_eq!(Settings::load_from(&main_cfg).sync.peers.len(), 1, "the main library remembers the travel machine");
    assert_eq!(Settings::load_from(&main_cfg).sync.peers[0].token, peer.token, "both sides hold the same secret");
    assert!(sync::pair_settings(&addr, &code, &mut ts.clone()).is_err(), "a code works once");
    assert!(sync::prove(&addr, &peer).is_ok(), "the real main library proves itself");
    assert!(sync::prove(&addr, &fake).is_err(), "a wrong secret doesn't");
    let mut liar = peer.clone();
    liar.token = "x".repeat(64);
    assert!(push(&addr, &liar, &ts).is_err());

    // Send.
    let rep = push(&addr, &peer, &ts).unwrap();
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);
    assert_eq!(rep.sent.len(), 4);
    assert_eq!(rep.sent.iter().filter(|s| !s.existed).count(), 3, "DSC1 was already there");
    let m = |p: &str| fs::read(main.join(p)).unwrap();
    assert_eq!(m("Photos/2026/2026-11-21 Wedding/DSC2.ARW"), b"raw two", "an existing (renamed) day folder is reused");
    assert_eq!(m("Photos/2026/2026-11-21 Wedding/DSC2.JPG"), b"jpeg two");
    assert_eq!(m("Videos/2026/2026-11-22 Surf/C0001.MP4"), vec![7u8; 3 << 20], "a new day keeps the travel folder's name");
    assert!(!main.join("Photos/2026/2026-11-21 Wedding/DSC1_1.ARW").exists(), "no duplicate of DSC1");
    let flags = fs::read_to_string(main.join("Photos/.shotseer/flags.json")).unwrap();
    let edits = fs::read_to_string(main.join("Photos/.shotseer/edits.json")).unwrap();
    assert!(flags.contains("2026/2026-11-21 Wedding/DSC2.ARW") && flags.contains("pick"), "{flags}");
    assert!(edits.contains("2026/2026-11-21 Wedding/DSC2.ARW") && edits.contains("0.5"), "{edits}");

    // Sending again sends nothing.
    let again = push(&addr, &peer, &ts).unwrap();
    assert_eq!((again.sent.len(), again.bytes_sent), (4, 0));
    assert!(again.sent.iter().all(|s| s.existed));

    // Keep everything: nothing removed.
    assert_eq!(sync::free(&addr, &peer, &again, Keep::All, 30).unwrap().files, 0);
    // Freeing only deletes what the main library re-reads and confirms, and what's unchanged here:
    // DSC2.JPG lost on the main side and DSC2.ARW edited here both stay.
    fs::remove_file(main.join("Photos/2026/2026-11-21 Wedding/DSC2.JPG")).unwrap();
    fs::write(trav.join(format!("Photos/{day}/DSC2.ARW")), b"raw two, edited").unwrap();

    // A device in the middle (e.g. answering Bonjour as the main library) that relays to the
    // real one but turns "not there" into "there": its answers no longer carry a valid
    // signature, so nothing is freed.
    let tampering = relay(&addr, Relay::Tamper);
    let err = sync::free(&tampering, &peer, &again, Keep::Free, 30).unwrap_err();
    assert!(format!("{err:#}").contains("didn't sign"), "{err:#}");
    for f in ["DSC1.ARW", "DSC2.ARW", "DSC2.JPG"] {
        assert!(trav.join(format!("Photos/{day}/{f}")).exists(), "{f} kept");
    }
    assert!(trav.join("Videos/2026/2026-11-22 Surf/C0001.MP4").exists());
    // Relaying unchanged is harmless: it is just the real main library answering.
    assert!(sync::prove(&relay(&addr, Relay::Honest), &peer).is_ok());
    // A recorded request can't be played again.
    let err = sync::prove(&relay(&addr, Relay::Replay), &peer).unwrap_err();
    assert!(format!("{err:#}").contains("replayed"), "{err:#}");

    let f = sync::free(&addr, &peer, &again, Keep::Free, 30).unwrap();
    let (n, bytes) = (f.files, f.bytes);
    assert_eq!(n, 2, "DSC1.ARW and the clip");
    assert_eq!(bytes, (7 + (3 << 20)) as u64);
    assert!(trav.join(format!("Photos/{day}/DSC2.JPG")).exists() && trav.join(format!("Photos/{day}/DSC2.ARW")).exists());
    fs::remove_file(trav.join(format!("Photos/{day}/DSC2.JPG"))).unwrap();
    fs::remove_file(trav.join(format!("Photos/{day}/DSC2.ARW"))).unwrap();
    assert!(sync::media_files(&trav.join("Photos")).is_empty() && sync::media_files(&trav.join("Videos")).is_empty());
    assert!(!trav.join("Videos/2026").exists(), "emptied day and year folders are removed");
    assert!(trav.join("Photos/.shotseer").exists(), "library state stays");
    let tflags = fs::read_to_string(trav.join("Photos/.shotseer/flags.json")).unwrap();
    assert!(tflags.contains("DSC2.ARW"), "a kept file keeps its flag: {tflags}");

    let ev = srv.events.lock().unwrap();
    assert!(ev.iter().any(|e| matches!(e, sync::ServerEvent::Paired { .. })));
    assert_eq!(ev.iter().filter(|e| matches!(e, sync::ServerEvent::Received { existed: false, .. })).count(), 3);
}

#[derive(Clone, Copy, PartialEq)]
enum Relay {
    Honest,
    /// Flip every "false" in /v2/verify answers to "true".
    Tamper,
    /// Send each request twice, answer with the second reply.
    Replay,
}

/// A man in the middle on localhost: forwards each request to `to` and its answer back.
fn relay(to: &str, mode: Relay) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let to = to.to_string();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let to = to.clone();
            std::thread::spawn(move || {
                let mut c = c;
                let req = read_message(&mut c);
                let verify = String::from_utf8_lossy(&req).starts_with("POST /v2/verify");
                let mut resp = vec![];
                for _ in 0..if mode == Relay::Replay { 2 } else { 1 } {
                    let mut up = TcpStream::connect(&to).unwrap();
                    up.write_all(&req).unwrap();
                    resp.clear();
                    up.read_to_end(&mut resp).unwrap();
                }
                if mode == Relay::Tamper && verify {
                    resp = String::from_utf8_lossy(&resp).replace("false", "true ").into_bytes(); // same length
                }
                let _ = c.write_all(&resp);
            });
        }
    });
    addr
}

/// One HTTP request (head + Content-Length body), as bytes.
fn read_message(c: &mut TcpStream) -> Vec<u8> {
    let mut buf = vec![];
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if c.read(&mut b).unwrap() == 0 {
            return buf;
        }
        buf.push(b[0]);
    }
    let head = String::from_utf8_lossy(&buf).to_lowercase();
    let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).map(|v| v.trim().parse().unwrap()).unwrap_or(0);
    let mut body = vec![0u8; len];
    c.read_exact(&mut body).unwrap();
    buf.extend(body);
    buf
}

#[test]
fn foreign_names_are_kept_or_made_legal_everywhere() {
    let _g = serial();
    assert_eq!(sync::sanitize_rel("2026/Photo 12:30.jpg").unwrap(), "2026/Photo 12_30.jpg");
    assert_eq!(sync::sanitize_rel("Trip. /a?b*.JPG").unwrap(), "Trip/a_b_.JPG", "trailing dots and spaces go");
    assert_eq!(sync::sanitize_rel("x/CON.txt").unwrap(), "x/CON_.txt");
    assert_eq!(sync::sanitize_rel("x/com1").unwrap(), "x/com1_");
    assert_eq!(sync::sanitize_rel("x/LPT².jpg").unwrap(), "x/LPT²_.jpg");
    assert_eq!(sync::sanitize_rel("CONIN$/CONOUT$.log").unwrap(), "CONIN$_/CONOUT$_.log");
    assert_eq!(sync::sanitize_rel("console/COM10.jpg").unwrap(), "console/COM10.jpg", "not reserved");
    assert_eq!(sync::sanitize_rel("東京旅行/IMG_1.JPG").unwrap(), "東京旅行/IMG_1.JPG");
    for bad in [
        "../x.jpg",
        "a/../../x",
        "/etc/x",
        "\\\\nas\\x",
        "C:/x.jpg",
        "c:x.jpg",
        "a//b.jpg",
        "./a.jpg",
        ".shotseer/flags.json",
        "a/.ShotSeer/x",
        "",
    ] {
        assert!(sync::sanitize_rel(bad).is_err(), "{bad}");
    }

    // End to end: non-ASCII folders (one whose first 10 bytes split a character) and a macOS-legal
    // name that Windows forbids.
    let t = tempfile::tempdir().unwrap();
    let main = t.path().join("main/Photos");
    write(&main.join(".shotseer/library-id"), b"main-photos");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(main.clone()), None);
    let trav = t.path().join("travel/Photos");
    write(&trav.join("2026/東京旅行/IMG1.JPG"), b"tokyo");
    // A travel Mac's names Windows can't even create (a colon, a folder ending in a space): only where
    // they can exist. On Windows the travel side is Windows too, so they never arrive from it.
    let mac_names = !cfg!(windows);
    if mac_names {
        write(&trav.join("2026/2026-11-23 Vacances été/Photo 12:30.JPG"), b"ete");
        write(&trav.join("2026/Été à Noël /DSC9.JPG"), b"noel");
    }
    let mut ts = travel_settings(trav.clone(), None);
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);
    let rep = push(&srv.addr, &peer, &ts).unwrap();
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);
    assert_eq!(fs::read(main.join("2026/東京旅行/IMG1.JPG")).unwrap(), b"tokyo");
    if mac_names {
        assert_eq!(fs::read(main.join("2026/2026-11-23 Vacances été/Photo 12_30.JPG")).unwrap(), b"ete");
        assert_eq!(fs::read(main.join("2026/Été à Noël/DSC9.JPG")).unwrap(), b"noel");
        let mains: Vec<&str> = rep.sent.iter().map(|s| s.main_rel.as_str()).collect();
        assert!(mains.contains(&"2026/2026-11-23 Vacances été/Photo 12_30.JPG"), "the main library's name is what's remembered: {mains:?}");
    }
    // …so freeing finds them all.
    assert_eq!(sync::free(&srv.addr, &peer, &rep, Keep::Free, 30).unwrap().files, if mac_names { 3 } else { 1 });
}

#[test]
fn damaged_uploads_are_refused_and_leave_nothing_behind() {
    let t = tempfile::tempdir().unwrap();
    let good = blake3::hash(b"the real bytes").to_hex().to_string();
    // Wrong content for the announced hash, and a short upload.
    assert!(sync::stage(&mut &b"other bytes!!!"[..], t.path(), "x/DSC1.ARW", &good, 14).is_err());
    assert!(sync::stage(&mut &b"the real"[..], t.path(), "x/DSC1.ARW", &good, 14).is_err());
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 0, "no partial files left");
    let ok = sync::stage(&mut &b"the real bytes"[..], t.path(), "x/DSC1.ARW", &good, 14).unwrap();
    assert_eq!(fs::read(ok).unwrap(), b"the real bytes");
}

#[test]
fn pairing_closes_after_five_attempts_and_same_storage_is_refused() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("Photos");
    fs::create_dir_all(lib.join(".shotseer")).unwrap();
    write(&lib.join("2026/2026-11-21/DSC1.ARW"), b"raw one");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(lib.clone()), None);
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let code = srv.pair.lock().unwrap().open();
    let mut ts = travel_settings(lib.clone(), None); // the same folder as the main library: e.g. a shared or synced drive
    for _ in 0..5 {
        assert!(sync::pair_settings(&srv.addr, "111111", &mut ts).is_err());
    }
    assert!(sync::pair_settings(&srv.addr, &code, &mut ts).is_err(), "five attempts close the window");
    assert!(Settings::load_from(&cfg).sync.peers.is_empty(), "no wrong attempt paired anything");
    let peer = pair(&srv, &mut ts);
    let err = push(&srv.addr, &peer, &ts).unwrap_err();
    assert!(format!("{err:#}").contains("same storage"), "{err:#}");
    assert!(lib.join("2026/2026-11-21/DSC1.ARW").exists());
}

#[test]
fn a_missing_or_empty_library_folder_is_never_recreated_or_filled() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let photos = t.path().join("main/Photos");
    write(&photos.join("2026/2026-11-20/OLD.JPG"), b"old");
    let unplugged = t.path().join("Volumes/Videos"); // its parent exists, as /Volumes does
    fs::create_dir_all(unplugged.parent().unwrap()).unwrap();
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(photos.clone()), Some(unplugged.clone()));
    let trav = t.path().join("travel");
    write(&trav.join("Photos/2026/2026-11-21/A.JPG"), b"a photo");
    write(&trav.join("Videos/2026/2026-11-21/C1.MP4"), b"a clip");
    let mut ts = travel_settings(trav.join("Photos"), Some(trav.join("Videos")));
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);

    let rep = push(&srv.addr, &peer, &ts).unwrap();
    assert_eq!(rep.sent.len(), 1, "the photo goes: {:?}", rep.failed);
    assert_eq!(rep.failed.len(), 1, "the clip has nowhere to go: {:?}", rep.failed);
    assert!(!unplugged.exists(), "an unplugged drive's folder isn't recreated");

    // An empty folder (an unmounted mount point) isn't a library either.
    fs::create_dir_all(&unplugged).unwrap();
    let rep = push(&srv.addr, &peer, &ts).unwrap();
    assert_eq!(rep.failed.len(), 1, "{:?}", rep.failed);
    assert_eq!(fs::read_dir(&unplugged).unwrap().count(), 0, "nothing written into an empty mount point");
    assert!(trav.join("Videos/2026/2026-11-21/C1.MP4").exists());

    // The photo library vanishing after it was opened: verify refuses, nothing is freed.
    let moved = t.path().join("main/Photos-away");
    fs::rename(&photos, &moved).unwrap();
    fs::create_dir_all(&photos).unwrap();
    let freed = sync::free(&srv.addr, &peer, &rep, Keep::Free, 30).unwrap();
    assert_eq!((freed.files, freed.bytes), (0, 0));
    assert!(trav.join("Photos/2026/2026-11-21/A.JPG").exists());
    assert_eq!(fs::read_dir(&photos).unwrap().count(), 0, "the empty stand-in isn't written to");
}

#[test]
fn overlapping_libraries_are_refused() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    // Main library on a shared drive, with the travel machine's library inside it.
    let nas = t.path().join("nas/Photos");
    write(&nas.join("2026/2026-11-21/MAIN.JPG"), b"main's");
    write(&nas.join("Laptop/2026/2026-11-21/LAPTOP.JPG"), b"laptop's");
    write(&nas.join("Laptop/.shotseer/library-id"), b"laptop-photos");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(nas.clone()), None);
    // The main library's own walks skip the nested one: its files aren't the main library's.
    let mine = sync::media_files(&nas);
    assert_eq!(mine, vec![nas.join("2026/2026-11-21/MAIN.JPG")]);
    assert_eq!(shotseer::library::Library::open(&nas, &[]).unwrap().file_count(), 1);

    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let mut ts = travel_settings(nas.join("Laptop"), None);
    let peer = pair(&srv, &mut ts);
    let err = push(&srv.addr, &peer, &ts).unwrap_err();
    assert!(format!("{err:#}").contains("overlap"), "travel inside main: {err:#}");

    // The other way round: the main library's folder inside the travel machine's.
    let main_id = sync::prove(&srv.addr, &peer).unwrap()["photos"].clone();
    let trav = t.path().join("travel/Photos");
    write(&trav.join("2026/2026-11-22/T.JPG"), b"travel's");
    write(&trav.join("Backup/Main/.shotseer/library-id"), main_id.as_bytes());
    let ts = travel_settings(trav.clone(), None);
    let err = push(&srv.addr, &peer, &ts).unwrap_err();
    assert!(format!("{err:#}").contains("overlap"), "main inside travel: {err:#}");
    assert!(nas.join("Laptop/2026/2026-11-21/LAPTOP.JPG").exists());
}

#[test]
fn a_stalled_client_doesnt_block_the_server() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let lib = t.path().join("Photos");
    write(&lib.join(".shotseer/library-id"), b"main-photos");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(lib), None);
    let srv = serve(&cfg, Duration::from_millis(800));
    // More silent connections than the server serves at once, and one that stops mid-body.
    let mut silent: Vec<TcpStream> = (0..sync::MAX_CONNECTIONS + 4).map(|_| TcpStream::connect(&srv.addr).unwrap()).collect();
    let mut partial = TcpStream::connect(&srv.addr).unwrap();
    partial.write_all(b"POST /v2/have HTTP/1.1\r\nHost: x\r\nContent-Length: 1000\r\n\r\n{\"stream\":").unwrap();
    let start = Instant::now();
    assert_eq!(sync::get_hello(&srv.addr).unwrap().role, Role::Main, "served once the stalled ones time out");
    assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
    // The server hangs up on them.
    for s in silent.iter_mut().chain([&mut partial]) {
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut buf = [0u8; 512];
        let closed = loop {
            match s.read(&mut buf) {
                Ok(0) => break true,
                Ok(_) => {} // an error answer, then the close
                Err(e) => break e.kind() == std::io::ErrorKind::ConnectionReset,
            }
        };
        assert!(closed, "a stalled connection is dropped");
    }
}

/// J8-01 / J10-03: every part of a photo's record travels (keywords, captions, stars, labels, the
/// edit with its dust spots and lens setting), and freeing never deletes a travel copy whose
/// record the main library doesn't hold: a keyword typed after the send keeps the file here.
#[test]
fn every_photo_record_travels_and_freeing_never_drops_unconfirmed_metadata() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let main = t.path().join("main/Photos");
    write(&main.join(".shotseer/library-id"), b"main-photos");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(main.clone()), None);
    let trav = t.path().join("travel/Photos");
    let day = "2026/2026-11-21 Beach";
    let (one, two) = (trav.join(format!("{day}/IMG1.JPG")), trav.join(format!("{day}/IMG2.JPG")));
    write(&one, b"jpeg one");
    write(&two, b"jpeg two");
    fs::create_dir_all(trav.join(".shotseer")).unwrap();
    use shotseer::library;
    library::set_keywords(&one, &["Places|Byron".into()]).unwrap();
    library::set_iptc(&one, &library::Iptc { caption: Some("Sunrise swim".into()), ..Default::default() }).unwrap();
    library::set_rating(&one, 4).unwrap();
    library::set_label(&one, Some("Green")).unwrap();
    let edit: shotseer::develop::Edit =
        serde_json::from_str(r#"{"exposure":0.5,"angle":1.5,"crop":[0.1,0.1,0.8,0.8],"lens":"off","spots":[{"x":0.3,"y":0.4,"r":0.01}]}"#)
            .unwrap();
    shotseer::develop::save_edit(&one, &edit).unwrap();
    library::set_flag(&two, Some("pick")).unwrap();
    let mut ts = travel_settings(trav.clone(), None);
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);

    let rep = push(&srv.addr, &peer, &ts).unwrap();
    assert!(rep.complete(), "{:?}", rep.failed);
    let m1 = format!("{day}/IMG1.JPG");
    assert_eq!(library::load_keywords(&main).get(&m1), Some(&vec!["Places|Byron".to_string()]));
    assert_eq!(library::load_iptc(&main).get(&m1).and_then(|i| i.caption.clone()).as_deref(), Some("Sunrise swim"));
    assert_eq!(library::load_ratings(&main).get(&m1), Some(&4));
    assert_eq!(library::load_labels(&main).get(&m1).map(String::as_str), Some("Green"));
    assert_eq!(shotseer::develop::load_edits(&main).get(&m1), Some(&edit.sanitize()), "the edit, spots and lens included");

    // A keyword typed on the road after the send: that file stays until it's sent again.
    library::set_keywords(&two, &["Surf".into()]).unwrap();
    let f = sync::free(&srv.addr, &peer, &rep, Keep::Free, 30).unwrap();
    assert_eq!((f.files, f.changed_here), (1, 1), "{f:?}");
    assert!(two.exists() && !one.exists());
    assert!(library::load_keywords(&trav).contains_key(&format!("{day}/IMG2.JPG")), "its keyword is still here");
    // Send again: now it goes, and the keyword is on the main library.
    let rep = push(&srv.addr, &peer, &ts).unwrap();
    assert_eq!(sync::free(&srv.addr, &peer, &rep, Keep::Free, 30).unwrap().files, 1);
    assert_eq!(library::load_keywords(&main).get(&format!("{day}/IMG2.JPG")), Some(&vec!["Surf".to_string()]));
    assert_eq!(library::load_flags(&main).get(&format!("{day}/IMG2.JPG")).map(String::as_str), Some("pick"));
}

/// J8-07: a value changed on both machines keeps the newer change (and the main library logs what
/// it kept); clearing a flag on the travel machine clears it on the main library.
#[test]
fn newest_change_wins_and_removals_travel() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let main = t.path().join("main/Photos");
    let day = "2026/2026-11-21";
    write(&main.join(format!("{day}/A.JPG")), b"a");
    write(&main.join(format!("{day}/B.JPG")), b"b");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(main.clone()), None);
    let trav = t.path().join("travel/Photos");
    write(&trav.join(format!("{day}/A.JPG")), b"a");
    write(&trav.join(format!("{day}/B.JPG")), b"b");
    fs::create_dir_all(trav.join(".shotseer")).unwrap();
    let mut ts = travel_settings(trav.clone(), None);
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);
    use shotseer::library::{load_flags, set_flag};
    let (ta, tb, ma) = (trav.join(format!("{day}/A.JPG")), trav.join(format!("{day}/B.JPG")), main.join(format!("{day}/A.JPG")));
    set_flag(&tb, Some("pick")).unwrap();
    push(&srv.addr, &peer, &ts).unwrap();
    assert_eq!(load_flags(&main).get(&format!("{day}/B.JPG")).map(String::as_str), Some("pick"));

    // Times are set explicitly: the test owns the clock.
    set_flag(&ta, Some("pick")).unwrap();
    shotseer::records::touch_at_for_tests(&trav, &format!("{day}/A.JPG"), "flags.json", 1_000).unwrap();
    set_flag(&ma, Some("reject")).unwrap();
    shotseer::records::touch_at_for_tests(&main, &format!("{day}/A.JPG"), "flags.json", 2_000).unwrap();
    set_flag(&tb, None).unwrap();
    let rep = push(&srv.addr, &peer, &ts).unwrap();
    let f = load_flags(&main);
    assert_eq!(f.get(&format!("{day}/A.JPG")).map(String::as_str), Some("reject"), "the newer change at home is kept");
    assert_eq!(f.get(&format!("{day}/B.JPG")), None, "unflagging travels");
    assert_eq!(rep.kept_main, vec![(format!("{day}/A.JPG"), "flags.json".to_string())]);
    let log = fs::read_to_string(main.join(".shotseer/sync-log.tsv")).unwrap();
    assert!(log.contains("A.JPG\tflags.json\tkept") && log.contains("\"reject\"\t\"pick\""), "{log}");
    // The main library holds a newer value: that counts as confirmed, so A can be freed.
    assert_eq!(sync::free(&srv.addr, &peer, &rep, Keep::Free, 30).unwrap().files, 2);
}

/// J8-02 / J8-06: a stopped send says how far it got and what's left, offers to free only what
/// went, survives a restart (the report is kept), and sending again finishes the job.
#[test]
fn a_stopped_send_reports_honestly_and_the_rest_follows() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let main = t.path().join("main/Photos");
    write(&main.join(".shotseer/library-id"), b"main-photos");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(main.clone()), None);
    let trav = t.path().join("travel/Photos");
    for i in 0..5 {
        write(&trav.join(format!("2026/2026-11-21/P{i}.JPG")), format!("photo {i}").as_bytes());
    }
    let mut ts = travel_settings(trav.clone(), None);
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);

    // The user presses Stop once two files are across.
    let cancel = AtomicBool::new(false);
    let rep = sync::push(
        &srv.addr,
        &peer,
        &ts,
        &mut |i, _, b, _, _| {
            if i >= 2 && b > 0 {
                cancel.store(true, std::sync::atomic::Ordering::SeqCst)
            }
        },
        &cancel,
    )
    .unwrap();
    assert_eq!((rep.sent.len(), rep.remaining, rep.total), (2, 3, 5), "{rep:?}");
    assert!(rep.stopped.as_deref().is_some_and(|s| s.contains("stopped")), "{:?}", rep.stopped);
    assert!(!rep.complete());
    assert_eq!(rep.freeable(), rep.sent.iter().map(|s| s.size).sum::<u64>(), "only what went can be freed");
    assert_eq!(sync::pending(&ts), (5, 35), "nothing is known home before the report is kept");

    // Kept across a restart.
    sync::save_last(&rep).unwrap();
    let back = sync::load_last().unwrap();
    assert_eq!((back.sent.len(), back.remaining), (2, 3));
    assert_eq!(sync::pending(&ts).0, 3, "three files aren't home yet");

    // The main library goes away mid-send: it stops after a few failures, not one per file.
    let gone = relay_dropping_uploads(&srv.addr);
    let lost = push(&gone, &peer, &ts).unwrap();
    assert!(lost.stopped.as_deref().is_some_and(|s| s.starts_with("Lost Main")), "{:?}", lost.stopped);
    assert_eq!((lost.failed.len(), lost.remaining), (3, 0), "{lost:?}");

    let all = push(&srv.addr, &peer, &ts).unwrap();
    assert!(all.complete() && all.sent.len() == 5, "{all:?}");
    sync::save_last(&all).unwrap();
    assert_eq!(sync::pending(&ts), (0, 0));
    sync::clear_last();
}

/// A relay that passes everything but uploads, which it drops (Wi-Fi gone mid-send).
fn relay_dropping_uploads(to: &str) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let to = to.to_string();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let to = to.clone();
            std::thread::spawn(move || {
                let mut c = c;
                let req = read_message(&mut c);
                if req.starts_with(b"PUT ") {
                    return; // hang up
                }
                let mut up = TcpStream::connect(&to).unwrap();
                up.write_all(&req).unwrap();
                let mut resp = vec![];
                up.read_to_end(&mut resp).unwrap();
                let _ = c.write_all(&resp);
            });
        }
    });
    addr
}

/// J8-13 / J8-08: received shots get the main library's backup copy (verified), and an unplugged
/// drive on the main library is named from the travel machine's side.
#[test]
fn received_shots_reach_the_backup_and_an_unplugged_main_drive_is_named() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let photos = t.path().join("main/Photos");
    write(&photos.join(".shotseer/library-id"), b"main-photos");
    let backup = t.path().join("backup/Photos");
    write(&backup.join("README"), b"a backup drive");
    let videos = t.path().join("Volumes/Videos"); // not plugged in
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(photos.clone()), Some(videos.clone()));
    let mut ms = Settings::load_from(&cfg);
    ms.photos.backup = Some(backup.clone());
    ms.save_to(&cfg).unwrap();
    let trav = t.path().join("travel");
    write(&trav.join("Photos/2026/2026-11-21/A.JPG"), b"a photo");
    write(&trav.join("Videos/2026/2026-11-21/C1.MP4"), b"a clip");
    let mut ts = travel_settings(trav.join("Photos"), Some(trav.join("Videos")));
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);
    let rep = push(&srv.addr, &peer, &ts).unwrap();
    assert_eq!(fs::read(backup.join("2026/2026-11-21/A.JPG")).unwrap(), b"a photo", "mirrored to the backup drive");
    assert_eq!(rep.failed.len(), 1);
    let why = &rep.failed[0].1;
    assert!(why.contains("Main's videos drive") && why.contains("isn't plugged in"), "{why}");
    assert!(!why.contains("this computer"), "never 'this computer' on the other machine: {why}");
    assert!(
        srv.events.lock().unwrap().iter().any(|e| matches!(e, sync::ServerEvent::Failed { error, .. } if error.contains("videos drive"))),
        "the main library shows it too"
    );
}

/// J8-15: a sidecar edited on the road after an earlier send replaces the main library's (the
/// newer one wins; the older is kept aside), never a `DSC1_1.xmp` orphan Lightroom ignores.
#[test]
fn an_edited_sidecar_follows_its_photo() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let main = t.path().join("main/Photos");
    write(&main.join(".shotseer/library-id"), b"main-photos");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(main.clone()), None);
    let trav = t.path().join("travel/Photos");
    let day = "2026/2026-11-21";
    let x = |date: &str, rating: u8| {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:MetadataDate="{date}" xmp:Rating="{rating}"/></rdf:RDF></x:xmpmeta>"#
        )
    };
    write(&trav.join(format!("{day}/DSC1.ARW")), b"raw one");
    write(&trav.join(format!("{day}/DSC1.xmp")), x("2026-11-21T10:00:00+11:00", 2).as_bytes());
    let mut ts = travel_settings(trav.clone(), None);
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);
    push(&srv.addr, &peer, &ts).unwrap();
    // (a different size: the hash cache trusts size + modification second, as for any library file)
    write(&trav.join(format!("{day}/DSC1.xmp")), format!("{}\n", x("2026-11-22T09:00:00+11:00", 5)).as_bytes());
    let rep = push(&srv.addr, &peer, &ts).unwrap();
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);
    let names: Vec<String> = fs::read_dir(main.join(day)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!names.iter().any(|n| n.contains("_1")), "no orphan sidecar: {names:?}");
    let now = fs::read_to_string(main.join(format!("{day}/DSC1.xmp"))).unwrap();
    assert!(now.contains(r#"xmp:Rating="5""#), "the newer sidecar is the photo's: {now} {names:?}");
    let kept = fs::read_dir(main.join(".shotseer/replaced-sidecars").join(day)).unwrap().count();
    assert_eq!(kept, 1, "the older one is kept aside");
}

/// J8-14: a segment named differently on each machine lands in the main library's segment with
/// the same number, never a second "01" folder.
#[test]
fn segments_match_by_number() {
    let _g = serial();
    let t = tempfile::tempdir().unwrap();
    let main = t.path().join("main/Photos");
    write(&main.join("2026/2026-11-21 Smith Wedding/01 Getting ready/OLD.JPG"), b"old");
    let cfg = t.path().join("main.json");
    main_settings(&cfg, Some(main.clone()), None);
    let trav = t.path().join("travel/Photos");
    write(&trav.join("2026/2026-11-21 Wedding/01 Ceremony/NEW.JPG"), b"new");
    write(&trav.join("2026/2026-11-21 Wedding/02 Reception/R.JPG"), b"r");
    let mut ts = travel_settings(trav, None);
    let srv = serve(&cfg, sync::IDLE_TIMEOUT);
    let peer = pair(&srv, &mut ts);
    assert!(push(&srv.addr, &peer, &ts).unwrap().complete());
    let day = main.join("2026/2026-11-21 Smith Wedding");
    assert_eq!(fs::read(day.join("01 Getting ready/NEW.JPG")).unwrap(), b"new");
    assert_eq!(fs::read(day.join("02 Reception/R.JPG")).unwrap(), b"r");
    assert!(!day.join("01 Ceremony").exists());
}

/// Sync carries every registered store (`photo_state`): the AI index always, faces and names only
/// when both computers let names travel; freeing a copy drops what the travel machine kept for it.
#[test]
fn sync_carries_every_registered_store_and_faces_only_when_allowed() {
    let _g = serial();
    for names in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let main = t.path().join("main/Photos");
        write(&main.join(".shotseer/library-id"), b"main-photos");
        let cfg = t.path().join("main.json");
        main_settings(&cfg, Some(main.clone()), None);
        if names {
            let mut ms = Settings::load_from(&cfg);
            ms.people.sync_names = true;
            ms.save_to(&cfg).unwrap();
        }
        let trav = t.path().join("travel/Photos");
        let day = "2026/2026-11-21 Beach";
        let one = trav.join(format!("{day}/IMG1.JPG"));
        write(&one, b"jpeg one, with a face");
        fs::create_dir_all(trav.join(".shotseer")).unwrap();
        let mut v = vec![0f32; shotseer::ml::DIM];
        v[7] = 1.0;
        shotseer::ml::Store::open(&trav).unwrap().put(&one, &v).unwrap();
        let ps = shotseer::people::Store::open(&trav).unwrap();
        let face = shotseer::people::store::NewFace {
            rect: [0.1, 0.1, 0.2, 0.2],
            eye_px: 30.0,
            score: 0.9,
            crop: vec![0xFF, 0xD8, 0xFF, 0xD9],
            vec: v.clone(),
        };
        let ids = ps.put_photo(&one, "test", "test-model", vec![face]).unwrap();
        let person = ps.new_person().unwrap();
        ps.set_persons(&[(ids[0], Some(person))]).unwrap();
        ps.rename(person, Some("Maria")).unwrap();
        drop(ps);
        let mut ts = travel_settings(trav.clone(), None);
        ts.people.sync_names = names;
        let srv = serve(&cfg, sync::IDLE_TIMEOUT);
        let peer = pair(&srv, &mut ts);

        let rep = push(&srv.addr, &peer, &ts).unwrap();
        assert!(rep.complete(), "{:?}", rep.failed);
        let m1 = main.join(day).join("IMG1.JPG");
        assert_eq!(shotseer::ml::Store::open(&main).unwrap().get(&m1), Some(v.clone()), "the AI vector came along");
        let got = if shotseer::people::Store::path(&main).exists() {
            shotseer::people::names_in(&shotseer::people::Store::open(&main).unwrap(), &m1).unwrap()
        } else {
            vec![]
        };
        assert_eq!(got, if names { vec!["Maria".to_string()] } else { vec![] }, "faces travel only with names-sync on");

        // Freed here: nothing is kept for the photo that left.
        sync::free(&srv.addr, &peer, &rep, Keep::Free, 30).unwrap();
        assert!(!one.exists());
        let rel = format!("{day}/IMG1.JPG");
        assert!(!shotseer::ml::Store::open(&trav).unwrap().rels().unwrap().contains(&rel));
        assert!(!shotseer::people::Store::open(&trav).unwrap().rels().unwrap().contains(&rel));
    }
}
