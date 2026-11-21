//! Main library ⇄ travel machine, Siftshot to Siftshot over the home network.
//!
//! One computer is the **main** library (Settings → role). Travel machines import as usual while
//! away; back home, they find the main one over Bonjour (`_siftshot._tcp`), and send it every shot
//! it doesn't already have (by content: size + BLAKE3). The main machine writes each file into
//! its own dated folders (reusing a day folder you renamed, or taking the travel machine's
//! "2026-11-21 Event" name for a new day), verifies the checksum, and records it. Flags and edits
//! follow their photos. Once everything is verified, the travel machine may free its copies;
//! that is the user's choice (`Keep`), made when the sync finishes.
//!
//! Wire protocol (HTTP/1.1 on port [`PORT`], JSON, bearer token from pairing):
//!
//! | Call | Body | Reply |
//! |---|---|---|
//! | `GET /v1/hello` | – | [`Hello`] |
//! | `POST /v1/pair` | [`PairRequest`] (6-digit code shown on the main machine) | [`PairReply`] |
//! | `POST /v1/have` | [`HaveRequest`]: stream + (hash, size) list | for each: the main library's path, or null |
//! | `POST /v1/prove` | [`ProveRequest`]: travel id + nonce | [`ProveReply`]: a MAC proving the server holds the pairing secret, its library ids |
//! | `PUT /v1/file?stream&rel&hash&size&mtime` | file bytes | [`FileReply`]: where it landed |
//! | `POST /v1/meta` | [`Meta`]: flags and edits keyed by main-library paths | `{}` |
//! | `POST /v1/verify` | [`VerifyRequest`]: files + nonce | for each: re-read from disk now, ok?, with a MAC |
//!
//! Safety: the travel machine sends its token only after the server proves (MAC over a fresh
//! nonce) that it holds the same pairing secret, refuses to sync with its own storage (library
//! ids), and frees a file only if the main library re-read that exact content from disk just
//! now (MAC-signed) and the local file still hashes the same. Plain HTTP on a home LAN: an
//! eavesdropper could read photos in transit, but can't impersonate either side.

use crate::config::{Keep, Peer, Role, Settings};
use crate::library::{self, Library, hash_file};
use crate::media::classify;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use ts_rs::TS;

pub const PORT: u16 = 47821;

/// The port to serve on: [`PORT`], or `SIFTSHOT_SYNC_PORT` (tests, or a second instance).
pub fn port() -> u16 {
    std::env::var("SIFTSHOT_SYNC_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT)
}
pub const SERVICE: &str = "_siftshot._tcp.local.";
/// Requests served at once (uploads stream in parallel; filing them into the library is serialised).
const WORKERS: usize = 4;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Stream {
    Photos,
    Videos,
}

impl Stream {
    fn root(self, s: &Settings) -> Option<PathBuf> {
        match self {
            Stream::Photos => s.photos.dest.clone(),
            Stream::Videos => s.videos.dest.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairRequest {
    pub code: String,
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairReply {
    pub id: String,
    pub name: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HaveRequest {
    pub stream: Stream,
    pub items: Vec<(String, u64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileReply {
    /// Path in the main library, relative, forward slashes.
    pub rel: String,
    /// It was already there (identical content), nothing written.
    pub existed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Meta {
    pub stream: Option<Stream>,
    pub flags: HashMap<String, String>,
    pub edits: HashMap<String, crate::develop::Edit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProveRequest {
    pub id: String,
    pub nonce: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProveReply {
    pub mac: String,
    /// The main library's storage ids per stream (see `library::library_id`).
    pub libraries: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyItem {
    pub main_rel: String,
    pub hash: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyRequest {
    pub stream: Stream,
    pub nonce: String,
    pub items: Vec<VerifyItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verified {
    pub ok: bool,
    pub mac: String,
}

/// A MAC keyed by the pairing token: only the two paired machines can make or check it.
fn mac(token: &str, parts: &[&str]) -> String {
    let key = blake3::hash(token.as_bytes());
    let mut h = blake3::Hasher::new_keyed(key.as_bytes());
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p.as_bytes());
    }
    h.finalize().to_hex().to_string()
}

/// Constant-time string equality (tokens, MACs).
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn nonce() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

fn is_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

// ======================= main machine: receiving =======================

/// The main machine's side: its libraries, opened once and kept current as files arrive.
pub struct Receiver {
    libs: HashMap<Stream, Library>,
}

impl Receiver {
    pub fn open(s: &Settings) -> Result<Receiver> {
        let mut libs = HashMap::new();
        for st in [Stream::Photos, Stream::Videos] {
            if let Some(r) = st.root(s) {
                // A library folder not made yet is created; an unplugged drive is never replaced by a
                // fresh empty folder (that stream is just unavailable until it's back).
                if !r.is_dir() {
                    if r.parent().is_some_and(Path::is_dir) {
                        std::fs::create_dir_all(&r)?;
                    } else {
                        continue;
                    }
                }
                // Uploads interrupted by a crash or power cut leave staging files behind.
                if let Ok(rd) = std::fs::read_dir(r.join(library::STATE_DIR).join("incoming")) {
                    for e in rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "part")) {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
                libs.insert(st, Library::open(&r, &[])?);
            }
        }
        if libs.is_empty() {
            bail!("none of this computer's library folders are available (drive unplugged?)");
        }
        Ok(Receiver { libs })
    }

    /// Re-read a file from disk now (no cache) and say whether it is exactly this content.
    pub fn verify(&mut self, st: Stream, item: &VerifyItem) -> bool {
        let Ok(lib) = self.lib(st) else { return false };
        let Ok(rel) = safe_rel(&item.main_rel) else { return false };
        let p = lib.root.join(rel);
        std::fs::metadata(&p).is_ok_and(|m| m.len() == item.size) && hash_file(&p).is_ok_and(|h| h == item.hash)
    }

    fn lib(&mut self, st: Stream) -> Result<&mut Library> {
        self.libs.get_mut(&st).ok_or_else(|| anyhow!("this computer has no {st:?} library set"))
    }

    /// For each (hash, size): where that content already is in the library, if anywhere.
    pub fn have(&mut self, st: Stream, items: &[(String, u64)]) -> Result<Vec<Option<String>>> {
        let lib = self.lib(st)?;
        let root = lib.root.clone();
        let out = items.iter().map(|(h, size)| lib.find_by_hash(h, *size).ok().flatten().map(|p| rel_of(&root, &p))).collect();
        lib.save_hash_cache()?;
        Ok(out)
    }

    /// Write one incoming file into the library. `rel` is where it lives on the travel machine
    /// ("2026/2026-11-21 Grace City Church/C2180.MP4"): same day folder here (an existing one
    /// for that date wins, even if renamed), same name unless that's taken by other content.
    pub fn receive(&mut self, st: Stream, rel: &str, hash: &str, size: u64, mtime: Option<i64>, body: &mut dyn Read) -> Result<FileReply> {
        let tmp = stage(body, &self.incoming_dir(st)?, rel, hash, size)?;
        self.commit(st, rel, hash, size, mtime, &tmp)
    }

    /// Where uploads for a stream are staged (inside its library, so the final move is a rename).
    pub fn incoming_dir(&mut self, st: Stream) -> Result<PathBuf> {
        let d = self.lib(st)?.root.join(library::STATE_DIR).join("incoming");
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    /// File a staged, verified upload into the library (quick: a rename plus bookkeeping).
    pub fn commit(&mut self, st: Stream, rel: &str, hash: &str, size: u64, mtime: Option<i64>, tmp: &Path) -> Result<FileReply> {
        let lib = self.lib(st)?;
        let root = lib.root.clone();
        if let Some(p) = lib.find_by_hash(hash, size)? {
            let _ = std::fs::remove_file(tmp); // another upload of the same content won the race
            return Ok(FileReply { rel: rel_of(&root, &p), existed: true });
        }
        let rel_path = safe_rel(rel)?;
        let name = rel_path.file_name().ok_or_else(|| anyhow!("no file name in {rel}"))?.to_string_lossy().into_owned();
        let dir = target_dir(lib, &rel_path);
        std::fs::create_dir_all(&dir)?;
        // Free name: DSC0001.ARW, then DSC0001_1.ARW … (different content under the same name).
        let mut dest = dir.join(&name);
        let (stem, ext) = split_name(&name);
        let mut n = 1;
        while dest.exists() || lib.exists(&dest) {
            dest = dir.join(format!("{stem}_{n}{ext}"));
            n += 1;
        }
        std::fs::rename(tmp, &dest)?;
        if let Some(t) = mtime.and_then(|t| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(t as u64))) {
            let _ = std::fs::File::options().write(true).open(&dest).and_then(|f| f.set_modified(t));
        }
        lib.record(&format!("sync|{hash}"), &dest, size)?;
        lib.remember_hash(&dest, hash)?;
        lib.save_hash_cache()?;
        Ok(FileReply { rel: rel_of(&root, &dest), existed: false })
    }

    /// Flags and edits from the travel machine, already keyed by this library's paths.
    /// The travel machine's choice wins (it's where the photos were last worked on).
    pub fn apply_meta(&mut self, m: &Meta) -> Result<()> {
        let lib = self.lib(m.stream.unwrap_or(Stream::Photos))?;
        let root = lib.root.clone();
        for (rel, flag) in &m.flags {
            let p = root.join(safe_rel(rel)?);
            if p.is_file() {
                library::set_flag(&p, Some(flag))?;
            }
        }
        for (rel, e) in &m.edits {
            let p = root.join(safe_rel(rel)?);
            if p.is_file() {
                crate::develop::save_edit(&p, e)?;
            }
        }
        Ok(())
    }
}

/// Stream an upload into `dir`, hashing as it arrives, then re-read it from disk: only a file
/// whose size and BLAKE3 match on disk is returned. Runs without any lock (uploads overlap).
pub fn stage(body: &mut dyn Read, dir: &Path, rel: &str, hash: &str, size: u64) -> Result<PathBuf> {
    if !is_hash(hash) {
        bail!("{rel}: bad checksum format");
    }
    let tmp = dir.join(format!("{hash}-{}.part", uuid::Uuid::new_v4().simple()));
    let mut body = body.take(size + 1); // never more than announced (+1 to notice a longer body)
    let mut h = blake3::Hasher::new();
    let mut got = 0u64;
    let written = (|| -> Result<()> {
        let mut f = std::io::BufWriter::with_capacity(8 << 20, std::fs::File::create(&tmp)?);
        let mut buf = vec![0u8; 4 << 20];
        loop {
            let n = body.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            f.write_all(&buf[..n])?;
            got += n as u64;
        }
        f.flush()?;
        f.get_ref().sync_all()?;
        Ok(())
    })();
    let fail = |msg: String| -> Result<PathBuf> {
        let _ = std::fs::remove_file(&tmp);
        bail!(msg)
    };
    if let Err(e) = written {
        return fail(format!("{rel}: {e:#}"));
    }
    if got != size || h.finalize().to_hex().as_str() != hash {
        return fail(format!("{rel}: arrived damaged ({got} of {size} bytes)"));
    }
    // Re-read what landed on disk: the copy is verified, not just the transfer.
    if hash_file(&tmp)? != hash {
        return fail(format!("{rel}: verify after write failed"));
    }
    Ok(tmp)
}

/// A relative path from the network, made safe: no absolute paths, no `..`, no drive letters.
fn safe_rel(rel: &str) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for c in rel.split(['/', '\\']) {
        if c.is_empty() || c == "." {
            continue;
        }
        let lower = c.to_ascii_lowercase();
        let stem = lower.split('.').next().unwrap_or("");
        let reserved = ["con", "prn", "aux", "nul"].contains(&stem)
            || ((stem.starts_with("com") || stem.starts_with("lpt")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
        if c == ".."
            || lower == library::STATE_DIR
            || c.ends_with('.')
            || c.ends_with(' ')
            || reserved
            || c.chars().any(|ch| ch.is_control() || "<>:\"|?*".contains(ch))
        {
            bail!("refusing path {rel}");
        }
        out.push(c);
    }
    if out.as_os_str().is_empty() {
        bail!("empty path");
    }
    Ok(out)
}

fn split_name(name: &str) -> (String, String) {
    match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}

/// The day folder for an incoming file: the library's existing folder for that date (any name),
/// else the travel machine's folder name as is.
fn target_dir(lib: &Library, rel: &Path) -> PathBuf {
    let parent = rel.parent().unwrap_or(Path::new(""));
    let comps: Vec<String> = parent.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    // Find the "YYYY-MM-DD…" component; everything up to its date is the layout key.
    if let Some(i) = comps.iter().position(|c| c.len() >= 10 && chrono::NaiveDate::parse_from_str(&c[..10], "%Y-%m-%d").is_ok()) {
        let mut key: PathBuf = comps[..i].iter().collect();
        key.push(&comps[i][..10]);
        let existing = lib.day_dir(&key);
        let base = if existing.is_dir() { existing } else { lib.root.join(comps[..=i].iter().collect::<PathBuf>()) };
        return comps[i + 1..].iter().fold(base, |p, c| p.join(c));
    }
    lib.root.join(parent)
}

// ======================= main machine: the server =======================

/// Pairing: a 6-digit code the main machine shows, valid for 10 minutes.
#[derive(Default)]
pub struct PairWindow {
    pub code: Option<(String, std::time::Instant)>,
    wrong: u32,
}

impl PairWindow {
    pub fn open(&mut self) -> String {
        let n = uuid::Uuid::new_v4().as_u128() % 1_000_000;
        let code = format!("{n:06}");
        self.code = Some((code.clone(), std::time::Instant::now()));
        self.wrong = 0;
        code
    }
    /// The shown code, once. Five wrong guesses close the window (show a new code to retry).
    fn take(&mut self, code: &str) -> bool {
        let ok = self.code.as_ref().is_some_and(|(c, t)| same(c, code) && t.elapsed().as_secs() < 600);
        if ok {
            self.code = None;
        } else if self.code.is_some() {
            self.wrong += 1;
            if self.wrong >= 5 {
                self.code = None;
            }
        }
        ok
    }
}

/// Events the server reports (to the UI).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[ts(export)]
pub enum ServerEvent {
    Paired { name: String },
    Receiving { from: String, rel: String, size: u64 },
    Received { from: String, rel: String, existed: bool },
    Failed { from: String, rel: String, error: String },
    Meta { from: String, flags: usize, edits: usize },
}

/// Serve the main library on the LAN until the process exits. Settings are re-read on each
/// request (pairing adds peers; changing role to non-main makes it refuse).
pub fn serve(pair: Arc<Mutex<PairWindow>>, on_event: Arc<dyn Fn(ServerEvent) + Send + Sync>, ready: impl FnOnce()) -> Result<()> {
    serve_on(port(), Settings::path(), pair, on_event, ready)
}

/// The main library's open libraries, reopened when the folders change or the index is a few
/// minutes old (so files imported here since aren't uploaded again as duplicates).
struct Cached {
    recv: Receiver,
    roots: (Option<PathBuf>, Option<PathBuf>),
    opened: std::time::Instant,
}

/// [`serve`] on a given port with the settings kept at `config` (tests run both ends in one process).
pub fn serve_on(
    port: u16,
    config: PathBuf,
    pair: Arc<Mutex<PairWindow>>,
    on_event: Arc<dyn Fn(ServerEvent) + Send + Sync>,
    ready: impl FnOnce(),
) -> Result<()> {
    let server = Arc::new(tiny_http::Server::http(("0.0.0.0", port)).map_err(|e| anyhow!("can't listen on port {port}: {e}"))?);
    ready(); // listening: now it's safe to advertise
    let recv: Arc<Mutex<Option<Cached>>> = Arc::new(Mutex::new(None));
    let config = Arc::new(config);
    // A fixed pool of request handlers (tiny_http itself still accepts connections on its own threads).
    let workers: Vec<_> = (0..WORKERS)
        .map(|_| {
            let (server, pair, recv, on_event, config) = (server.clone(), pair.clone(), recv.clone(), on_event.clone(), config.clone());
            std::thread::spawn(move || {
                while let Ok(req) = server.recv() {
                    let _ = handle(req, &config, &pair, &recv, &*on_event);
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
    Ok(())
}

fn json<T: Serialize>(v: &T) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    tiny_http::Response::from_data(serde_json::to_vec(v).unwrap_or_default())
        .with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap())
}

fn fail(code: u16, msg: impl std::fmt::Display) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    json(&serde_json::json!({ "error": msg.to_string() })).with_status_code(code)
}

/// Read a JSON body of at most `limit` bytes.
fn read_json<T: for<'de> Deserialize<'de>>(req: &mut tiny_http::Request, limit: u64) -> Result<T> {
    let mut s = String::new();
    req.as_reader().take(limit + 1).read_to_string(&mut s)?;
    if s.len() as u64 > limit {
        bail!("request too large");
    }
    Ok(serde_json::from_str(&s)?)
}

fn handle(
    mut req: tiny_http::Request,
    config: &Path,
    pair: &Mutex<PairWindow>,
    recv: &Mutex<Option<Cached>>,
    on_event: &(dyn Fn(ServerEvent) + Send + Sync),
) -> Result<()> {
    let settings = Settings::load_from(config);
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let q: HashMap<String, String> =
        query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), percent_decode(v))).collect();
    if path == "/v1/hello" {
        return Ok(req.respond(json(&hello(&settings)))?);
    }
    if settings.sync.role != Role::Main {
        return Ok(req.respond(fail(409, "this computer isn't the main library"))?);
    }
    if path == "/v1/pair" && *req.method() == tiny_http::Method::Post {
        let p: PairRequest = read_json(&mut req, 4096)?;
        if !pair.lock().unwrap().take(p.code.trim()) {
            return Ok(req.respond(fail(403, "wrong or expired code"))?);
        }
        let token = nonce();
        let mut s = Settings::load_from(config);
        s.sync.peers.retain(|x| x.id != p.id);
        s.sync.peers.push(Peer { id: p.id.clone(), name: p.name.clone(), token: token.clone(), addr: None });
        s.save_to(config)?;
        on_event(ServerEvent::Paired { name: p.name.clone() });
        return Ok(req.respond(json(&PairReply { id: crate::config::device_id(), name: settings.sync.device_name.clone(), token }))?);
    }
    // The server proves it holds the pairing secret before a travel machine sends its token.
    if path == "/v1/prove" && *req.method() == tiny_http::Method::Post {
        let p: ProveRequest = read_json(&mut req, 4096)?;
        let Some(peer) = settings.sync.peers.iter().find(|x| x.id == p.id && !x.token.is_empty()) else {
            return Ok(req.respond(fail(401, "not paired"))?);
        };
        let mut libraries = HashMap::new();
        for st in [Stream::Photos, Stream::Videos] {
            if let Some(r) = st.root(&settings).filter(|r| r.is_dir()) {
                libraries.insert(format!("{st:?}").to_lowercase(), library::library_id(&r)?);
            }
        }
        let reply = ProveReply { mac: mac(&peer.token, &["server", &p.nonce]), libraries };
        return Ok(req.respond(json(&reply))?);
    }
    // Everything else needs a paired travel machine's token.
    let auth = req.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.as_str().to_string()).unwrap_or_default();
    let Some(peer) = settings.sync.peers.iter().find(|p| !p.token.is_empty() && same(&auth, &format!("Bearer {}", p.token))).cloned()
    else {
        return Ok(req.respond(fail(401, "not paired"))?);
    };
    // The libraries are shared between requests; each call holds them only briefly.
    let roots = (Stream::Photos.root(&settings), Stream::Videos.root(&settings));
    let refresh = path == "/v1/have"; // the start of a push: pick up files imported here since
    let with_recv = |f: &mut dyn FnMut(&mut Receiver) -> Result<()>| -> Result<()> {
        let mut guard = recv.lock().unwrap_or_else(|p| p.into_inner());
        let stale = guard.as_ref().is_none_or(|c| c.roots != roots || (refresh && c.opened.elapsed().as_secs() > 120));
        if stale {
            *guard = None;
            *guard = Some(Cached { recv: Receiver::open(&settings)?, roots: roots.clone(), opened: std::time::Instant::now() });
        }
        f(&mut guard.as_mut().expect("opened above").recv)
    };
    match (req.method().clone(), path) {
        (tiny_http::Method::Post, "/v1/have") => {
            let h: HaveRequest = read_json(&mut req, 64 << 20)?;
            let mut have = None;
            let r = with_recv(&mut |r| {
                have = Some(r.have(h.stream, &h.items)?);
                Ok(())
            });
            match (r, have) {
                (Ok(()), Some(v)) => req.respond(json(&v))?,
                (Err(e), _) => req.respond(fail(500, format!("{e:#}")))?,
                _ => req.respond(fail(500, "no answer"))?,
            }
        }
        (tiny_http::Method::Put, "/v1/file") => {
            let st = match q.get("stream").map(String::as_str) {
                Some("videos") => Stream::Videos,
                _ => Stream::Photos,
            };
            let rel = q.get("rel").cloned().unwrap_or_default();
            let hash = q.get("hash").cloned().unwrap_or_default();
            if !is_hash(&hash) || safe_rel(&rel).is_err() {
                return Ok(req.respond(fail(400, "bad file name or checksum"))?);
            }
            let size: u64 = q.get("size").and_then(|s| s.parse().ok()).unwrap_or(0);
            let mtime: Option<i64> = q.get("mtime").and_then(|s| s.parse().ok());
            on_event(ServerEvent::Receiving { from: peer.name.clone(), rel: rel.clone(), size });
            // Stage outside the lock (the slow part), then file it in under the lock.
            let mut dir = None;
            let res = with_recv(&mut |r| {
                dir = Some(r.incoming_dir(st)?);
                Ok(())
            })
            .and_then(|_| stage(req.as_reader(), dir.as_deref().expect("set above"), &rel, &hash, size))
            .and_then(|tmp| {
                let mut reply = None;
                with_recv(&mut |r| {
                    reply = Some(r.commit(st, &rel, &hash, size, mtime, &tmp)?);
                    Ok(())
                })
                .map(|_| reply.expect("set above"))
            });
            match res {
                Ok(f) => {
                    on_event(ServerEvent::Received { from: peer.name.clone(), rel: f.rel.clone(), existed: f.existed });
                    req.respond(json(&f))?
                }
                Err(e) => {
                    on_event(ServerEvent::Failed { from: peer.name.clone(), rel, error: format!("{e:#}") });
                    req.respond(fail(500, format!("{e:#}")))?
                }
            }
        }
        (tiny_http::Method::Post, "/v1/meta") => {
            let m: Meta = read_json(&mut req, 64 << 20)?;
            match with_recv(&mut |r| r.apply_meta(&m)) {
                Ok(()) => {
                    on_event(ServerEvent::Meta { from: peer.name.clone(), flags: m.flags.len(), edits: m.edits.len() });
                    req.respond(json(&serde_json::json!({})))?
                }
                Err(e) => req.respond(fail(500, format!("{e:#}")))?,
            }
        }
        (tiny_http::Method::Post, "/v1/verify") => {
            let v: VerifyRequest = read_json(&mut req, 64 << 20)?;
            let mut out = Vec::with_capacity(v.items.len());
            for item in &v.items {
                // Each file is re-read from disk under the lock only for its own check.
                let mut ok = false;
                let _ = with_recv(&mut |r| {
                    ok = r.verify(v.stream, item);
                    Ok(())
                });
                let m = mac(&peer.token, &["verify", &v.nonce, &item.main_rel, &item.hash, if ok { "1" } else { "0" }]);
                out.push(Verified { ok, mac: m });
            }
            req.respond(json(&out))?
        }
        _ => req.respond(fail(404, "unknown call"))?,
    }
    Ok(())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn hello(s: &Settings) -> Hello {
    Hello { id: crate::config::device_id(), name: s.sync.device_name.clone(), role: s.sync.role, version: env!("CARGO_PKG_VERSION").into() }
}

// ======================= discovery (Bonjour) =======================

/// Advertise this main library on the LAN. Keep the returned daemon alive.
pub fn advertise(s: &Settings) -> Result<mdns_sd::ServiceDaemon> {
    let d = mdns_sd::ServiceDaemon::new()?;
    let id = crate::config::device_id();
    let host = format!("siftshot-{}.local.", &id[..8]);
    let props = [("id", id.as_str()), ("name", s.sync.device_name.as_str()), ("role", "main")];
    let info = mdns_sd::ServiceInfo::new(SERVICE, &format!("Siftshot on {}", s.sync.device_name), &host, "", port(), &props[..])?
        .enable_addr_auto();
    d.register(info)?;
    Ok(d)
}

/// A main library seen on the network.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub addr: String,
}

/// Look for main libraries for up to `secs` seconds.
pub fn discover(secs: u64) -> Vec<Found> {
    let Ok(d) = mdns_sd::ServiceDaemon::new() else { return vec![] };
    let Ok(rx) = d.browse(SERVICE) else { return vec![] };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    let mut out: Vec<Found> = vec![];
    while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                let id = info.get_property_val_str("id").unwrap_or_default().to_string();
                let name = info.get_property_val_str("name").unwrap_or_default().to_string();
                // Prefer an IPv4 address (simplest for HTTP on a home network).
                let mut addrs: Vec<String> = info.get_addresses().iter().map(|a| a.to_string()).collect();
                addrs.sort_by_key(|a| a.contains(':'));
                if let Some(a) = addrs.first() {
                    let addr = if a.contains(':') { format!("[{a}]:{}", info.get_port()) } else { format!("{a}:{}", info.get_port()) };
                    if !out.iter().any(|f| f.id == id) {
                        out.push(Found { id, name, addr });
                    }
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = d.shutdown();
    out
}

// ======================= travel machine: sending =======================

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(None)
        .timeout_connect(Some(std::time::Duration::from_secs(5)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(120)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn check<T: for<'de> Deserialize<'de>>(mut r: ureq::http::Response<ureq::Body>) -> Result<T> {
    let status = r.status();
    let body = r.body_mut().with_config().limit(256 << 20).read_to_string()?;
    if !status.is_success() {
        let msg = serde_json::from_str::<serde_json::Value>(&body).ok().and_then(|v| v["error"].as_str().map(String::from)).unwrap_or(body);
        bail!("{msg}");
    }
    Ok(serde_json::from_str(&body)?)
}

pub fn get_hello(addr: &str) -> Result<Hello> {
    check(agent().get(&format!("http://{addr}/v1/hello")).call()?)
}

/// Pair with a main library using the code it shows. Saves it as this machine's main library.
pub fn pair(addr: &str, code: &str) -> Result<Peer> {
    let mut s = Settings::load();
    let peer = pair_settings(addr, code, &mut s)?;
    s.save()?;
    Ok(peer)
}

/// [`pair`] into the given settings, without saving them.
pub fn pair_settings(addr: &str, code: &str, s: &mut Settings) -> Result<Peer> {
    let req = PairRequest { code: code.trim().into(), id: crate::config::device_id(), name: s.sync.device_name.clone() };
    let r: PairReply = check(agent().post(&format!("http://{addr}/v1/pair")).send_json(&req)?)?;
    let peer = Peer { id: r.id, name: r.name, token: r.token, addr: Some(addr.into()) };
    s.sync.peers = vec![peer.clone()];
    s.sync.role = Role::Travel;
    Ok(peer)
}

/// Where the paired main library is now: Bonjour first (addresses change), else the last address.
pub fn locate(peer: &Peer) -> Option<String> {
    // Only an address that proves it holds our pairing secret counts (ids are public).
    let found = discover(3).into_iter().filter(|f| f.id == peer.id).map(|f| f.addr);
    found.chain(peer.addr.clone()).find(|a| prove(a, peer).is_ok())
}

/// Make the main library prove it holds the pairing secret (a MAC over a fresh nonce), before
/// any token or file goes to it. Returns its library storage ids.
pub fn prove(addr: &str, peer: &Peer) -> Result<HashMap<String, String>> {
    let n = nonce();
    let req = ProveRequest { id: crate::config::device_id(), nonce: n.clone() };
    let r: ProveReply = check(agent().post(&format!("http://{addr}/v1/prove")).send_json(&req)?)?;
    if !same(&r.mac, &mac(&peer.token, &["server", &n])) {
        bail!("{addr} isn't {} (it couldn't prove it was paired with this computer)", peer.name);
    }
    Ok(r.libraries)
}

/// One file the travel machine has, and what happened to it.
#[derive(Debug, Clone, Serialize)]
pub struct Sent {
    pub stream: Stream,
    /// Path in this (travel) library, relative and absolute.
    pub rel: String,
    pub path: PathBuf,
    /// Content checksum (BLAKE3) when sent.
    pub hash: String,
    /// Path in the main library.
    pub main_rel: String,
    pub size: u64,
    /// The main library already had it (identical content).
    pub existed: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report {
    pub main: String,
    pub sent: Vec<Sent>,
    pub failed: Vec<(String, String)>,
    pub bytes_sent: u64,
}

impl Report {
    /// Bytes this machine could free (everything the main library verifiably has).
    pub fn freeable(&self) -> u64 {
        self.sent.iter().map(|s| s.size).sum()
    }
}

/// Progress: (files done, files total, bytes done, bytes total, current file).
pub type Progress<'a> = &'a mut dyn FnMut(usize, usize, u64, u64, &str);

/// Send everything the main library lacks; returns what it now verifiably has.
pub fn push(addr: &str, peer: &Peer, s: &Settings, progress: Progress, cancel: &std::sync::atomic::AtomicBool) -> Result<Report> {
    let a = agent();
    // The server proves itself before our token is sent, and mustn't be our own storage.
    let theirs = prove(addr, peer)?;
    for st in [Stream::Photos, Stream::Videos] {
        if let Some(root) = st.root(s).filter(|r| r.is_dir()) {
            let mine = library::library_id(&root)?;
            if theirs.values().any(|t| *t == mine) {
                bail!(
                    "this computer's {} library and {}'s are the same storage (a shared or synced folder): nothing to send, and freeing space would delete the only copy",
                    format!("{st:?}").to_lowercase(),
                    peer.name
                );
            }
        }
    }
    let auth = format!("Bearer {}", peer.token);
    let mut rep = Report { main: peer.name.clone(), ..Default::default() };
    // 1. What we have, by content.
    let mut todo: Vec<(Stream, PathBuf, PathBuf, String, u64)> = vec![]; // stream, root, file, hash, size
    for st in [Stream::Photos, Stream::Videos] {
        let Some(root) = st.root(s) else { continue };
        if !root.is_dir() {
            continue;
        }
        let mut lib = Library::open(&root, &[])?;
        let files = media_files(&root);
        let n = files.len();
        for (i, f) in files.into_iter().enumerate() {
            progress(i, n, 0, 0, &format!("Checking {}", f.file_name().unwrap_or_default().to_string_lossy()));
            let size = std::fs::metadata(&f)?.len();
            let h = lib.library_hash(&f)?;
            todo.push((st, root.clone(), f, h, size));
        }
        lib.save_hash_cache()?;
    }
    // 2. Which of those the main library already has.
    let mut where_: Vec<Option<String>> = vec![None; todo.len()];
    for st in [Stream::Photos, Stream::Videos] {
        let idx: Vec<usize> = (0..todo.len()).filter(|&i| todo[i].0 == st).collect();
        for chunk in idx.chunks(2000) {
            let req = HaveRequest { stream: st, items: chunk.iter().map(|&i| (todo[i].3.clone(), todo[i].4)).collect() };
            let have: Vec<Option<String>> =
                check(a.post(&format!("http://{addr}/v1/have")).header("Authorization", &auth).send_json(&req)?)?;
            for (&i, h) in chunk.iter().zip(have) {
                where_[i] = h;
            }
        }
    }
    // 3. Send the rest, one file at a time, streamed.
    let total_bytes: u64 = todo.iter().zip(&where_).filter(|(_, w)| w.is_none()).map(|(t, _)| t.4).sum();
    let total = todo.len();
    let mut done_bytes = 0u64;
    for (i, ((st, root, f, hash, size), have)) in todo.iter().zip(where_).enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let rel = rel_of(root, f);
        if let Some(main_rel) = have {
            rep.sent.push(Sent { stream: *st, rel, path: f.clone(), hash: hash.clone(), main_rel, size: *size, existed: true });
            continue;
        }
        progress(i, total, done_bytes, total_bytes, &rel);
        let mtime = std::fs::metadata(f)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        let url = format!(
            "http://{addr}/v1/file?stream={}&rel={}&hash={hash}&size={size}{}",
            if *st == Stream::Videos { "videos" } else { "photos" },
            percent_encode(&rel),
            mtime.map(|t| format!("&mtime={t}")).unwrap_or_default()
        );
        let file = std::fs::File::open(f)?;
        let res = a
            .put(&url)
            .header("Authorization", &auth)
            .header("Content-Length", &size.to_string())
            .send(ureq::SendBody::from_owned_reader(std::io::BufReader::with_capacity(4 << 20, file)))
            .map_err(anyhow::Error::from)
            .and_then(check::<FileReply>);
        match res {
            Ok(r) => {
                done_bytes += size;
                rep.bytes_sent += if r.existed { 0 } else { *size };
                rep.sent.push(Sent {
                    stream: *st,
                    rel,
                    path: f.clone(),
                    hash: hash.clone(),
                    main_rel: r.rel,
                    size: *size,
                    existed: r.existed,
                });
            }
            Err(e) => rep.failed.push((rel, format!("{e:#}"))),
        }
        progress(i + 1, total, done_bytes, total_bytes, "");
    }
    // 4. Flags and edits, keyed by where each photo now lives in the main library.
    for st in [Stream::Photos, Stream::Videos] {
        let Some(root) = st.root(s) else { continue };
        let flags = library::load_flags(&root);
        let edits = crate::develop::load_edits(&root);
        let mut m = Meta { stream: Some(st), ..Default::default() };
        for x in rep.sent.iter().filter(|x| x.stream == st) {
            if let Some(f) = flags.get(&x.rel) {
                m.flags.insert(x.main_rel.clone(), f.clone());
            }
            if let Some(e) = edits.get(&x.rel) {
                m.edits.insert(x.main_rel.clone(), e.clone());
            }
        }
        if !m.flags.is_empty() || !m.edits.is_empty() {
            let _: serde_json::Value = check(a.post(&format!("http://{addr}/v1/meta")).header("Authorization", &auth).send_json(&m)?)?;
        }
    }
    Ok(rep)
}

/// Every photo/video file in a library (not its `.siftshot` state).
pub fn media_files(root: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !library::skip_dir(e))
        .flatten()
        .filter(|e| e.file_type().is_file() && classify(e.path()).is_some())
        .map(|e| e.into_path())
        .collect();
    v.sort();
    v
}

/// After a sync, free this machine's copies the main library has, per `keep`. A file is deleted only
/// if (1) the main library, which must prove it holds the pairing secret, re-reads that exact content
/// from its disk right now and signs the answer, and (2) the local file still has the content that was
/// sent. Flags/edits for freed files are dropped here (they live on the main library now); the import
/// ledger stays, so the same card is never imported twice. Returns (files, bytes) freed.
pub fn free(addr: &str, peer: &Peer, rep: &Report, keep: Keep, keep_days: u32) -> Result<(usize, u64)> {
    if keep == Keep::All {
        return Ok((0, 0));
    }
    let cutoff = chrono::Local::now().date_naive() - chrono::Duration::days(keep_days as i64);
    let candidates: Vec<&Sent> = rep
        .sent
        .iter()
        .filter(|x| {
            keep != Keep::Recent
                || !x
                    .rel
                    .split('/')
                    .find_map(|c| c.get(..10).and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()))
                    .is_some_and(|d| d >= cutoff)
        })
        .collect();
    // (2) first: local content unchanged since it was sent (re-hashed now, no cache).
    let local: Vec<&Sent> = candidates.into_iter().filter(|x| hash_file(&x.path).is_ok_and(|h| h == x.hash)).collect();
    // (1) the main library confirms each file, signed.
    prove(addr, peer)?;
    let a = agent();
    let auth = format!("Bearer {}", peer.token);
    let mut confirmed: Vec<&Sent> = vec![];
    for st in [Stream::Photos, Stream::Videos] {
        let group: Vec<&Sent> = local.iter().copied().filter(|x| x.stream == st).collect();
        for chunk in group.chunks(500) {
            let n = nonce();
            let req = VerifyRequest {
                stream: st,
                nonce: n.clone(),
                items: chunk.iter().map(|x| VerifyItem { main_rel: x.main_rel.clone(), hash: x.hash.clone(), size: x.size }).collect(),
            };
            let got: Vec<Verified> = check(a.post(&format!("http://{addr}/v1/verify")).header("Authorization", &auth).send_json(&req)?)?;
            if got.len() != chunk.len() {
                bail!("{} answered for {} of {} files", peer.name, got.len(), chunk.len());
            }
            for (x, v) in chunk.iter().zip(got) {
                let expect = mac(&peer.token, &["verify", &n, &x.main_rel, &x.hash, if v.ok { "1" } else { "0" }]);
                if !same(&v.mac, &expect) {
                    bail!("{}'s confirmation didn't check out; nothing was freed", peer.name);
                }
                if v.ok {
                    confirmed.push(x);
                }
            }
        }
    }
    let (mut n, mut bytes) = (0, 0);
    let mut by_root: HashMap<PathBuf, Vec<&Sent>> = HashMap::new();
    for x in confirmed {
        let root = x.path.ancestors().find(|a| a.join(library::STATE_DIR).is_dir()).map(Path::to_path_buf).unwrap_or_default();
        by_root.entry(root).or_default().push(x);
    }
    for (root, files) in by_root {
        let mut dirs = std::collections::BTreeSet::new();
        let mut flags = library::load_flags(&root);
        let mut edits = crate::develop::load_edits(&root);
        for x in files {
            std::fs::remove_file(&x.path).with_context(|| format!("removing {}", x.path.display()))?;
            flags.remove(&x.rel);
            edits.remove(&x.rel);
            if let Some(d) = x.path.parent() {
                dirs.insert(d.to_path_buf());
            }
            n += 1;
            bytes += x.size;
        }
        if root.as_os_str().is_empty() {
            continue;
        }
        let state = root.join(library::STATE_DIR);
        std::fs::write(state.join("flags.json"), serde_json::to_vec_pretty(&flags)?)?;
        std::fs::write(crate::develop::edits_path(&root), serde_json::to_vec_pretty(&edits)?)?;
        // Remove folders left empty (deepest first), never the library root.
        for d in dirs.iter().rev() {
            let mut cur = d.clone();
            while cur != root && cur.starts_with(&root) && std::fs::remove_dir(&cur).is_ok() {
                cur = match cur.parent() {
                    Some(p) => p.to_path_buf(),
                    None => break,
                };
            }
        }
    }
    Ok((n, bytes))
}
