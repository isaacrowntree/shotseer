//! The phone receiver driven over loopback by a fake phone that sends exactly what Shutterdrop's
//! iOS and Android apps send (`UploadQueue.swift`, `UploadQueue.kt`, the pairing screens). Loopback
//! only and no Bonjour: nothing here can make macOS ask about the local network.

use super::*;
use std::sync::Mutex;
use std::sync::mpsc;

/// A receiver on a loopback port with its own staging folder and store.
struct Rig {
    dir: tempfile::TempDir,
    staging: PathBuf,
    port: u16,
    control: PhoneControl,
    uploads: mpsc::Receiver<PathBuf>,
    events: Arc<Mutex<Vec<PhoneEvent>>>,
    thread: Option<std::thread::JoinHandle<Result<()>>>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.control.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn rig_with(stall: Duration) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("Photos/.shotseer/tether");
    let phones = Phones::beside(&dir.path().join("settings.json"));
    let control = PhoneControl::new(phones, "Shotseer on Test Mac");
    let listener = bind(SocketAddr::from(([127, 0, 0, 1], 0))).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, uploads) = mpsc::channel();
    let events = Arc::new(Mutex::new(vec![]));
    let (c, st, ev) = (control.clone(), staging.clone(), events.clone());
    let tx = Mutex::new(tx);
    let thread = std::thread::spawn(move || {
        serve_bound(
            listener,
            &c,
            &st,
            stall,
            move |p| {
                let _ = tx.lock().unwrap().send(p);
            },
            move |e| ev.lock().unwrap().push(e),
        )
    });
    Rig { dir, staging, port, control, uploads, events, thread: Some(thread) }
}

fn rig() -> Rig {
    rig_with(Duration::from_secs(10))
}

/// An answer: status and JSON body.
#[derive(Debug)]
struct Answer {
    status: u16,
    json: serde_json::Value,
}

fn read_answer(s: &mut TcpStream) -> Answer {
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let text = String::from_utf8_lossy(&raw).into_owned();
    // Skip any interim `100 Continue`.
    let mut rest = text.as_str();
    while let Some(after) = rest.strip_prefix("HTTP/1.1 100 Continue\r\n\r\n") {
        rest = after;
    }
    let status = rest.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or_else(|| panic!("no answer: {text:?}"));
    let body = rest.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
    Answer { status, json: serde_json::from_str(body).unwrap_or(serde_json::Value::Null) }
}

/// A fake phone.
struct Phone {
    port: u16,
}

impl Phone {
    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s
    }
    fn raw(&self, req: &[u8]) -> Answer {
        let mut s = self.connect();
        s.write_all(req).unwrap();
        read_answer(&mut s)
    }
    fn health(&self, token: Option<&str>) -> Answer {
        let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
        self.raw(format!("GET /health HTTP/1.1\r\nHost: x\r\n{auth}\r\n").as_bytes())
    }
    /// The Android app's pairing request.
    fn pair(&self, code: &str, name: &str) -> Answer {
        let body = serde_json::json!({ "code": code, "peerName": name }).to_string();
        self.raw(
            format!(
                "POST /pair HTTP/1.1\r\nHost: x\r\nContent-Type: application/json; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
    }
    /// The iOS app's upload body: one `photo` part with a file name and type.
    fn body(boundary: &str, filename: &str, photo: &[u8]) -> Vec<u8> {
        let mut b = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"photo\"; filename=\"{filename}\"\r\nContent-Type: image/heic\r\n\r\n"
        )
        .into_bytes();
        b.extend_from_slice(photo);
        b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        b
    }
    fn submit_head(token: Option<&str>, boundary: &str, len: usize, extra: &str) -> String {
        let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
        format!(
            "POST /submit HTTP/1.1\r\nHost: x\r\n{auth}Content-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {len}\r\n{extra}\r\n"
        )
    }
    fn submit(&self, token: Option<&str>, filename: &str, photo: &[u8]) -> Answer {
        let boundary = "----Shutterdrop-6F1A2B3C";
        let body = Phone::body(boundary, filename, photo);
        let mut req = Phone::submit_head(token, boundary, body.len(), "").into_bytes();
        req.extend(body);
        self.raw(&req)
    }
}

/// A JPEG whose bytes include every awkward thing: lone LF, CR LF, and text that looks like the
/// boundary (the reference receiver turns each lone LF into CR LF, and naive splitters cut at the
/// boundary text).
fn awkward_jpeg() -> Vec<u8> {
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x0A, b'\n', b'x', b'\r', b'\n', b'\r'];
    // The boundary mid-line, and a line that starts like the delimiter but stops one byte short.
    b.extend_from_slice(b"x------Shutterdrop-6F1A2B3C mid-line\r\n------Shutterdrop-6F1A2B3\r\n--");
    b.extend((0..200_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8));
    b.extend_from_slice(&[b'\r', 0xFF, 0xD9]);
    b
}

fn paired(r: &Rig, name: &str) -> String {
    let code = r.control.phones().open_pairing().unwrap().code;
    let a = Phone { port: r.port }.pair(&code, name);
    assert_eq!(a.status, 200, "{a:?}");
    a.json["secret"].as_str().unwrap().to_string()
}

fn staged(r: &Rig) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(&r.staging)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn health_answers_anyone_and_names_a_paired_phone() {
    let r = rig();
    let phone = Phone { port: r.port };
    let a = phone.health(None);
    assert_eq!((a.status, a.json.clone()), (200, serde_json::json!({ "ok": true })));
    let token = paired(&r, "Anna's iPhone");
    let a = phone.health(Some(&token));
    assert_eq!(a.json, serde_json::json!({ "ok": true, "peer": "Anna's iPhone", "paired": true }));
    // A wrong token is just anyone.
    assert_eq!(phone.health(Some("nope")).json, serde_json::json!({ "ok": true }));
    // The apps ping without their token: from where the phone paired, that's the phone.
    phone.health(None);
    let seen = r.events.lock().unwrap().iter().filter(|e| matches!(e, PhoneEvent::Seen { phone, .. } if phone == "Anna's iPhone")).count();
    assert!(seen >= 2, "{:?}", r.events.lock().unwrap());
    // Other paths and methods.
    assert_eq!(phone.raw(b"GET /nothing HTTP/1.1\r\n\r\n").status, 404);
    assert_eq!(phone.raw(b"DELETE /health HTTP/1.1\r\n\r\n").status, 405);
    assert_eq!(phone.raw(b"GET /health/../submit HTTP/1.1\r\n\r\n").status, 404);
}

#[test]
fn pairing_needs_an_open_window_and_gives_each_phone_its_own_token() {
    let r = rig();
    let phone = Phone { port: r.port };
    // No window open: refused, as the reference receiver words it.
    let a = phone.pair("123456", "Pixel");
    assert_eq!((a.status, a.json["error"].as_str()), (403, Some("pairing not open on receiver")));

    let code = r.control.phones().open_pairing().unwrap().code;
    assert_eq!(code.len(), 6);
    assert!(code.bytes().all(|b| b.is_ascii_digit()));
    let a = phone.pair(&code, "Google Pixel 9");
    assert_eq!(a.status, 200, "{a:?}");
    assert_eq!(a.json["peer"], "Shotseer on Test Mac");
    let one = a.json["secret"].as_str().unwrap().to_string();
    assert!(base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &one).is_ok_and(|b| b.len() == 32));
    // The code worked once: the window is closed.
    assert_eq!(phone.pair(&code, "Thief").status, 403);
    assert!(r.control.phones().pairing().is_none());

    let two = paired(&r, "Anna's iPhone");
    assert_ne!(one, two, "each phone gets its own token");
    let list = r.control.phones().list();
    assert_eq!(list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Google Pixel 9", "Anna's iPhone"]);
    assert_eq!(list[0].address.as_deref(), Some("127.0.0.1"));
    // Only hashes are stored.
    let file = std::fs::read_to_string(r.control.phones().path()).unwrap();
    assert!(!file.contains(&one) && !file.contains(&two), "{file}");
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(r.control.phones().path()).unwrap().permissions()) & 0o777,
        0o600
    );

    // Forgetting one leaves the other working.
    let jpeg = awkward_jpeg();
    assert_eq!(phone.submit(Some(&one), "capture.jpg", &jpeg).status, 200);
    let gone = r.control.phones().forget(Some("Google Pixel 9")).unwrap();
    assert_eq!(gone.len(), 1);
    assert_eq!(phone.submit(Some(&one), "capture.jpg", &jpeg).status, 401, "a forgotten phone is refused");
    assert_eq!(phone.submit(Some(&two), "x.heic", &jpeg).status, 200);
}

#[test]
fn wrong_codes_burn_the_code() {
    let r = rig();
    let phone = Phone { port: r.port };
    let code = r.control.phones().open_pairing().unwrap().code;
    let wrong = if code == "000000" { "111111" } else { "000000" };
    for i in 1..PAIR_TRIES {
        let a = phone.pair(wrong, "Guesser");
        assert_eq!((a.status, a.json["error"].as_str()), (403, Some("wrong code")));
        assert_eq!(r.control.phones().pairing().unwrap().wrong, i);
    }
    let a = phone.pair(wrong, "Guesser");
    assert_eq!(a.status, 403);
    assert!(a.json["error"].as_str().unwrap().contains("start pairing again"), "{a:?}");
    // Burned: even the right code no longer pairs.
    assert_eq!(phone.pair(&code, "Owner").status, 403);
    assert!(r.control.phones().list().is_empty());
    let ev = r.events.lock().unwrap().clone();
    assert!(ev.contains(&PhoneEvent::WrongCode { ip: "127.0.0.1".parse().unwrap(), left: 1 }), "{ev:?}");
    assert!(ev.contains(&PhoneEvent::CodeBurned { ip: "127.0.0.1".parse().unwrap() }), "{ev:?}");
    // A new window, a new code: pairing works again.
    paired(&r, "Owner");
}

#[test]
fn a_window_times_out() {
    let r = rig();
    let phones = r.control.phones();
    let code = phones.open_pairing().unwrap().code;
    phones.update(|s| s.pairing.as_mut().unwrap().until_ms = now_ms() - 1.0).unwrap();
    assert!(phones.pairing().is_none());
    assert_eq!(Phone { port: r.port }.pair(&code, "Late").status, 403);
}

#[test]
fn an_upload_lands_in_staging_whole_and_reaches_the_importer() {
    let r = rig();
    let phone = Phone { port: r.port };
    let token = paired(&r, "Anna's iPhone");
    let jpeg = awkward_jpeg();
    let a = phone.submit(Some(&token), "1764380000000-ABCDEF12.heic", &jpeg);
    assert_eq!(a.status, 200, "{a:?}");
    assert_eq!(a.json["accepted"], true);
    let path = r.uploads.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(path.parent().unwrap(), r.staging);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("IMG_") && name.ends_with(".jpg"), "named by arrival and sniffed type: {name}");
    assert_eq!(a.json["jobId"].as_str(), path.file_stem().and_then(|s| s.to_str()));
    assert_eq!(std::fs::read(&path).unwrap(), jpeg, "byte for byte");
    // No partial file is left.
    assert_eq!(staged(&r), std::slice::from_ref(&name));
    let phones = r.control.phones().list();
    assert!(phones[0].last_ms.is_some(), "the last arrival is recorded");

    // HEIC and PNG keep their type; anything else is refused and leaves nothing.
    let heic = [&[0, 0, 0, 0x18][..], b"ftypheic", &[0; 64]].concat();
    assert_eq!(phone.submit(Some(&token), "a.heic", &heic).status, 200);
    let p = r.uploads.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(p.extension().unwrap(), "heic");
    let png = [&b"\x89PNG\r\n\x1a\n"[..], &[7; 64]].concat();
    assert_eq!(phone.submit(Some(&token), "a.png", &png).status, 200);
    assert_eq!(r.uploads.recv_timeout(Duration::from_secs(5)).unwrap().extension().unwrap(), "png");
    let a = phone.submit(Some(&token), "evil.sh", b"#!/bin/sh\nrm -rf /\n");
    assert_eq!(a.status, 415, "{a:?}");
    assert_eq!(staged(&r).len(), 3, "{:?}", staged(&r));
}

/// The Android app's exact bytes (`capture.jpg`, `Connection: close`), a request with
/// `Expect: 100-continue` (curl), and a lenient client's lone-LF line ends.
#[test]
fn every_client_shape_is_understood() {
    let r = rig();
    let phone = Phone { port: r.port };
    let token = paired(&r, "Pixel");
    let jpeg = awkward_jpeg();

    // Android: two shots both called capture.jpg get their own names.
    for _ in 0..2 {
        let boundary = "----Shutterdrop-0b5c1e6a-1f7e-4a7e-9a55-2f1d9e7c3b10";
        let mut body = format!("--{boundary}\r\n").into_bytes();
        body.extend(b"Content-Disposition: form-data; name=\"photo\"; filename=\"capture.jpg\"\r\n");
        body.extend(b"Content-Type: image/jpeg\r\n\r\n");
        body.extend(&jpeg);
        body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut req =
            Phone::submit_head(Some(&token), boundary, body.len(), "Connection: close\r\nUser-Agent: Dalvik/2.1.0\r\n").into_bytes();
        req.extend(body);
        assert_eq!(phone.raw(&req).status, 200);
    }
    let a = r.uploads.recv_timeout(Duration::from_secs(5)).unwrap();
    let b = r.uploads.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(a, b);
    assert_eq!(std::fs::read(&b).unwrap(), jpeg);

    // Expect: 100-continue: the body follows the interim answer.
    let boundary = "xyz";
    let body = Phone::body(boundary, "c.jpg", &jpeg);
    let mut s = phone.connect();
    s.write_all(Phone::submit_head(Some(&token), boundary, body.len(), "Expect: 100-continue\r\n").as_bytes()).unwrap();
    let mut interim = [0u8; 25];
    s.read_exact(&mut interim).unwrap();
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    s.write_all(&body).unwrap();
    assert_eq!(read_answer(&mut s).status, 200);
    assert_eq!(std::fs::read(r.uploads.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap(), jpeg);

    // Lone LF line ends, a field before the photo, and parameters in another order.
    let lf = [
        &b"preamble\n--b\nContent-Disposition: form-data; name=\"meta\"\n\n{\"k\":1}\n--b\n"[..],
        b"Content-Disposition: form-data; filename=\"name=photo\"; name=\"photo\"\n\n",
        &jpeg,
        b"\n--b--\n",
    ]
    .concat();
    let mut req = Phone::submit_head(Some(&token), "\"b\"", lf.len(), "").into_bytes();
    req.extend(&lf);
    assert_eq!(phone.raw(&req).status, 200);
    assert_eq!(std::fs::read(r.uploads.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap(), jpeg);
}

#[test]
fn an_unpaired_upload_is_refused_and_nothing_is_kept() {
    let r = rig();
    let phone = Phone { port: r.port };
    let _ = paired(&r, "Anna's iPhone");
    let jpeg = awkward_jpeg();
    for token in [None, Some("bm90LXRoZS10b2tlbg=="), Some("")] {
        let a = phone.submit(token, "x.jpg", &jpeg);
        assert_eq!((a.status, a.json["error"].as_str()), (401, Some("unauthorized")), "{token:?}");
    }
    // Another scheme with the right token isn't Bearer.
    assert!(r.uploads.try_recv().is_err());
    assert!(staged(&r).is_empty(), "{:?}", staged(&r));
    assert!(r.events.lock().unwrap().iter().any(|e| matches!(e, PhoneEvent::Unpaired { .. })));
    // An unpaired phone waiting for 100 Continue is answered at once, before it sends anything.
    let mut s = phone.connect();
    s.write_all(Phone::submit_head(None, "b", 5_000_000, "Expect: 100-continue\r\n").as_bytes()).unwrap();
    assert_eq!(read_answer(&mut s).status, 401);
}

#[test]
fn client_file_names_never_reach_the_disk() {
    let r = rig();
    let phone = Phone { port: r.port };
    let token = paired(&r, "Pixel");
    let jpeg = awkward_jpeg();
    let outside = r.dir.path().join("evil.jpg");
    for name in ["../../evil.jpg", "../../../../../../tmp/evil.jpg", "..\\..\\evil.jpg", "/etc/passwd", ".hidden.jpg", "C:evil.jpg"] {
        assert_eq!(phone.submit(Some(&token), name, &jpeg).status, 200, "{name}");
        let p = r.uploads.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(p.parent().unwrap(), r.staging, "{name}");
        assert!(p.file_name().unwrap().to_string_lossy().starts_with("IMG_"), "{name}");
    }
    assert!(!outside.exists());
    assert!(staged(&r).iter().all(|n| n.starts_with("IMG_")), "{:?}", staged(&r));
}

#[test]
fn limits_on_size_shape_and_headers() {
    let r = rig();
    let phone = Phone { port: r.port };
    let token = paired(&r, "Pixel");
    // Too large: refused from the header alone (the phone isn't made to send 100 MB first).
    let mut s = phone.connect();
    s.write_all(Phone::submit_head(Some(&token), "b", (MAX_BODY + 1) as usize, "").as_bytes()).unwrap();
    assert_eq!(read_answer(&mut s).status, 413);
    // Chunked bodies and missing lengths.
    let a = phone.raw(format!("POST /submit HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Type: multipart/form-data; boundary=b\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n").as_bytes());
    assert_eq!(a.status, 411);
    let a = phone.raw(
        format!("POST /submit HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Type: multipart/form-data; boundary=b\r\n\r\n")
            .as_bytes(),
    );
    assert_eq!(a.status, 411);
    // Not multipart, no boundary, no photo part, an empty photo.
    let a = phone.raw(
        &[
            format!("POST /submit HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Type: image/jpeg\r\nContent-Length: 2\r\n\r\n")
                .as_bytes(),
            &[0xFF, 0xD8],
        ]
        .concat(),
    );
    assert_eq!(a.status, 400);
    let a = phone.raw(
        format!("POST /submit HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Type: multipart/form-data\r\nContent-Length: 0\r\n\r\n")
            .as_bytes(),
    );
    assert_eq!(a.status, 400);
    let other = b"--b\r\nContent-Disposition: form-data; name=\"other\"\r\n\r\ndata\r\n--b--\r\n";
    let mut req = Phone::submit_head(Some(&token), "b", other.len(), "").into_bytes();
    req.extend(other);
    assert_eq!(phone.raw(&req).json["error"], "missing photo part");
    let empty = Phone::body("b", "x.jpg", b"");
    let mut req = Phone::submit_head(Some(&token), "b", empty.len(), "").into_bytes();
    req.extend(&empty);
    assert_eq!(phone.raw(&req).json["error"], "empty photo part");
    // Headers beyond 32 KB; a pairing body over 1 KB.
    let big = format!("GET /health HTTP/1.1\r\nX-Big: {}\r\n\r\n", "a".repeat(40 << 10));
    assert_eq!(phone.raw(big.as_bytes()).status, 431);
    let pair = format!("POST /pair HTTP/1.1\r\nContent-Length: 2000\r\n\r\n{}", " ".repeat(2000));
    assert_eq!(phone.raw(pair.as_bytes()).status, 400);
    assert!(staged(&r).is_empty(), "{:?}", staged(&r));
}

/// A phone that walks out of Wi-Fi range mid-shot just goes quiet: the upload fails after the stall
/// limit, nothing half-sent is kept, and the tether bar hears it was out of reach.
#[test]
fn a_stalled_upload_is_dropped() {
    let r = rig_with(Duration::from_millis(400));
    let phone = Phone { port: r.port };
    let token = paired(&r, "Pixel");
    let jpeg = awkward_jpeg();
    let body = Phone::body("b", "x.jpg", &jpeg);
    let mut s = phone.connect();
    s.write_all(Phone::submit_head(Some(&token), "b", body.len(), "").as_bytes()).unwrap();
    s.write_all(&body[..body.len() / 2]).unwrap();
    let t0 = std::time::Instant::now();
    let a = read_answer(&mut s);
    assert_eq!(a.status, 408, "{a:?}");
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert!(staged(&r).is_empty(), "{:?}", staged(&r));
    assert!(r.uploads.try_recv().is_err());
    assert!(r.events.lock().unwrap().iter().any(|e| matches!(e, PhoneEvent::Stalled { .. })), "{:?}", r.events.lock().unwrap());
    // A phone that hangs up mid-shot: the same.
    let mut s = phone.connect();
    s.write_all(Phone::submit_head(Some(&token), "b", body.len(), "").as_bytes()).unwrap();
    s.write_all(&body[..1000]).unwrap();
    drop(s);
    std::thread::sleep(Duration::from_millis(300));
    assert!(staged(&r).is_empty(), "{:?}", staged(&r));
    // A connection that says nothing is closed too, and the receiver carries on.
    assert_eq!(read_answer(&mut phone.connect()).status, 408);
    assert_eq!(phone.submit(Some(&token), "x.jpg", &jpeg).status, 200);
}

#[test]
fn paused_turns_shots_away_and_stop_frees_the_port() {
    let mut r = rig();
    let phone = Phone { port: r.port };
    let token = paired(&r, "Pixel");
    r.control.set_on(false);
    let a = phone.submit(Some(&token), "x.jpg", &awkward_jpeg());
    assert_eq!(a.status, 503, "the phone keeps the shot in its outbox");
    assert!(staged(&r).is_empty());
    r.control.set_on(true);
    assert_eq!(phone.submit(Some(&token), "x.jpg", &awkward_jpeg()).status, 200);
    r.control.stop();
    r.thread.take().unwrap().join().unwrap().unwrap();
    let again = bind(SocketAddr::from(([127, 0, 0, 1], r.port)));
    assert!(again.is_ok(), "the port is free once serving stopped");
}

/// Shots from a phone are filed like any tethered shot: into today's day folder by the importer.
#[test]
fn a_phone_shot_is_filed_into_the_library() {
    let r = rig();
    let lib = r.dir.path().join("Photos");
    std::fs::create_dir_all(&lib).unwrap();
    let mut s = Settings::default();
    s.photos.dest = Some(lib.clone());
    s.photos.layout = "{year}/{date}".into();
    s.videos.enabled = false;
    let config = r.dir.path().join("settings.json");
    s.save_to(&config).unwrap();
    assert_eq!(super::super::staging_dir(&s).unwrap(), r.staging);
    let (tx, batches) = mpsc::channel();
    let importer = super::super::Importer::start(r.staging.clone(), config, move |b| {
        let _ = tx.send(b);
    });
    let token = paired(&r, "Pixel");
    let jpeg = crate::testkit::jpeg_bytes("2026:11:29 10:00:00", b"phone shot");
    assert_eq!(Phone { port: r.port }.submit(Some(&token), "capture.jpg", &jpeg).status, 200);
    importer.uploaded(r.uploads.recv_timeout(Duration::from_secs(5)).unwrap());
    let b = batches.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!((b.imported, b.days.clone(), b.errors.clone()), (1, vec!["2026/2026-11-29".to_string()], vec![]));
    let filed = PathBuf::from(&b.paths[0]);
    assert!(filed.starts_with(lib.join("2026/2026-11-29")), "{}", filed.display());
    assert_eq!(std::fs::read(filed).unwrap(), jpeg);
}

#[test]
fn helpers() {
    assert_eq!(boundary_of("multipart/form-data; boundary=\"abc123\""), Some("abc123".into()));
    assert_eq!(boundary_of("multipart/form-data; charset=utf-8; boundary=abc123"), Some("abc123".into()));
    assert_eq!(boundary_of("multipart/form-data"), None);
    assert_eq!(disposition_name(" form-data; filename=\"name=x\"; name=\"photo\""), Some("photo".into()));
    assert_eq!(sniff(b"random garbage"), None);
    assert_eq!(sniff(&[0xFF, 0xD8, 0xFF]), Some("jpg"));
    assert_eq!(sniff(b"\0\0\0\x18ftypmif1\0\0\0\0"), Some("heic"));
    assert_eq!(instance_name("Studio Mac"), "Shotseer on Studio Mac");
    assert_eq!(instance_name("a.b\nc"), "Shotseer on a-b-c");
    assert!(instance_name(&"🎯".repeat(30)).len() <= 63);
    assert_eq!(clean_name("  "), "phone");
    assert_eq!(clean_name("Anna\u{0}'s iPhone"), "Anna's iPhone");
    assert_eq!(spaced("482917"), "482 917");
    assert!(network_allowed(false, false));
    assert!(!network_allowed(true, false), "never under test");
    assert!(network_allowed(true, true));
}
