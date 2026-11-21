//! Main library ⇄ travel machine, end to end over a real HTTP server on localhost:
//! pairing (wrong code refused), sending (content dedupe, renamed day folder reused, new day
//! folder keeps the travel name), every byte verified, flags and edits remapped, a second send
//! that sends nothing, and freeing the travel copies.

use siftshot::config::{Keep, Role, Settings};
use siftshot::sync;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn write(p: &Path, bytes: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

#[test]
fn travel_machine_hands_everything_to_the_main_library() {
    let t = tempfile::tempdir().unwrap();
    // Keep the device id (stored beside the settings) out of the real config folder.
    unsafe { std::env::set_var("SIFTSHOT_CONFIG", t.path().join("this-process.json")) };

    // Main library: already has DSC1 (in a day folder renamed after the shoot).
    let main = t.path().join("main");
    let main_cfg = t.path().join("main.json");
    write(&main.join("Photos/2026/2026-11-21 Baptisms/DSC1.ARW"), b"raw one");
    let mut ms = Settings::default();
    ms.photos.dest = Some(main.join("Photos"));
    ms.videos.dest = Some(main.join("Videos"));
    ms.sync.role = Role::Main;
    ms.sync.device_name = "Main".into();
    ms.save_to(&main_cfg).unwrap();

    // Travel machine: DSC1 (same bytes), DSC2 + JPEG twin (a flag and an edit), a clip on a new day.
    let trav = t.path().join("travel");
    let day = "2026/2026-11-21 Malabar Beach";
    write(&trav.join(format!("Photos/{day}/DSC1.ARW")), b"raw one");
    write(&trav.join(format!("Photos/{day}/DSC2.ARW")), b"raw two");
    write(&trav.join(format!("Photos/{day}/DSC2.JPG")), b"jpeg two");
    write(&trav.join("Videos/2026/2026-11-22 Surf/C0001.MP4"), &vec![7u8; 3 << 20]);
    write(&trav.join("Photos/.siftshot/flags.json"), format!(r#"{{"{day}/DSC2.ARW": "pick"}}"#).as_bytes());
    write(&trav.join("Photos/.siftshot/edits.json"), format!(r#"{{"{day}/DSC2.ARW": {{"exposure": 0.5}}}}"#).as_bytes());
    let mut ts = Settings::default();
    ts.photos.dest = Some(trav.join("Photos"));
    ts.videos.dest = Some(trav.join("Videos"));
    ts.sync.device_name = "Travel".into();

    // Serve the main library.
    let port = free_port();
    let pair = Arc::new(Mutex::new(sync::PairWindow::default()));
    let code = pair.lock().unwrap().open();
    let events = Arc::new(Mutex::new(Vec::new()));
    {
        let (pair, events, cfg) = (pair.clone(), events.clone(), main_cfg.clone());
        std::thread::spawn(move || sync::serve_on(port, cfg, pair, Arc::new(move |e| events.lock().unwrap().push(e))));
    }
    let addr = format!("127.0.0.1:{port}");
    for _ in 0..50 {
        if sync::get_hello(&addr).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(sync::get_hello(&addr).unwrap().role, Role::Main);

    // Pairing: a wrong code is refused, the shown code works once.
    assert!(sync::pair_settings(&addr, "000000", &mut ts).is_err());
    let peer = sync::pair_settings(&addr, &code, &mut ts).unwrap();
    assert_eq!((peer.name.as_str(), ts.sync.role), ("Main", Role::Travel));
    assert_eq!(Settings::load_from(&main_cfg).sync.peers.len(), 1, "the main library remembers the travel machine");

    // Send.
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let rep = sync::push(&addr, &peer, &ts, &mut |_, _, _, _, _| {}, &cancel).unwrap();
    assert!(rep.failed.is_empty(), "{:?}", rep.failed);
    assert_eq!(rep.sent.len(), 4);
    assert_eq!(rep.sent.iter().filter(|s| !s.existed).count(), 3, "DSC1 was already there");
    let m = |p: &str| fs::read(main.join(p)).unwrap();
    assert_eq!(m("Photos/2026/2026-11-21 Baptisms/DSC2.ARW"), b"raw two", "an existing (renamed) day folder is reused");
    assert_eq!(m("Photos/2026/2026-11-21 Baptisms/DSC2.JPG"), b"jpeg two");
    assert_eq!(m("Videos/2026/2026-11-22 Surf/C0001.MP4"), vec![7u8; 3 << 20], "a new day keeps the travel folder's name");
    assert!(!main.join("Photos/2026/2026-11-21 Baptisms/DSC1_1.ARW").exists(), "no duplicate of DSC1");
    let flags = fs::read_to_string(main.join("Photos/.siftshot/flags.json")).unwrap();
    let edits = fs::read_to_string(main.join("Photos/.siftshot/edits.json")).unwrap();
    assert!(flags.contains("2026/2026-11-21 Baptisms/DSC2.ARW") && flags.contains("pick"), "{flags}");
    assert!(edits.contains("2026/2026-11-21 Baptisms/DSC2.ARW") && edits.contains("0.5"), "{edits}");

    // Sending again sends nothing.
    let again = sync::push(&addr, &peer, &ts, &mut |_, _, _, _, _| {}, &cancel).unwrap();
    assert_eq!((again.sent.len(), again.bytes_sent), (4, 0));
    assert!(again.sent.iter().all(|s| s.existed));

    // Keep everything: nothing removed. Free: the travel copies go, empty folders too, the ledger stays.
    assert_eq!(sync::free(&ts, &again, Keep::All, 30).unwrap(), (0, 0));
    let (n, bytes) = sync::free(&ts, &again, Keep::Free, 30).unwrap();
    assert_eq!(n, 4);
    assert_eq!(bytes, (7 + 7 + 8 + (3 << 20)) as u64);
    assert!(sync::media_files(&trav.join("Photos")).is_empty() && sync::media_files(&trav.join("Videos")).is_empty());
    assert!(!trav.join("Photos/2026").exists(), "empty day and year folders are removed");
    assert!(trav.join("Photos/.siftshot").exists(), "library state stays");

    let ev = events.lock().unwrap();
    assert!(ev.iter().any(|e| matches!(e, sync::ServerEvent::Paired { .. })));
    assert_eq!(ev.iter().filter(|e| matches!(e, sync::ServerEvent::Received { existed: false, .. })).count(), 3);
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
