//! The phone library end to end over TLS on loopback: a certificate for its name from a test CA
//! the client trusts (standing in for Let's Encrypt), a throwaway library, pairing, browsing,
//! pictures, revoking, and every way out of the library refused.

use super::*;
use crate::testkit::{Exif, photo_in, picture};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

const HOST: &str = "k3j9x2qa.siftshot.example.com";

struct Fixture {
    _dir: tempfile::TempDir,
    config: PathBuf,
    lib: PathBuf,
    addr: SocketAddr,
    ca: String,
    stop: server::Stop,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("Pictures");
    std::fs::create_dir_all(lib.join(".siftshot")).unwrap();
    let day = lib.join("2026").join("2026-11-08 Fiesta");
    photo_in(&day, "DSC00001", &picture(1, 320, 240), &Exif::at("2026:11:08 20:00:00"));
    photo_in(&day, "DSC00002", &picture(2, 320, 240), &Exif::at("2026:11:08 20:00:05"));
    std::fs::write(lib.join(".siftshot").join("flags.json"), br#"{"2026/2026-11-08 Fiesta/DSC00001.ARW":"pick"}"#).unwrap();
    // Not the library's: beside it, and a link from inside to it.
    photo_in(dir.path(), "SECRET", &picture(3, 64, 48), &Exif::at("2026:01:01 00:00:00"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path().join("SECRET.JPG"), day.join("LINK.JPG")).unwrap();
    std::fs::write(day.join("notes.txt"), b"private").unwrap();

    let config = dir.path().join("settings.json");
    let mut s = Settings::default();
    s.photos.dest = Some(lib.clone());
    s.videos.dest = None;
    s.save_to(&config).unwrap();

    let (pem, ca) = acme::tests::test_cert(HOST, 90);
    let certs = Arc::new(server::Certs::default());
    certs.set(server::certified(&pem).unwrap());
    let thumbs = Arc::new(crate::thumbs::Thumbs::open(&dir.path().join("thumbs"), 64 << 20, 16 << 20));
    let t: Arc<api::Thumbnails> = Arc::new(move |p: &Path, w: u32, e: Option<&str>| match e {
        Some(e) => thumbs.get_edited(p, w, e).map(|(b, _, _)| b),
        None => thumbs.get(p, w).map(|(b, _)| b),
    });
    let api = Arc::new(api::Api::new(
        devices::Devices::beside(&config),
        config.clone(),
        "Siftshot on Test".into(),
        vec![HOST.into(), format!("{HOST}:443")],
        t,
        Arc::new(api::NoShell),
    ));
    let l = server::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = l.local_addr().unwrap();
    let stop = server::Stop::default();
    let st = stop.clone();
    let tls = server::tls_config(certs).unwrap();
    std::thread::spawn(move || server::serve(l, tls, api, st));
    Fixture { _dir: dir, config, lib, addr, ca, stop }
}

struct Got {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Got {
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }
    fn header(&self, k: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }
}

/// One request over TLS, trusting only the test CA, with SNI and Host = the library's name.
fn request(f: &Fixture, method: &str, target: &str, token: Option<&str>, body: &str, extra: &[(&str, &str)]) -> Got {
    let mut roots = rustls::RootCertStore::empty();
    for c in rustls::pki_types::CertificateDer::pem_slice_iter(f.ca.as_bytes()) {
        roots.add(c.unwrap()).unwrap();
    }
    use rustls::pki_types::pem::PemObject;
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let conn = rustls::ClientConnection::new(Arc::new(cfg), HOST.try_into().unwrap()).unwrap();
    let mut s = rustls::StreamOwned::new(conn, TcpStream::connect(f.addr).unwrap());
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    for (k, v) in extra {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    let status = line.split(' ').nth(1).unwrap().parse().unwrap();
    let mut headers = vec![];
    loop {
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        let l = l.trim_end().to_string();
        if l.is_empty() {
            break;
        }
        let (k, v) = l.split_once(':').unwrap();
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    let len: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).map(|(_, v)| v.parse().unwrap()).unwrap();
    let mut body = vec![0; len];
    if method != "HEAD" {
        r.read_exact(&mut body).unwrap();
    }
    Got { status, headers, body }
}

fn get(f: &Fixture, target: &str, token: Option<&str>) -> Got {
    request(f, "GET", target, token, "", &[])
}

fn pair(f: &Fixture) -> String {
    let p = devices::Devices::beside(&f.config).open_pairing().unwrap();
    let g = request(f, "POST", "/api/pair", None, &format!(r#"{{"code":"{}","name":"iPhone"}}"#, devices::spaced(&p.code)), &[]);
    assert_eq!(g.status, 200, "{:?}", g.json());
    g.json()["token"].as_str().unwrap().to_string()
}

fn b64(s: &str) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, s.as_bytes())
}

#[test]
fn pairs_lists_and_fetches_pictures_over_tls() {
    let f = fixture();
    // Without a token: nothing.
    for p in ["/api/me", "/api/days", "/api/collections", "/api/search?q=x"] {
        assert_eq!(get(&f, p, None).status, 401, "{p}");
        assert_eq!(get(&f, p, Some("made-up")).status, 401, "{p}");
    }
    let token = pair(&f);
    let me = get(&f, "/api/me", Some(&token));
    assert_eq!(me.status, 200);
    assert_eq!(me.json()["device"]["name"], "iPhone");
    assert_eq!(me.json()["can_write"], false);
    let days = get(&f, "/api/days", Some(&token)).json();
    assert_eq!(days.as_array().unwrap().len(), 1);
    assert_eq!(days[0]["name"], "2026-11-08 Fiesta");
    assert!(!days.to_string().contains(f.lib.to_str().unwrap()), "no path leaves the computer");
    let day = get(&f, &format!("/api/day?id={}", days[0]["id"].as_str().unwrap()), Some(&token)).json();
    let shots = day["shots"].as_array().unwrap();
    assert!(shots.len() >= 2, "{day}");
    let first = shots.iter().find(|s| s["name"] == "DSC00001").unwrap();
    assert_eq!(first["flag"], "pick");
    // Pictures by their signed addresses, no token needed (an <img> can't send one).
    let thumb = get(&f, first["thumb"].as_str().unwrap(), None);
    assert_eq!(thumb.status, 200);
    assert_eq!(&thumb.body[..2], &[0xFF, 0xD8]);
    assert_eq!(thumb.header("content-type"), Some("image/jpeg"));
    let share = get(&f, &format!("{}&size=2048&wm=0", first["share"].as_str().unwrap()), None);
    assert_eq!(share.status, 200, "{}", String::from_utf8_lossy(&share.body));
    assert_eq!(&share.body[..2], &[0xFF, 0xD8]);
    assert!(share.header("content-disposition").unwrap().contains("DSC00001.jpg"));
    // A signature for another photo doesn't open this one.
    let other = shots.iter().find(|s| s["name"] == "DSC00002").unwrap();
    let forged = first["thumb"].as_str().unwrap().replace(first["id"].as_str().unwrap(), other["id"].as_str().unwrap());
    assert_eq!(get(&f, &forged, None).status, 403);
    // Every answer: HSTS, no CORS.
    assert!(me.header("strict-transport-security").is_some());
    assert!(me.headers.iter().all(|(k, _)| !k.to_ascii_lowercase().starts_with("access-control")));
}

#[test]
fn revoking_stops_the_token_and_its_pictures() {
    let f = fixture();
    let token = pair(&f);
    let days = get(&f, "/api/days", Some(&token)).json();
    let day = get(&f, &format!("/api/day?id={}", days[0]["id"].as_str().unwrap()), Some(&token)).json();
    let thumb = day["shots"][0]["thumb"].as_str().unwrap().to_string();
    assert_eq!(get(&f, &thumb, None).status, 200);
    let devs = devices::Devices::beside(&f.config);
    devs.revoke(None).unwrap();
    assert_eq!(get(&f, "/api/me", Some(&token)).status, 401);
    assert_eq!(get(&f, &thumb, None).status, 403);
}

#[test]
fn pairing_is_one_time_and_rate_limited() {
    let f = fixture();
    // No window open.
    assert_eq!(request(&f, "POST", "/api/pair", None, r#"{"code":"AAAAAAAAAA"}"#, &[]).status, 410);
    let _ = pair(&f);
    let mut limited = false;
    for _ in 0..15 {
        let s = request(&f, "POST", "/api/pair", None, r#"{"code":"AAAAAAAAAA"}"#, &[]).status;
        assert_ne!(s, 200);
        limited |= s == 429;
    }
    assert!(limited, "too many tries from one address are refused");
}

#[test]
fn nothing_outside_the_library_is_served() {
    let f = fixture();
    let token = pair(&f);
    let bad = [
        format!("p.{}", b64("../SECRET.JPG")),
        format!("p.{}", b64("2026/../../SECRET.JPG")),
        format!("p.{}", b64("/etc/passwd")),
        format!("p.{}", b64(".siftshot/flags.json")),
        format!("p.{}", b64("2026/2026-11-08 Fiesta/notes.txt")),
        format!("p.{}", b64("2026/2026-11-08 Fiesta/LINK.JPG")),
        format!("v.{}", b64("2026/2026-11-08 Fiesta/DSC00001.JPG")),
        "p.%2e%2e".into(),
        "x".into(),
    ];
    for id in &bad {
        let g = get(&f, &format!("/api/photo?id={id}"), Some(&token));
        assert_eq!(g.status, 404, "{id}: {}", String::from_utf8_lossy(&g.body));
    }
    assert_eq!(get(&f, &format!("/api/day?id=p.{}", b64("..")), Some(&token)).status, 404);
    assert_eq!(get(&f, &format!("/api/day?id=p.{}", b64(".siftshot")), Some(&token)).status, 404);
    // A good id with a made-up signature.
    let good = format!("p.{}", b64("2026/2026-11-08 Fiesta/DSC00001.JPG"));
    assert_eq!(get(&f, &format!("/m/t/{good}?w=400&d=x&x=99999999999&s=00"), None).status, 403);
    // The web app's files: only what the shell has; no listing, no files from disk.
    assert_eq!(get(&f, "/assets/", None).status, 404);
    assert_eq!(get(&f, "/../settings.json", None).status, 404);
    let page = get(&f, "/pair", None);
    assert_eq!(page.status, 200);
    assert!(page.header("content-security-policy").unwrap().contains("frame-ancestors 'none'"));
}

#[test]
fn read_only_and_same_origin() {
    let f = fixture();
    let token = pair(&f);
    assert_eq!(request(&f, "POST", "/api/mark", Some(&token), "{}", &[]).status, 403);
    assert_eq!(request(&f, "DELETE", "/api/days", Some(&token), "", &[]).status, 403);
    assert_eq!(request(&f, "GET", "/api/me", Some(&token), "", &[("Origin", "https://evil.example")]).status, 403);
    assert_eq!(request(&f, "GET", "/api/me", Some(&token), "", &[("Origin", &format!("https://{HOST}"))]).status, 200);
    assert_eq!(request(&f, "OPTIONS", "/api/me", None, "", &[]).status, 401);
}

#[test]
fn names_and_addresses() {
    let id = new_install_id();
    assert_eq!(id.len(), 8);
    assert!(valid_label(&id));
    assert_eq!(host_name("k3j9x2qa"), format!("k3j9x2qa.siftshot.{ZONE}"));
    assert_eq!(origin(HOST, 443), format!("https://{HOST}"));
    let u = pair_url(HOST, 47822, "7KQ2MX9D4R");
    assert_eq!(u, format!("https://{HOST}:47822/pair#code=7KQ2MX9D4R"));
    assert!(qr_svg(&u).unwrap().starts_with("<?xml"));
    assert!(!qr_text(&u).unwrap().is_empty());
}

#[test]
fn install_id_is_made_once_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("settings.json");
    let a = install_id(&config).unwrap();
    assert_eq!(install_id(&config).unwrap(), a);
    assert_eq!(Settings::load_from(&config).mobile.install_id, a);
    assert!(!Settings::default().mobile.on, "off by default");
}
