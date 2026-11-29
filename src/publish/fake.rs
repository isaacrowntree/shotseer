//! A fake Nexxara for tests and the UI test: plain HTTP/1.1 on 127.0.0.1 (loopback: no Local
//! Network prompt, no network at all), speaking the same API as the real one
//! (docs/publish/nexxara.md): device codes approved by the test ([`FakeNexxara::approve`]),
//! tokens, two companies (one the user may upload to, one not), presigned uploads to its own
//! `/r2/<key>`, confirm with metadata, idempotency by content hash. Faults on demand: a status
//! for the next requests to a path, slow uploads (to cancel one), an upload dropped midway (to
//! resume), revoked tokens, the network down ([`FakeNexxara::offline`]).

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// The edition the test user may upload to, and one of another company's they may not.
pub const EDITION: &str = "ed-day-1";
pub const OTHER_EDITION: &str = "ed-other-private";

/// A photo the fake has accepted.
#[derive(Debug, Clone)]
pub struct Photo {
    pub id: String,
    pub edition: String,
    pub key: String,
    pub file_name: String,
    pub content_hash: Option<String>,
    pub title: Option<String>,
    pub metadata: Value,
    pub use_ai: bool,
    pub bytes: usize,
}

#[derive(Default)]
struct Code {
    user_code: String,
    approved: Option<bool>,
    exchanged: bool,
}

#[derive(Default)]
pub struct State {
    codes: HashMap<String, Code>,
    tokens: HashSet<String>,
    revoked: HashSet<String>,
    pub objects: HashMap<String, Vec<u8>>,
    pub photos: Vec<Photo>,
    /// PUTs that arrived (whole or not).
    pub puts: usize,
    /// (method, path) of every request.
    pub requests: Vec<(String, String)>,
    /// (path prefix, status, times left): answer these requests with that status.
    faults: Vec<(String, u16, usize)>,
    /// Each 64 KB of an upload waits this long.
    slow_put: Option<Duration>,
    /// The next upload is cut off after this many bytes (the connection dropped).
    drop_put_after: Option<usize>,
    next_id: usize,
    /// Every connection is dropped unanswered (the network is down).
    offline: bool,
}

/// The fake site; stops when dropped.
pub struct FakeNexxara {
    pub url: String,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
}

impl FakeNexxara {
    pub fn start() -> FakeNexxara {
        let l = match TcpListener::bind("127.0.0.1:0") {
            Ok(l) => l,
            Err(e) => panic!("bind the fake Nexxara: {e}"),
        };
        let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let url = format!("http://127.0.0.1:{port}");
        let (st, sp, u) = (state.clone(), stop.clone(), url.clone());
        std::thread::spawn(move || {
            for c in l.incoming() {
                if sp.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(c) = c else { continue };
                let (st, u) = (st.clone(), u.clone());
                std::thread::spawn(move || {
                    let _ = serve(c, &st, &u);
                });
            }
        });
        FakeNexxara { url, state, stop }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The user pressed Approve (or Deny) for this code on the website.
    pub fn approve(&self, user_code: &str, yes: bool) -> bool {
        let mut s = self.state();
        let want = norm(user_code);
        let mut found = false;
        for c in s.codes.values_mut().filter(|c| norm(&c.user_code) == want) {
            c.approved = Some(yes);
            found = true;
        }
        found
    }
    /// The newest code waiting for approval.
    pub fn pending_code(&self) -> Option<String> {
        self.state().codes.values().filter(|c| c.approved.is_none()).map(|c| c.user_code.clone()).next()
    }
    /// Answer the next `times` requests whose path starts with `path` with `status`.
    pub fn fail_next(&self, path: &str, status: u16, times: usize) {
        self.state().faults.push((path.to_string(), status, times));
    }
    pub fn slow_uploads(&self, every_64k: Option<Duration>) {
        self.state().slow_put = every_64k;
    }
    pub fn drop_next_upload_after(&self, bytes: usize) {
        self.state().drop_put_after = Some(bytes);
    }
    /// The network goes down (every request is dropped unanswered) or comes back.
    pub fn offline(&self, down: bool) {
        self.state().offline = down;
    }
    /// Every token stops working (revoked in the profile).
    pub fn revoke_all(&self) {
        let mut s = self.state();
        let t: Vec<String> = s.tokens.drain().collect();
        s.revoked.extend(t);
    }
    pub fn photos(&self) -> Vec<Photo> {
        self.state().photos.clone()
    }
    pub fn puts(&self) -> usize {
        self.state().puts
    }
    pub fn hits(&self, path: &str) -> usize {
        self.state().requests.iter().filter(|(_, p)| p.starts_with(path)).count()
    }
}

impl Drop for FakeNexxara {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop so it sees the flag.
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
    }
}

fn norm(c: &str) -> String {
    c.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase()
}

fn editions(url: &str) -> Value {
    json!({ "companies": [
        { "id": "co-zack", "name": "Zack Events", "events": [
            { "id": "ev-gala", "name": "Summer Gala", "slug": "summer-gala", "editions": [
                { "id": EDITION, "name": "Day 1", "slug": "day-1", "startDate": "2026-11-08", "passwordProtected": false,
                  "url": format!("{url}/events/summer-gala/day-1"), "adminUrl": format!("{url}/admin/editions/{EDITION}") },
                { "id": "ed-day-2", "name": "Day 2 (protected)", "slug": "day-2", "startDate": "2026-11-09", "passwordProtected": true,
                  "url": format!("{url}/events/summer-gala/day-2"), "adminUrl": format!("{url}/admin/editions/ed-day-2") }
            ]}
        ]}
    ]})
}

fn allowed(edition: &str) -> bool {
    edition == EDITION || edition == "ed-day-2"
}

struct Req {
    method: String,
    path: String,
    headers: HashMap<String, String>,
}

fn respond(c: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let b = body.to_string();
    write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())?;
    c.flush()
}

fn serve(c: TcpStream, st: &Mutex<State>, url: &str) -> std::io::Result<()> {
    if st.lock().unwrap_or_else(|p| p.into_inner()).offline {
        let _ = c.shutdown(std::net::Shutdown::Both);
        return Ok(());
    }
    c.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut w = c.try_clone()?;
    let mut r = BufReader::new(c);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    if method.is_empty() {
        return Ok(());
    }
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let req = Req { method, path, headers };
    let len: usize = req.headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let lock = || st.lock().unwrap_or_else(|p| p.into_inner());
    {
        let mut s = lock();
        s.requests.push((req.method.clone(), req.path.clone()));
        if let Some(f) = s.faults.iter_mut().find(|f| f.2 > 0 && req.path.starts_with(&f.0)) {
            f.2 -= 1;
            let status = f.1;
            drop(s);
            let mut sink = vec![0u8; len];
            let _ = r.read_exact(&mut sink);
            return respond(&mut w, status, &json!({ "error": format!("injected {status}") }));
        }
    }
    // Uploads: streamed, maybe slow, maybe cut off.
    if req.method == "PUT" && req.path.starts_with("/r2/") {
        let key = req.path.trim_start_matches("/r2/").to_string();
        let (slow, drop_after) = {
            let mut s = lock();
            s.puts += 1;
            (s.slow_put, s.drop_put_after.take())
        };
        let mut got = Vec::with_capacity(len);
        let mut buf = vec![0u8; 64 << 10];
        while got.len() < len {
            let want = (len - got.len()).min(buf.len());
            let n = r.read(&mut buf[..want])?;
            if n == 0 {
                return Ok(()); // the client went away (cancelled)
            }
            got.extend_from_slice(&buf[..n]);
            if let Some(d) = drop_after
                && got.len() >= d
            {
                return Ok(()); // connection dropped mid-upload, nothing stored
            }
            if let Some(d) = slow {
                std::thread::sleep(d);
            }
        }
        lock().objects.insert(key, got);
        return respond(&mut w, 200, &json!({}));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let token = req.headers.get("authorization").and_then(|a| a.strip_prefix("Bearer ")).map(str::to_string);
    let mut s = lock();
    let authed = token.as_ref().is_some_and(|t| s.tokens.contains(t));
    let (status, answer) = match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/device/code") => {
            s.next_id += 1;
            let dc = format!("dc-{}-{}", s.next_id, uuid::Uuid::new_v4().simple());
            let uc = format!("BCDF-{:04}", 1000 + s.next_id);
            s.codes.insert(dc.clone(), Code { user_code: uc.clone(), ..Default::default() });
            (
                200,
                json!({ "deviceCode": dc, "userCode": uc, "verificationUri": format!("{url}/device"),
                        "verificationUriComplete": format!("{url}/device?code={uc}"), "expiresIn": 900, "interval": 5 }),
            )
        }
        ("POST", "/api/device/token") => {
            let dc = v["deviceCode"].as_str().unwrap_or("");
            match s.codes.get_mut(dc) {
                None => (400, json!({ "error": "invalid_grant" })),
                Some(c) if c.exchanged => (400, json!({ "error": "invalid_grant" })),
                Some(c) => match c.approved {
                    None => (400, json!({ "error": "authorization_pending" })),
                    Some(false) => (400, json!({ "error": "access_denied" })),
                    Some(true) => {
                        c.exchanged = true;
                        let t = format!("nxd_{}", uuid::Uuid::new_v4().simple());
                        s.tokens.insert(t.clone());
                        (
                            200,
                            json!({ "accessToken": t, "tokenType": "Bearer", "tokenId": "tok-1", "name": "Siftshot on test",
                                    "user": { "id": "u-1", "email": "photographer@example.test", "name": "Test Photographer" } }),
                        )
                    }
                },
            }
        }
        (_, p) if p.starts_with("/api/device/me") || p.starts_with("/api/device/destinations") || p.starts_with("/api/photos/") => {
            if !authed {
                (401, json!({ "error": "invalid_token" }))
            } else if p.starts_with("/api/device/me") {
                (
                    200,
                    json!({ "user": { "id": "u-1", "email": "photographer@example.test", "name": "Test Photographer" },
                            "token": { "id": "tok-1", "name": "Siftshot on test", "createdAt": "2026-11-28T00:00:00Z" } }),
                )
            } else if p.starts_with("/api/device/destinations") {
                (200, editions(url))
            } else {
                let ed = v["editionId"].as_str().unwrap_or("");
                if ed == OTHER_EDITION {
                    (403, json!({ "error": "You do not have access to upload to this edition" }))
                } else if !allowed(ed) {
                    (400, json!({ "error": "Edition not found" }))
                } else if p == "/api/photos/presigned-url" {
                    let files = v["files"].as_array().cloned().unwrap_or_default();
                    let out: Vec<Value> = files
                        .iter()
                        .map(|f| {
                            let hash = f["contentHash"].as_str();
                            let name = f["fileName"].as_str().unwrap_or("x.jpg");
                            match hash.and_then(|h| s.photos.iter().find(|ph| ph.edition == ed && ph.content_hash.as_deref() == Some(h))) {
                                Some(ph) => json!({ "fileName": name, "fileSize": f["fileSize"], "contentHash": hash, "existing": { "photoId": ph.id } }),
                                None => {
                                    let key = match hash {
                                        Some(h) => {
                                            let hex = h.rsplit(':').next().unwrap_or(h);
                                            format!("photos/editions/{ed}/{}-{name}", hex.get(..32).unwrap_or(hex))
                                        }
                                        None => format!("photos/editions/{ed}/{}-{name}", uuid::Uuid::new_v4().simple()),
                                    };
                                    json!({ "fileName": name, "fileSize": f["fileSize"], "contentHash": hash, "key": key, "uploadUrl": format!("{url}/r2/{key}") })
                                }
                            }
                        })
                        .collect();
                    (200, json!({ "files": out }))
                } else if p == "/api/photos/confirm-upload" {
                    let files = v["files"].as_array().cloned().unwrap_or_default();
                    let use_ai = v["useAI"].as_bool().unwrap_or(false);
                    let mut results = vec![];
                    for f in files {
                        let key = f["key"].as_str().unwrap_or("").to_string();
                        let name = f["fileName"].as_str().unwrap_or("").to_string();
                        let hash = f["contentHash"].as_str().map(str::to_string);
                        if let Some(ph) =
                            s.photos.iter().find(|ph| ph.edition == ed && (ph.key == key || (hash.is_some() && ph.content_hash == hash)))
                        {
                            results.push(json!({ "fileName": name, "status": "success", "photoId": ph.id, "duplicate": true }));
                            continue;
                        }
                        let Some(bytes) = s.objects.get(&key).map(Vec::len) else {
                            results.push(json!({ "fileName": name, "status": "error", "error": "Uploaded file not found in storage" }));
                            continue;
                        };
                        s.next_id += 1;
                        let id = format!("ph-{}", s.next_id);
                        s.photos.push(Photo {
                            id: id.clone(),
                            edition: ed.to_string(),
                            key,
                            file_name: name.clone(),
                            content_hash: hash,
                            title: f["title"].as_str().map(str::to_string),
                            metadata: f["metadata"].clone(),
                            use_ai,
                            bytes,
                        });
                        results.push(json!({ "fileName": name, "status": "success", "photoId": id }));
                    }
                    let ok = results.iter().filter(|r| r["status"] == "success").count();
                    (200, json!({ "results": results, "successCount": ok, "errorCount": 0, "quotaExceeded": false, "message": "ok" }))
                } else {
                    (404, json!({ "error": "not found" }))
                }
            }
        }
        _ => (404, json!({ "error": "not found" })),
    };
    drop(s);
    respond(&mut w, status, &answer)
}
