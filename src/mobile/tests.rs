//! The phone library end to end over TLS on loopback: a certificate for its name from a test CA
//! the client trusts (standing in for Let's Encrypt), a throwaway library, pairing, browsing,
//! pictures, revoking, and every way out of the library refused.

use super::*;
use crate::testkit::{Exif, photo_in, picture};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

const HOST: &str = "k3j9x2qa.shotseer.example.com";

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
    std::fs::create_dir_all(lib.join(".shotseer")).unwrap();
    let day = lib.join("2026").join("2026-11-08 Fiesta");
    photo_in(&day, "DSC00001", &picture(1, 320, 240), &Exif::at("2026:11:08 20:00:00"));
    photo_in(&day, "DSC00002", &picture(2, 320, 240), &Exif::at("2026:11:08 20:00:05"));
    std::fs::write(lib.join(".shotseer").join("flags.json"), br#"{"2026/2026-11-08 Fiesta/DSC00001.ARW":"pick"}"#).unwrap();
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
    let api = Arc::new(
        api::Api::new(
            devices::Devices::beside(&config),
            config.clone(),
            "Shotseer on Test".into(),
            vec![HOST.into(), format!("{HOST}:443")],
            t,
            Arc::new(api::NoShell),
        )
        .with_catalogs(dir.path().join("catalogs")),
    );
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
        format!("p.{}", b64(".shotseer/flags.json")),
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
    assert_eq!(get(&f, &format!("/api/day?id=p.{}", b64(".shotseer")), Some(&token)).status, 404);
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
fn the_timeline_pages_every_shot_newest_first_and_picks_are_filtered_here() {
    let f = fixture();
    let token = pair(&f);
    for p in ["/api/timeline", "/api/timeline/days"] {
        assert_eq!(get(&f, p, None).status, 401, "{p}");
    }
    // The layout: each day and its count, all shots or picks only, counted by the computer.
    let all = get(&f, "/api/timeline/days", Some(&token)).json();
    assert_eq!(all["days"], serde_json::json!([["2026-11-08", 2]]), "{all}");
    assert_eq!(all["total"], 2);
    let picks = get(&f, "/api/timeline/days?picks=1", Some(&token)).json();
    assert_eq!(picks["days"], serde_json::json!([["2026-11-08", 1]]));
    assert_ne!(all["version"], serde_json::Value::Null);
    // Pages: newest first, a cursor to continue, none after the last.
    let p1 = get(&f, "/api/timeline?limit=1", Some(&token)).json();
    assert_eq!(p1["shots"][0]["name"], "DSC00002", "{p1}");
    let next = p1["next"].as_str().unwrap().to_string();
    let p2 = get(&f, &format!("/api/timeline?limit=1&after={next}"), Some(&token)).json();
    assert_eq!(p2["shots"][0]["name"], "DSC00001");
    assert_eq!(p2["next"], serde_json::Value::Null);
    assert!(!p1.to_string().contains(f.lib.to_str().unwrap()), "no path leaves the computer");
    // Picks only: the server's filter, the pick's thumbnail by its signed address.
    let pk = get(&f, "/api/timeline?picks=1", Some(&token)).json();
    let shots = pk["shots"].as_array().unwrap();
    assert_eq!(shots.len(), 1);
    assert_eq!((shots[0]["name"].as_str(), shots[0]["flag"].as_str()), (Some("DSC00001"), Some("pick")));
    let thumb = get(&f, shots[0]["thumb"].as_str().unwrap(), None);
    assert_eq!(thumb.status, 200);
    assert_eq!(thumb.header("cache-control"), Some("private, max-age=86400"));
    // A day with nothing on it starts at the next older one; before everything, nothing.
    assert_eq!(get(&f, "/api/timeline?at=2026-12-01", Some(&token)).json()["shots"].as_array().unwrap().len(), 2);
    assert!(get(&f, "/api/timeline?at=2026-11-07", Some(&token)).json()["shots"].as_array().unwrap().is_empty());
    // The other views take the same filter.
    let days = get(&f, "/api/days?picks=1", Some(&token)).json();
    assert_eq!(days[0]["shots"], 1, "{days}");
    let day = get(&f, &format!("/api/day?picks=1&id={}", days[0]["id"].as_str().unwrap()), Some(&token)).json();
    assert_eq!(day["shots"].as_array().unwrap().len(), 1);
    // A pick taken back on the computer leaves the picks at once (the flags file is watched).
    std::fs::write(f.lib.join(".shotseer").join("flags.json"), b"{}").unwrap();
    let t = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options().write(true).open(f.lib.join(".shotseer").join("flags.json")).unwrap().set_modified(t).unwrap();
    let none = get(&f, "/api/timeline/days?picks=1", Some(&token)).json();
    assert_eq!(none["days"], serde_json::json!([]));
    assert_ne!(none["version"], picks["version"]);
    assert!(get(&f, "/api/days?picks=1", Some(&token)).json().as_array().unwrap().is_empty());
    // The API is never kept by any cache; every answer carries the security headers.
    let api = get(&f, "/api/timeline", Some(&token));
    assert_eq!(api.header("cache-control"), Some("no-store"));
    for g in [&api, &thumb] {
        assert_eq!(g.header("cross-origin-opener-policy"), Some("same-origin"));
        assert!(g.header("permissions-policy").unwrap().contains("camera=()"));
        assert_eq!(g.header("x-content-type-options"), Some("nosniff"));
    }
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
    assert_eq!(host_name("k3j9x2qa"), format!("k3j9x2qa.shotseer.{ZONE}"));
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

// ======================= tunnel mode (ADR 0025 addendum) =======================

const TUNNEL_HOST: &str = "shotseer-k3j9x2qa.example.com";

/// The library behind a tunnel: the same API on a plain-HTTP loopback listener, answering only to
/// the tunnel's name, as cloudflared reaches it. Beside it, the LAN listener of [`fixture`] for the
/// same settings and devices.
struct TunnelFixture {
    lan: Fixture,
    addr: SocketAddr,
    stop: server::Stop,
}

impl Drop for TunnelFixture {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

fn tunnel_fixture() -> TunnelFixture {
    let lan = fixture();
    let thumbs = Arc::new(crate::thumbs::Thumbs::open(&lan.config.with_file_name("thumbs-t"), 64 << 20, 16 << 20));
    let t: Arc<api::Thumbnails> = Arc::new(move |p: &Path, w: u32, _: Option<&str>| thumbs.get(p, w).map(|(b, _)| b));
    let api = Arc::new(
        api::Api::new(
            devices::Devices::beside(&lan.config),
            lan.config.clone(),
            "Shotseer on Test".into(),
            vec![TUNNEL_HOST.into()],
            t,
            Arc::new(api::NoShell),
        )
        .behind_tunnel(),
    );
    let l = server::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = l.local_addr().unwrap();
    let stop = server::Stop::default();
    let st = stop.clone();
    std::thread::spawn(move || server::serve_plain(l, api, st));
    TunnelFixture { lan, addr, stop }
}

/// One request as cloudflared forwards it: plain HTTP on loopback, `Host` the tunnel's name (or
/// `host`), Cloudflare's headers for the phone's address.
fn via_tunnel(f: &TunnelFixture, method: &str, target: &str, token: Option<&str>, body: &str, extra: &[(&str, &str)]) -> Got {
    let mut s = TcpStream::connect(f.addr).unwrap();
    let host = extra.iter().find(|(k, _)| *k == "Host").map_or(TUNNEL_HOST, |(_, v)| *v);
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    if !extra.iter().any(|(k, _)| *k == "Cf-Connecting-IP") {
        req.push_str("Cf-Connecting-IP: 203.0.113.7\r\n");
    }
    for (k, v) in extra.iter().filter(|(k, _)| *k != "Host") {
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

fn tunnel_pair(f: &TunnelFixture) -> String {
    let p = devices::Devices::beside(&f.lan.config).open_pairing().unwrap();
    let origin = format!("https://{TUNNEL_HOST}");
    let g = via_tunnel(f, "POST", "/api/pair", None, &format!(r#"{{"code":"{}","name":"iPhone (WARP)"}}"#, p.code), &[("Origin", &origin)]);
    assert_eq!(g.status, 200, "{:?}", g.json());
    g.json()["token"].as_str().unwrap().to_string()
}

#[test]
fn pairs_browses_and_shares_through_the_tunnel() {
    let f = tunnel_fixture();
    // The public name makes nothing public: without pairing, nothing.
    for p in ["/api/me", "/api/days", "/api/collections", "/api/search?q=x"] {
        assert_eq!(via_tunnel(&f, "GET", p, None, "", &[]).status, 401, "{p}");
    }
    let token = tunnel_pair(&f);
    let me = via_tunnel(&f, "GET", "/api/me", Some(&token), "", &[]);
    assert_eq!(me.status, 200);
    assert_eq!(me.json()["can_write"], false, "read-only through the tunnel too");
    // The phone's address is Cloudflare's view of it, not cloudflared's loopback.
    let dev = devices::Devices::beside(&f.lan.config).list().into_iter().find(|d| d.name == "iPhone (WARP)").unwrap();
    assert_eq!(dev.address.as_deref(), Some("203.0.113.7"));
    let days = via_tunnel(&f, "GET", "/api/days", Some(&token), "", &[]).json();
    let day = via_tunnel(&f, "GET", &format!("/api/day?id={}", days[0]["id"].as_str().unwrap()), Some(&token), "", &[]).json();
    let first = day["shots"].as_array().unwrap().iter().find(|s| s["name"] == "DSC00001").unwrap().clone();
    // Signed addresses are relative: the same ones work on either name.
    assert!(first["thumb"].as_str().unwrap().starts_with("/m/t/"));
    let thumb = via_tunnel(&f, "GET", first["thumb"].as_str().unwrap(), None, "", &[]);
    assert_eq!((thumb.status, &thumb.body[..2]), (200, &[0xFF, 0xD8][..]));
    let share = via_tunnel(&f, "GET", &format!("{}&size=2048&wm=0", first["share"].as_str().unwrap()), None, "", &[]);
    assert_eq!(share.status, 200);
    assert!(share.header("strict-transport-security").is_some(), "the same security headers through the tunnel");
    assert!(share.headers.iter().all(|(k, _)| !k.to_ascii_lowercase().starts_with("access-control")));
    // A token paired through the tunnel works on this network too (one device list), and revoking
    // stops both.
    assert_eq!(get(&f.lan, "/api/me", Some(&token)).status, 200);
    devices::Devices::beside(&f.lan.config).revoke(None).unwrap();
    assert_eq!(via_tunnel(&f, "GET", "/api/me", Some(&token), "", &[]).status, 401);
    assert_eq!(via_tunnel(&f, "GET", first["thumb"].as_str().unwrap(), None, "", &[]).status, 403);
}

#[test]
fn each_listener_answers_only_to_its_own_name_and_origin() {
    let f = tunnel_fixture();
    let token = tunnel_pair(&f);
    // The tunnel's listener: never the LAN name, nor another site's origin, nor the LAN origin.
    for host in [HOST, "evil.example", "shotseer-zzzzzzzz.example.com", ""] {
        assert_eq!(via_tunnel(&f, "GET", "/api/me", Some(&token), "", &[("Host", host)]).status, 421, "{host}");
    }
    for origin in ["https://evil.example", &format!("https://{HOST}"), &format!("http://{TUNNEL_HOST}")] {
        assert_eq!(via_tunnel(&f, "GET", "/api/me", Some(&token), "", &[("Origin", origin)]).status, 403, "{origin}");
    }
    assert_eq!(via_tunnel(&f, "GET", "/api/me", Some(&token), "", &[("Origin", &format!("https://{TUNNEL_HOST}"))]).status, 200);
    // The LAN listener: never the tunnel's name.
    let mut roots = rustls::RootCertStore::empty();
    use rustls::pki_types::pem::PemObject;
    for c in rustls::pki_types::CertificateDer::pem_slice_iter(f.lan.ca.as_bytes()) {
        roots.add(c.unwrap()).unwrap();
    }
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let conn = rustls::ClientConnection::new(Arc::new(cfg), HOST.try_into().unwrap()).unwrap();
    let mut s = rustls::StreamOwned::new(conn, TcpStream::connect(f.lan.addr).unwrap());
    s.write_all(
        format!("GET /api/me HTTP/1.1\r\nHost: {TUNNEL_HOST}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    assert!(line.contains(" 421 "), "{line}");
    // Writes stay refused.
    assert_eq!(via_tunnel(&f, "POST", "/api/mark", Some(&token), "{}", &[]).status, 403);
}

#[test]
fn pairing_tries_are_limited_per_phone_behind_the_tunnel() {
    let f = tunnel_fixture();
    let _open = devices::Devices::beside(&f.lan.config).open_pairing().unwrap();
    let mut limited = false;
    for _ in 0..12 {
        let s = via_tunnel(&f, "POST", "/api/pair", None, r#"{"code":"AAAAAAAAAA"}"#, &[("Cf-Connecting-IP", "198.51.100.1")]).status;
        limited |= s == 429;
    }
    assert!(limited, "one address's tries are limited");
    // Another phone isn't held up by the first one's (every request comes from 127.0.0.1).
    let p = devices::Devices::beside(&f.lan.config).open_pairing().unwrap();
    let g = via_tunnel(&f, "POST", "/api/pair", None, &format!(r#"{{"code":"{}"}}"#, p.code), &[("Cf-Connecting-IP", "198.51.100.2")]);
    assert_eq!(g.status, 200, "{:?}", g.json());
}

#[test]
fn cloudflare_headers_are_believed_only_behind_the_tunnel() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("settings.json");
    let thumbs: Arc<api::Thumbnails> = Arc::new(|_: &Path, _: u32, _: Option<&str>| None);
    let mk =
        || api::Api::new(devices::Devices::beside(&config), config.clone(), "x".into(), vec![], thumbs.clone(), Arc::new(api::NoShell));
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\nCf-Connecting-IP: 203.0.113.9\r\n\r\n";
    let req = http::read_request(&mut BufReader::new(&raw[..])).unwrap().unwrap();
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let lan: IpAddr = "192.168.1.5".parse().unwrap();
    assert_eq!(mk().client(&req, lan), lan, "a LAN peer can't claim another address");
    assert_eq!(mk().client(&req, lo), lo);
    assert_eq!(mk().behind_tunnel().client(&req, lo), "203.0.113.9".parse::<IpAddr>().unwrap());
    assert_eq!(mk().behind_tunnel().client(&req, lan), lan, "only cloudflared's loopback connection is believed");
    // The tunnel's listener is plain HTTP only on loopback.
    let l = server::bind("0.0.0.0:0".parse().unwrap()).unwrap();
    assert!(server::serve_plain(l, Arc::new(mk()), server::Stop::default()).is_err());
}

#[test]
fn the_qr_code_carries_the_address_that_works_in_each_mode() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("settings.json");
    let mut s = Settings::default();
    assert_eq!(s.mobile.reach, Reach::Auto, "Automatic is the default");
    s.mobile.install_id = "k3j9x2qa".into();
    s.save_to(&config).unwrap();
    let lan = format!("https://k3j9x2qa.shotseer.{ZONE}:{DEFAULT_PORT}");
    let tun = format!("https://shotseer-k3j9x2qa.{ZONE}");
    let serving = |up: bool| Runtime {
        step: Step::Ready,
        addresses: vec!["192.168.1.20".into()],
        tunnel: Some(TunnelRuntime { url: tun.clone(), up, unavailable: !up, working: false, message: String::new() }),
        ..Runtime::default()
    };
    // Automatic: the tunnel's address once it's up, this network's while only that serves.
    let st = status(&config, Some(serving(true)));
    assert_eq!((st.url.as_deref(), st.lan_url.as_deref(), st.tunnel_url.as_deref()), (Some(&tun[..]), Some(&lan[..]), Some(&tun[..])));
    assert_eq!(st.host.as_deref(), Some(&tun["https://".len()..]));
    assert_eq!(status(&config, Some(serving(false))).url.as_deref(), Some(&lan[..]));
    assert_eq!(status(&config, Some(rt(Step::Working, "…"))).url.as_deref(), Some(&tun[..]), "nothing serving yet: the tunnel's");
    let p = open_pairing(&config, Some(serving(true))).unwrap();
    assert!(p.url.starts_with(&format!("{tun}/pair#code=")), "{}", p.url);
    // Tunnel: always the tunnel's. LAN: always this network's.
    for (reach, want) in [(Reach::Tunnel, &tun), (Reach::Lan, &lan)] {
        let mut s = Settings::load_from(&config);
        s.mobile.reach = reach;
        s.save_to(&config).unwrap();
        for r in [Some(serving(true)), Some(serving(false)), None] {
            assert_eq!(status(&config, r).url.as_deref(), Some(&want[..]), "{reach:?}");
        }
        assert!(open_pairing(&config, None).unwrap().url.starts_with(&format!("{want}/pair#code=")));
        assert!(status(&config, None).pairing.unwrap().url.starts_with(want.as_str()));
    }
    for (w, r) in [("auto", Reach::Auto), ("anywhere", Reach::Tunnel), ("tunnel", Reach::Tunnel), ("LAN", Reach::Lan)] {
        assert_eq!(Reach::parse(w), Some(r));
    }
    assert_eq!(Reach::parse("nope"), None);
}

#[test]
fn runtimes_combine_into_one_sentence() {
    let t = |up: bool| {
        (
            TunnelRuntime { url: "https://t".into(), up, unavailable: false, working: !up, message: "Connecting to Cloudflare…".into() },
            if up { Step::Ready } else { Step::Working },
        )
    };
    let lan = || Runtime {
        step: Step::Ready,
        message: "Serving at https://l:47822".into(),
        addresses: vec!["10.0.0.2".into()],
        ..Runtime::default()
    };
    let both = combine(Some(lan()), Some(t(true)));
    assert_eq!(both.step, Step::Ready);
    assert!(both.message.contains("https://t (from anywhere)") && both.message.contains("https://l:47822"), "{}", both.message);
    let lan_only = combine(Some(lan()), Some(t(false)));
    assert!(lan_only.message.contains("this network only for now"), "{}", lan_only.message);
    // No network, but the tunnel is up: serving.
    let no_net = combine(Some(rt(Step::NoNetwork, "Not on a network")), Some(t(true)));
    assert_eq!(no_net.step, Step::Ready);
    let tunnel_only = combine(None, Some(t(false)));
    assert_eq!((tunnel_only.step, tunnel_only.addresses.len()), (Step::Working, 0));
    assert_eq!(combine(None, Some(t(true))).message, "Serving at https://t (from anywhere)");
}

/// The broker as a heartbeat sees it: up, down, released (it no longer knows the install), or from
/// before heartbeats. Counts what it was sent.
#[derive(Default)]
struct FakePulse {
    mode: std::cell::Cell<&'static str>,
    beats: std::cell::Cell<u32>,
    registers: std::cell::Cell<u32>,
}
impl Pulse for FakePulse {
    fn heartbeat(&self) -> Result<()> {
        match self.mode.get() {
            "down" => anyhow::bail!("couldn't reach the DNS broker"),
            "released" => Err(broker::Refused { status: 401, message: "register first".into() }.into()),
            "old" => Err(broker::Refused { status: 404, message: "not found".into() }.into()),
            _ => {
                self.beats.set(self.beats.get() + 1);
                Ok(())
            }
        }
    }
    fn register(&self) -> Result<()> {
        if self.mode.get() == "down" {
            anyhow::bail!("couldn't reach the DNS broker");
        }
        self.registers.set(self.registers.get() + 1);
        self.mode.set("");
        Ok(())
    }
}

#[test]
fn an_install_in_use_is_never_released() {
    // Simulated time: the runner looks every half minute (here every 10 minutes, the same rule)
    // for 45 days. The broker releases after STALE_DAYS without hearing from the install.
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000);
    let p = FakePulse::default();
    let mut hb = Heartbeat::default();
    let mut last_heard = start;
    let mut longest = Duration::ZERO;
    let step = Duration::from_secs(600);
    let mut t = start;
    while t < start + Duration::from_secs(45 * 86_400) {
        // Three hours with the broker down on day 10.
        let day = t.duration_since(start).unwrap().as_secs() / 86_400;
        let hour = t.duration_since(start).unwrap().as_secs() % 86_400 / 3600;
        p.mode.set(if day == 10 && hour < 3 { "down" } else { "" });
        if hb.beat(&p, t) == Beat::Sent {
            longest = longest.max(t.duration_since(last_heard).unwrap());
            last_heard = t;
        }
        t += step;
    }
    assert!(longest <= Duration::from_secs(24 * 3600), "at least daily: {longest:?}");
    assert!(longest < Duration::from_secs(STALE_DAYS * 86_400));
    // About two a day, not one a tick.
    assert!((80..=100).contains(&p.beats.get()), "{}", p.beats.get());
}

#[test]
fn heartbeats_retry_after_a_failure_and_rebind_a_released_name() {
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_000_000);
    let p = FakePulse::default();
    let mut hb = Heartbeat::default();
    assert_eq!(hb.beat(&p, t0), Beat::Sent);
    assert_eq!(hb.beat(&p, t0 + Duration::from_secs(3600)), Beat::NotDue);
    // Something else the broker refreshes on (registering, the address, the tunnel) counts.
    hb.sent(t0 + Duration::from_secs(11 * 3600));
    assert_eq!(hb.beat(&p, t0 + HEARTBEAT), Beat::NotDue);
    let t1 = t0 + Duration::from_secs(11 * 3600) + HEARTBEAT;
    p.mode.set("down");
    assert!(matches!(hb.beat(&p, t1), Beat::Failed(_)));
    assert_eq!(hb.beat(&p, t1 + Duration::from_secs(60)), Beat::NotDue, "not every tick");
    p.mode.set("");
    assert_eq!(hb.beat(&p, t1 + Duration::from_secs(600)), Beat::Sent);
    // A Mac asleep for weeks: the name was released; registering takes it back.
    p.mode.set("released");
    assert_eq!(hb.beat(&p, t1 + Duration::from_secs(40 * 86_400)), Beat::Reregistered);
    assert_eq!(p.registers.get(), 1);
    // A broker from before heartbeats: registering refreshes the same way.
    p.mode.set("old");
    assert_eq!(hb.beat(&p, t1 + Duration::from_secs(41 * 86_400)), Beat::Sent);
    assert_eq!(p.registers.get(), 2);
    // A clock set back counts as long ago.
    assert_eq!(hb.beat(&p, t0), Beat::Sent);
}
