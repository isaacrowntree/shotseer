//! A fake Nexxara for tests and the UI test: plain HTTP/1.1 on 127.0.0.1 (loopback: no Local
//! Network prompt, no network at all), speaking the same API as the real one
//! (docs/publish/nexxara.md): device codes approved by the test ([`FakeNexxara::approve`]),
//! tokens, two companies (one the user may upload to, one not), presigned uploads to its own
//! `/r2/<key>`, confirm with metadata, idempotency by content hash. Faults on demand: a status
//! for the next requests to a path, slow uploads (to cancel one), an upload dropped midway (to
//! resume), revoked tokens, the network down ([`FakeNexxara::offline`]). Contract v1.1: galleries
//! created (`POST /api/device/editions`, idempotent on company + event + gallery names; "Zack
//! Events" and "No company" allowed, "Other Studio" refused), gallery watermarks
//! (`PUT /api/device/editions/<id>/watermark`: PNG/JPEG/WebP, SVG refused with 415), and a
//! photo's supplied bracket kept in its metadata. Contract v1.2: an edition's photos listed
//! (`GET /api/device/editions/<id>/photos`, paged by `after`/`limit`), and a file sent with
//! `replacesPhotoId` taking over that photo (same id, its bracket kept unless a new one is sent,
//! the old object removed; the same file again is `unchanged`, another photo's file a conflict).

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
/// The company the test user may create galleries in, and one they may not.
pub const COMPANY: &str = "co-zack";
pub const OTHER_COMPANY: &str = "co-other";

/// A gallery created through the fake.
#[derive(Debug, Clone)]
pub struct Made {
    pub id: String,
    pub company: Option<String>,
    pub event_id: String,
    pub event: String,
    pub edition: String,
    pub starts: Option<String>,
    pub timezone: Option<String>,
}

/// A gallery watermark the fake was given.
#[derive(Debug, Clone)]
pub struct GalleryMark {
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub position: String,
    pub opacity: f64,
    pub file_name: String,
}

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
    /// When it was added (a counter, as an ISO-sortable string).
    pub created_at: String,
    /// How many times its file was replaced (contract v1.2).
    pub replaced: u32,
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
    /// Galleries created (contract v1.1).
    pub made: Vec<Made>,
    /// Gallery watermarks set, by edition id.
    pub marks: HashMap<String, GalleryMark>,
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
    pub fn made(&self) -> Vec<Made> {
        self.state().made.clone()
    }
    pub fn mark(&self, edition: &str) -> Option<GalleryMark> {
        self.state().marks.get(edition).cloned()
    }
    /// A photo already in a gallery (as if uploaded earlier, e.g. from the web).
    pub fn seed_photo(&self, edition: &str, file_name: &str, content_hash: &str, metadata: Value) -> String {
        let mut s = self.state();
        s.next_id += 1;
        let id = format!("ph-{}", s.next_id);
        let key = format!("photos/editions/{edition}/{}-{file_name}", s.next_id);
        s.objects.insert(key.clone(), vec![0; 10]);
        let created_at = format!("2026-11-{:06}", s.next_id);
        s.photos.push(Photo {
            id: id.clone(),
            edition: edition.into(),
            key,
            file_name: file_name.into(),
            content_hash: Some(content_hash.into()),
            title: None,
            metadata,
            use_ai: false,
            bytes: 10,
            created_at,
            replaced: 0,
        });
        id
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

fn editions(url: &str, made: &[Made]) -> Value {
    let mut v = json!({ "companies": [
        { "id": "co-zack", "name": "Zack Events", "events": [
            { "id": "ev-gala", "name": "Summer Gala", "slug": "summer-gala", "editions": [
                { "id": EDITION, "name": "Day 1", "slug": "day-1", "startDate": "2026-11-08", "passwordProtected": false,
                  "url": format!("{url}/events/summer-gala/day-1"), "adminUrl": format!("{url}/admin/editions/{EDITION}") },
                { "id": "ed-day-2", "name": "Day 2 (protected)", "slug": "day-2", "startDate": "2026-11-09", "passwordProtected": true,
                  "url": format!("{url}/events/summer-gala/day-2"), "adminUrl": format!("{url}/admin/editions/ed-day-2") }
            ]}
        ]}
    ], "creatableCompanies": [ { "id": COMPANY, "name": "Zack Events" }, { "id": null, "name": "No company" } ] });
    for m in made {
        let Some(companies) = v["companies"].as_array_mut() else { break };
        let ci = match companies.iter().position(|c| c["id"].as_str() == m.company.as_deref()) {
            Some(i) => i,
            None => {
                companies.push(json!({ "id": m.company, "name": "No company", "events": [] }));
                companies.len() - 1
            }
        };
        let Some(events) = companies[ci]["events"].as_array_mut() else { continue };
        let ei = match events.iter().position(|e| e["id"] == m.event_id.as_str()) {
            Some(i) => i,
            None => {
                events.push(json!({ "id": m.event_id, "name": m.event, "slug": m.event_id, "editions": [] }));
                events.len() - 1
            }
        };
        if let Some(eds) = events[ei]["editions"].as_array_mut() {
            eds.push(json!({
                "id": m.id, "name": m.edition, "slug": m.id, "startDate": m.starts, "passwordProtected": false,
                "url": format!("{url}/events/{}/{}", m.event_id, m.id), "adminUrl": format!("{url}/admin/editions/{}", m.id),
            }));
        }
    }
    v
}

fn allowed(s: &State, edition: &str) -> bool {
    edition == EDITION || edition == "ed-day-2" || s.made.iter().any(|m| m.id == edition)
}

fn same(a: &str, b: &str) -> bool {
    a.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() == b.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// `a%20b+c` → `a b c`.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                Ok(x) => {
                    out.push(x);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `POST /api/device/editions`: the fake's gallery creation (contract v1.1).
fn create_edition(s: &mut State, v: &Value) -> (u16, Value) {
    let company = v["companyId"].as_str().map(str::to_string);
    match company.as_deref() {
        None | Some(COMPANY) => {}
        Some(OTHER_COMPANY) => return (403, json!({ "error": "You can't create galleries in this company" })),
        Some(_) => return (404, json!({ "error": "Company not found" })),
    }
    let edition = v["editionName"].as_str().unwrap_or("").trim().to_string();
    let event = v["eventName"].as_str().map(|e| e.trim().to_string());
    if edition.is_empty() || event.as_deref().is_none_or(str::is_empty) == v["eventId"].is_null() {
        return (400, json!({ "error": "Give eventName or eventId, and editionName" }));
    }
    let answer = |m: &Made, created: bool, event_created: bool| {
        json!({ "edition": { "id": m.id, "name": m.edition, "eventId": m.event_id, "companyId": m.company },
                "created": created, "eventCreated": event_created })
    };
    // The seeded event and its galleries count as existing.
    let event_name = event.clone().unwrap_or_default();
    let seeded_event = company.as_deref() == Some(COMPANY) && (same(&event_name, "Summer Gala") || v["eventId"] == "ev-gala");
    if seeded_event {
        for (id, name) in [(EDITION, "Day 1"), ("ed-day-2", "Day 2 (protected)")] {
            if same(&edition, name) {
                let m = Made {
                    id: id.into(),
                    company: company.clone(),
                    event_id: "ev-gala".into(),
                    event: "Summer Gala".into(),
                    edition: name.into(),
                    starts: None,
                    timezone: None,
                };
                return (200, answer(&m, false, false));
            }
        }
    }
    let event_id = if seeded_event {
        Some("ev-gala".to_string())
    } else {
        s.made
            .iter()
            .find(|m| m.company == company && (same(&m.event, &event_name) || v["eventId"] == m.event_id.as_str()))
            .map(|m| m.event_id.clone())
    };
    if let Some(eid) = &event_id
        && let Some(m) = s.made.iter().find(|m| &m.event_id == eid && same(&m.edition, &edition))
    {
        return (200, answer(m, false, false));
    }
    if event.is_none() && event_id.is_none() {
        return (404, json!({ "error": "Event not found" }));
    }
    s.next_id += 1;
    let event_created = event_id.is_none();
    let m = Made {
        id: format!("ed-made-{}", s.next_id),
        company,
        event_id: event_id.unwrap_or_else(|| format!("ev-made-{}", s.next_id)),
        event: if seeded_event { "Summer Gala".into() } else { event_name },
        edition,
        starts: v["startsAt"].as_str().map(|d| d.chars().take(10).collect()),
        timezone: v["timezone"].as_str().map(str::to_string),
    };
    let out = answer(&m, true, event_created);
    s.made.push(m);
    (201, out)
}

/// `PUT /api/device/editions/<id>/watermark?…`: the fake's gallery watermark (contract v1.1).
fn put_watermark(s: &mut State, path: &str, body: &[u8]) -> (u16, Value) {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let id = route.trim_start_matches("/api/device/editions/").trim_end_matches("/watermark").to_string();
    if id == OTHER_EDITION {
        return (403, json!({ "error": "You do not have permission to manage this edition's watermark" }));
    }
    if !allowed(s, &id) {
        return (404, json!({ "error": "Edition not found" }));
    }
    let q: HashMap<String, String> =
        query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect();
    let content_type = if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if body.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if body.len() >= 12 && &body[..4] == b"RIFF" && &body[8..12] == b"WEBP" {
        "image/webp"
    } else if String::from_utf8_lossy(&body[..body.len().min(512)]).contains("<svg") {
        return (
            415,
            json!({ "error": "SVG watermarks aren't accepted: Cloudflare's image overlay doesn't rasterise SVG. Send it as a PNG." }),
        );
    } else {
        return (415, json!({ "error": "The watermark must be a PNG, JPEG or WebP image" }));
    };
    let position = q.get("position").cloned().unwrap_or_else(|| "bottom-right".into());
    if !super::WATERMARK_POSITIONS.contains(&position.as_str()) {
        return (400, json!({ "error": "position must be one of top-left, top-right, bottom-left, bottom-right, center, tile" }));
    }
    let opacity: f64 = q.get("opacity").and_then(|o| o.parse().ok()).unwrap_or(0.8);
    if !(0.0..=1.0).contains(&opacity) {
        return (400, json!({ "error": "opacity must be a number from 0 to 1" }));
    }
    let file_name = q.get("fileName").cloned().unwrap_or_else(|| "watermark.png".into());
    let key = format!("watermarks/editions/{id}/1-abcdef01-{file_name}");
    s.marks.insert(
        id.clone(),
        GalleryMark {
            bytes: body.to_vec(),
            content_type: content_type.into(),
            position: position.clone(),
            opacity,
            file_name: file_name.clone(),
        },
    );
    (
        200,
        json!({ "edition": { "id": id, "watermark": { "enabled": true, "key": key, "fileName": file_name,
                "contentType": content_type, "position": position, "opacity": opacity } } }),
    )
}

/// `GET /api/device/editions/<id>/photos?after=&limit=` (contract v1.2), ordered by id.
fn list_photos(s: &State, path: &str) -> (u16, Value) {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let id = route.trim_start_matches("/api/device/editions/").trim_end_matches("/photos");
    if !allowed(s, id) {
        return (404, json!({ "error": "Edition not found" }));
    }
    let q: HashMap<String, String> =
        query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect();
    let limit: usize = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(500).clamp(1, 1000);
    let mut v: Vec<&Photo> = s.photos.iter().filter(|p| p.edition == id).collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    let v: Vec<&Photo> = v.into_iter().filter(|p| q.get("after").is_none_or(|a| p.id.as_str() > a.as_str())).collect();
    let page: Vec<Value> = v
        .iter()
        .take(limit)
        .map(|p| {
            json!({ "id": p.id, "fileName": p.file_name, "contentHash": p.content_hash, "fileSize": p.bytes,
                    "collectionId": "col-1", "createdAt": p.created_at })
        })
        .collect();
    let next = (v.len() > limit).then(|| v[limit - 1].id.clone());
    (200, json!({ "photos": page, "next": next }))
}

/// A presign replacement whose file is another photo of the edition: (file name, that photo).
fn presign_conflict(s: &State, ed: &str, v: &Value) -> Option<(String, String)> {
    v["files"].as_array()?.iter().find_map(|f| {
        let id = f["replacesPhotoId"].as_str()?;
        let hash = f["contentHash"].as_str()?;
        let holder = s.photos.iter().find(|p| p.edition == ed && p.content_hash.as_deref() == Some(hash))?;
        (holder.id != id).then(|| (f["fileName"].as_str().unwrap_or("").to_string(), holder.id.clone()))
    })
}

/// confirm-upload for a file with `replacesPhotoId` (contract v1.2): the photo takes the new file.
fn replace_photo(s: &mut State, ed: &str, id: &str, key: &str, name: &str, hash: Option<String>, f: &Value) -> Value {
    if hash.is_none() {
        return json!({ "fileName": name, "status": "error", "error": "a replacement needs a contentHash" });
    }
    if let Some(ph) = s.photos.iter().find(|p| p.id == id)
        && ph.content_hash == hash
    {
        return json!({ "fileName": name, "status": "success", "photoId": id, "unchanged": true });
    }
    if let Some(other) = s.photos.iter().find(|p| p.edition == ed && p.content_hash == hash) {
        return json!({ "fileName": name, "status": "error", "error": format!("This file is already photo {} in the edition", other.id) });
    }
    let Some(bytes) = s.objects.get(key).map(Vec::len) else {
        return json!({ "fileName": name, "status": "error", "error": "Uploaded file not found in storage" });
    };
    let Some(i) = s.photos.iter().position(|p| p.id == id) else {
        return json!({ "fileName": name, "status": "error", "error": "Photo not found" });
    };
    let old = std::mem::replace(&mut s.photos[i].key, key.to_string());
    s.objects.remove(&old);
    let ph = &mut s.photos[i];
    let bracket = ph.metadata.get("bracket").cloned();
    ph.file_name = name.to_string();
    ph.content_hash = hash;
    ph.bytes = bytes;
    ph.title = f["title"].as_str().map(str::to_string);
    ph.metadata = f["metadata"].clone();
    // Its bracket stays unless the replacement names one (then it moves there).
    if ph.metadata.get("bracket").is_none()
        && let Some(b) = bracket
    {
        if !ph.metadata.is_object() {
            ph.metadata = json!({});
        }
        ph.metadata["bracket"] = b;
    }
    ph.replaced += 1;
    json!({ "fileName": name, "status": "success", "photoId": id, "replaced": true })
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
                            json!({ "accessToken": t, "tokenType": "Bearer", "tokenId": "tok-1", "name": "Shotseer on test",
                                    "user": { "id": "u-1", "email": "photographer@example.test", "name": "Test Photographer" } }),
                        )
                    }
                },
            }
        }
        (m, p)
            if p.starts_with("/api/device/me")
                || p.starts_with("/api/device/destinations")
                || p.starts_with("/api/device/editions")
                || p.starts_with("/api/photos/") =>
        {
            if !authed {
                (401, json!({ "error": "invalid_token" }))
            } else if m == "POST" && p == "/api/device/editions" {
                create_edition(&mut s, &v)
            } else if m == "GET" && p.starts_with("/api/device/editions/") && p.split('?').next().is_some_and(|r| r.ends_with("/photos")) {
                list_photos(&s, p)
            } else if m == "PUT" && p.starts_with("/api/device/editions/") {
                put_watermark(&mut s, p, &body)
            } else if p.starts_with("/api/device/me") {
                (
                    200,
                    json!({ "user": { "id": "u-1", "email": "photographer@example.test", "name": "Test Photographer" },
                            "token": { "id": "tok-1", "name": "Shotseer on test", "createdAt": "2026-11-28T00:00:00Z" } }),
                )
            } else if p.starts_with("/api/device/destinations") {
                (200, editions(url, &s.made))
            } else {
                let ed = v["editionId"].as_str().unwrap_or("");
                if ed == OTHER_EDITION {
                    (403, json!({ "error": "You do not have access to upload to this edition" }))
                } else if !allowed(&s, ed) {
                    (400, json!({ "error": "Edition not found" }))
                } else if let Some(missing) = v["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|f| f["replacesPhotoId"].as_str())
                    .find(|id| !s.photos.iter().any(|ph| ph.edition == ed && ph.id == *id))
                {
                    (404, json!({ "error": format!("Photo {missing} not found") }))
                } else if p == "/api/photos/presigned-url"
                    && let Some((name, holder)) = presign_conflict(&s, ed, &v)
                {
                    (
                        409,
                        json!({ "error": format!("File \"{name}\": this file is already photo {holder} in the edition"), "photoId": holder }),
                    )
                } else if p == "/api/photos/presigned-url" {
                    let files = v["files"].as_array().cloned().unwrap_or_default();
                    let out: Vec<Value> = files
                        .iter()
                        .map(|f| {
                            let hash = f["contentHash"].as_str();
                            let name = f["fileName"].as_str().unwrap_or("x.jpg");
                            let replaces = f["replacesPhotoId"].as_str();
                            let existing = match replaces {
                                Some(id) => s.photos.iter().find(|ph| ph.id == id && hash.is_some() && ph.content_hash.as_deref() == hash),
                                None => hash.and_then(|h| s.photos.iter().find(|ph| ph.edition == ed && ph.content_hash.as_deref() == Some(h))),
                            };
                            match existing {
                                Some(ph) => json!({ "fileName": name, "fileSize": f["fileSize"], "contentHash": hash, "existing": { "photoId": ph.id } }),
                                None => {
                                    let key = match hash {
                                        Some(h) => {
                                            let hex = h.rsplit(':').next().unwrap_or(h);
                                            format!("photos/editions/{ed}/{}-{name}", hex.get(..32).unwrap_or(hex))
                                        }
                                        None => format!("photos/editions/{ed}/{}-{name}", uuid::Uuid::new_v4().simple()),
                                    };
                                    let mut out = json!({ "fileName": name, "fileSize": f["fileSize"], "contentHash": hash, "key": key, "uploadUrl": format!("{url}/r2/{key}") });
                                    if let Some(id) = replaces {
                                        out["replacesPhotoId"] = json!(id);
                                    }
                                    out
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
                        if let Some(id) = f["replacesPhotoId"].as_str() {
                            results.push(replace_photo(&mut s, ed, id, &key, &name, hash, &f));
                            continue;
                        }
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
                        let created_at = format!("2026-11-{:06}", s.next_id);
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
                            created_at,
                            replaced: 0,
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
