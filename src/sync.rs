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
//! Wire protocol: HTTP/1.1 on port [`PORT`], JSON, one request per connection.
//!
//! | Call | Body | Reply |
//! |---|---|---|
//! | `GET /v2/hello` | – | [`Hello`] (public, unsigned) |
//! | `POST /v2/pair/start` | [`PairStart`]: a SPAKE2 message keyed by the 6-digit code | [`PairOffer`]: the server's SPAKE2 message, the new secret sealed under the shared key, a key confirmation |
//! | `POST /v2/pair/finish` | [`PairFinish`]: the client's key confirmation | `{}` (signed with the new secret) |
//! | `POST /v2/prove` | `{}` | [`ProveReply`]: the main library's storage ids |
//! | `POST /v2/have` | [`HaveRequest`]: stream + (hash, size) list | for each: the main library's path, or null |
//! | `PUT /v2/file?stream&rel&hash&size&mtime` | file bytes | [`FileReply`]: where it landed |
//! | `POST /v2/meta` | [`Meta`]: each photo's whole record (`records`: flags, stars, labels, keywords, IPTC, edit, with change times and clears) keyed by main-library paths, and `state`: every other registered per-photo store that travels (`photo_state`: AI index, clip thumbnails, faces and names when both computers allow) | [`MetaReply`]: what was kept because the main library's change is newer |
//! | `POST /v2/verify` | [`VerifyRequest`]: files and their current records | for each: re-read from disk now, ok? and does the main library hold that record (or newer)? |
//!
//! Pairing is a PAKE (SPAKE2 over Ed25519, keyed by the code): someone watching the exchange
//! learns nothing that lets them test codes offline, every attempt (right or wrong) counts against
//! five per code, and the pairing secret only ever travels sealed under the PAKE key. After
//! pairing the secret never crosses the network: every call except `hello` and pairing is signed
//! by the travel machine (its id, the time, a fresh nonce, and a MAC over method, path and query,
//! time, nonce and a hash of the body; for an upload the announced path, size and hash are in the
//! query and the server checks the content against them). The server refuses unknown ids, bad
//! MACs, clocks more than 5 minutes off and replayed nonces, and signs every answer (a MAC over
//! the request's nonce, the status and the body). The travel machine trusts no unsigned or
//! badly-signed answer, so a device on the LAN posing as the main library (Bonjour isn't
//! authenticated) can at most relay calls unchanged to the real one. It refuses to sync with
//! its own storage or overlapping libraries (library ids), and frees a file only if the main
//! library re-read that exact content from disk just now and the local file still hashes the same.
//!
//! Not encrypted: file contents, names, flags and edits travel in the clear on the LAN, so
//! anyone on the network can read photos in transit (but not forge or alter what is trusted).

use crate::config::{Keep, Peer, Role, Settings};
use crate::library::{self, Library, hash_file};
use crate::media::classify;
use crate::photo_state::PhotoStore as _;
use crate::records::{self, Record, Records};
use anyhow::{Result, anyhow, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PORT: u16 = 47821;

/// The port to serve on: [`PORT`], or `SIFTSHOT_SYNC_PORT` (tests, or a second instance).
pub fn port() -> u16 {
    std::env::var("SIFTSHOT_SYNC_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT)
}
pub const SERVICE: &str = "_siftshot._tcp.local.";
/// Connections served at once (uploads stream in parallel; filing them into the library is
/// serialised). More wait to be accepted until one finishes or times out.
pub const MAX_CONNECTIONS: usize = 8;
/// A connection that sends or takes nothing for this long is dropped (a Wi-Fi drop mid-upload,
/// or a client that connects and stalls), so it can't hold a slot forever.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Signed requests more than this far from the server's clock are refused (and nonces are
/// remembered for twice as long, so a request can't be replayed).
const MAX_CLOCK_SKEW: u64 = 300;
/// Nonces remembered at most (pruned as they age out; past this, signed requests wait).
const MAX_SEEN: usize = 200_000;
/// Default wait for an answer; calls that re-hash files on the server wait longer (see [`wait_for`]).
const RESPONSE_WAIT: Duration = Duration::from_secs(120);
/// Pairing attempts per code (the server can't tell a wrong guess: every attempt counts).
const PAIR_TRIES: u32 = 5;
const PAIR_IDENTITY: &[u8] = b"siftshot pair v2";
/// The body hash signed for an upload (its content is checked against the announced hash instead).
const STREAMED: &str = "streamed";
const H_ID: &str = "x-siftshot-id";
const H_TIME: &str = "x-siftshot-time";
const H_NONCE: &str = "x-siftshot-nonce";
const H_MAC: &str = "x-siftshot-mac";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, specta::Type)]
#[serde(rename_all = "lowercase")]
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
    fn backup(self, s: &Settings) -> Option<PathBuf> {
        match self {
            Stream::Photos => s.photos.backup.clone(),
            Stream::Videos => s.videos.backup.clone(),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Stream::Photos => "photos",
            Stream::Videos => "videos",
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

/// Travel machine → main: who I am, and my SPAKE2 message (hex).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairStart {
    pub id: String,
    pub name: String,
    pub msg: String,
}

/// Main → travel machine: its SPAKE2 message, the pairing secret sealed under the PAKE key,
/// and a MAC proving it derived the same key (it knew the code).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairOffer {
    pub session: String,
    pub id: String,
    pub name: String,
    pub msg: String,
    pub sealed: String,
    pub confirm: String,
}

/// Travel machine → main: proof it derived the same key; only then is the pairing saved.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairFinish {
    pub session: String,
    pub confirm: String,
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
    /// The main library's backup drive didn't take a copy (why); `None`: backed up, or no backup set.
    #[serde(default)]
    pub backup_error: Option<String>,
}

/// Per-photo records (everything in [`crate::records`]), keyed by main-library paths.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Meta {
    pub stream: Option<Stream>,
    pub photos: HashMap<String, Record>,
    /// Every other registered per-photo store that travels (`photo_state`: the AI index, clip
    /// thumbnails, and faces with names only when both computers let names travel), keyed like
    /// `photos`. Taken in only where the main library has nothing for that photo yet.
    #[serde(default)]
    pub state: HashMap<String, crate::photo_state::Bundle>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MetaReply {
    /// Photos whose record the main library now holds as sent.
    pub applied: usize,
    /// (main path, kind): the main library's own change was newer, so it kept its value (logged in
    /// its `.siftshot/sync-log.tsv`).
    pub kept: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProveReply {
    /// The main library's storage ids per stream (see `library::library_id`).
    pub libraries: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyItem {
    pub main_rel: String,
    pub hash: String,
    pub size: u64,
    /// The travel machine's current record for this photo: freeing it must not lose any of it.
    #[serde(default)]
    pub record: Option<Record>,
}

/// The main library's answer for one file it was asked to confirm.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Verdict {
    /// The file is there, re-read from disk now, with exactly this content.
    pub file: bool,
    /// It holds the photo's record as sent (or a newer change of its own).
    pub meta: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyRequest {
    pub stream: Stream,
    pub items: Vec<VerifyItem>,
}

// ======================= keys and signatures =======================

/// Keys derived from a pairing secret (which itself never crosses the network after pairing).
#[derive(Clone)]
struct Keys {
    req: [u8; 32],
    resp: [u8; 32],
}

impl Keys {
    fn new(secret: &str) -> Keys {
        Keys {
            req: blake3::derive_key("siftshot sync v2 request signature", secret.as_bytes()),
            resp: blake3::derive_key("siftshot sync v2 response signature", secret.as_bytes()),
        }
    }
}

/// A MAC over length-prefixed parts.
fn mac(key: &[u8; 32], parts: &[&[u8]]) -> String {
    let mut h = blake3::Hasher::new_keyed(key);
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().to_hex().to_string()
}

fn request_mac(k: &Keys, method: &str, target: &str, time: &str, nonce: &str, body_hash: &str) -> String {
    mac(&k.req, &[b"request", method.as_bytes(), target.as_bytes(), time.as_bytes(), nonce.as_bytes(), body_hash.as_bytes()])
}

fn response_mac(k: &Keys, nonce: &str, status: u16, body: &[u8]) -> String {
    mac(&k.resp, &[b"response", nonce.as_bytes(), status.to_string().as_bytes(), blake3::hash(body).as_bytes()])
}

fn body_hash(b: &[u8]) -> String {
    blake3::hash(b).to_hex().to_string()
}

/// Constant-time string equality (MACs).
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// 32 bytes from the OS random source (two v4 UUIDs, 244 random bits, hashed together).
fn random32() -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(uuid::Uuid::new_v4().as_bytes());
    h.update(uuid::Uuid::new_v4().as_bytes());
    *h.finalize().as_bytes()
}

fn nonce() -> String {
    hex(&random32()[..16])
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("bad hex");
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(Into::into)).collect()
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn is_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// How long to wait for an answer that needs `bytes` re-read on the server (at a slow 20 MB/s).
fn wait_for(bytes: u64) -> Duration {
    RESPONSE_WAIT + Duration::from_secs(bytes / (20 << 20))
}

/// Pairing keys from the SPAKE2 shared key.
struct PairKeys {
    seal: [u8; 32],
    server: [u8; 32],
    client: [u8; 32],
}

impl PairKeys {
    fn new(k: &[u8]) -> PairKeys {
        PairKeys {
            seal: blake3::derive_key("siftshot pair v2 seal", k),
            server: blake3::derive_key("siftshot pair v2 server confirm", k),
            client: blake3::derive_key("siftshot pair v2 client confirm", k),
        }
    }
    /// The secret XOR a keystream bound to the session (sealing and unsealing are the same).
    fn seal(&self, session: &str, secret: &[u8]) -> Vec<u8> {
        let mut ks = vec![0u8; secret.len()];
        blake3::Hasher::new_keyed(&self.seal).update(session.as_bytes()).finalize_xof().fill(&mut ks);
        secret.iter().zip(ks).map(|(a, b)| a ^ b).collect()
    }
}

/// Everything both sides said during pairing, hashed (the key confirmations cover it all).
fn transcript(start: &PairStart, o: &PairOffer) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    for p in [&start.id, &start.name, &start.msg, &o.session, &o.id, &o.name, &o.msg, &o.sealed] {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p.as_bytes());
    }
    *h.finalize().as_bytes()
}

fn spake(code: &str) -> (Spake2<Ed25519Group>, Vec<u8>) {
    Spake2::<Ed25519Group>::start_symmetric(&Password::new(code.trim().as_bytes()), &Identity::new(PAIR_IDENTITY))
}

// ======================= main machine: receiving =======================

/// A library folder that is really there: it exists and either has siftshot state or holds
/// something. An empty folder is an unmounted mount point (Linux) or a folder recreated after
/// the drive was unplugged (macOS `/Volumes/…`), and must never be written into or trusted.
pub fn usable_root(r: &Path) -> bool {
    r.is_dir()
        && (r.join(library::STATE_DIR).is_dir()
            || std::fs::read_dir(r).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| !e.file_name().to_string_lossy().starts_with('.')))))
}

/// A library's storage id, if it has one (never creates it).
fn read_library_id(root: &Path) -> Option<String> {
    std::fs::read_to_string(root.join(library::STATE_DIR).join("library-id")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Is any folder from `root` (exclusive) down to `dir` (inclusive) a siftshot library of its own?
fn nested_between(root: &Path, dir: &Path) -> bool {
    dir.ancestors().take_while(|a| *a != root && a.starts_with(root)).any(|a| a.join(library::STATE_DIR).exists())
}

/// The main machine's side: its libraries, opened once and kept current as files arrive.
pub struct Receiver {
    /// Each available library with the storage id it had when opened.
    libs: HashMap<Stream, (Library, String)>,
    /// This computer's name and its library folders (for errors a travel machine shows).
    name: String,
    roots: HashMap<Stream, PathBuf>,
    /// Each stream's backup folder (imports' backup drive): received files are mirrored there.
    backups: HashMap<Stream, PathBuf>,
    /// What this computer takes in besides records (faces only when it lets names travel).
    carry: crate::photo_state::Carry,
}

impl Receiver {
    /// Open the libraries that are really there (see [`usable_root`]). A missing or empty library
    /// folder is never created here: that stream is unavailable until the drive is back.
    pub fn open(s: &Settings) -> Result<Receiver> {
        let mut libs = HashMap::new();
        let mut roots = HashMap::new();
        let mut backups = HashMap::new();
        for st in [Stream::Photos, Stream::Videos] {
            let Some(r) = st.root(s) else { continue };
            roots.insert(st, r.clone());
            if let Some(b) = st.backup(s) {
                backups.insert(st, b);
            }
            if !usable_root(&r) {
                continue;
            }
            let state = r.join(library::STATE_DIR);
            if !state.is_dir() {
                std::fs::create_dir(&state)?; // the root exists and holds files: a real library
            }
            let id = library::library_id(&r)?;
            libs.insert(st, (Library::open(&r, &[])?, id));
        }
        let name = s.sync.device_name.clone();
        if libs.is_empty() {
            let where_: Vec<String> = roots.values().map(|r| r.display().to_string()).collect();
            bail!(
                "{name}'s library drive isn't plugged in ({}). Plug it in on {name}, then send again; nothing was sent or deleted",
                if where_.is_empty() { "no library folder is set there".to_string() } else { where_.join(", ") }
            );
        }
        Ok(Receiver { libs, name, roots, backups, carry: crate::photo_state::Carry::sync(s) })
    }

    /// The stream's library, if it is still the one that was opened (same folder, same id).
    fn lib(&mut self, st: Stream) -> Result<&mut Library> {
        let (name, at) = (&self.name, self.roots.get(&st).map(|r| format!(" ({})", r.display())).unwrap_or_default());
        let (lib, id) = self.libs.get_mut(&st).ok_or_else(|| {
            anyhow!(
                "{name}'s {} drive{at} isn't plugged in, so its {} wait here. Plug it in on {name} and send again",
                st.name(),
                st.name()
            )
        })?;
        if !lib.root.is_dir() || read_library_id(&lib.root).as_deref() != Some(id.as_str()) {
            bail!("{name}'s {} drive{at} was unplugged, so its {} wait here. Plug it in on {name} and send again", st.name(), st.name());
        }
        Ok(lib)
    }

    /// Re-read a file from disk now (no cache) and say whether it is exactly this content.
    pub fn verify(&mut self, st: Stream, item: &VerifyItem) -> Verdict {
        let no = Verdict { file: false, meta: false };
        let Ok(lib) = self.lib(st) else { return no };
        let Ok(rel) = safe_rel(&item.main_rel) else { return no };
        let p = lib.root.join(rel);
        if p.parent().is_none_or(|d| nested_between(&lib.root, d)) {
            return no; // inside another library (e.g. the travel machine's own, on a shared drive)
        }
        let file = std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == item.size) && hash_file(&p).is_ok_and(|h| h == item.hash);
        let meta = match &item.record {
            None => true,
            Some(r) => Records::load(&lib.root).confirms(&rel_of(&lib.root, &p), r),
        };
        Verdict { file, meta }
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
    /// ("2026/2026-11-21 Beach Wedding/C2180.MP4"): same day folder here (an existing one
    /// for that date wins, even if renamed), same name unless that's taken by other content.
    pub fn receive(&mut self, st: Stream, rel: &str, hash: &str, size: u64, mtime: Option<i64>, body: &mut dyn Read) -> Result<FileReply> {
        let tmp = stage(body, &self.incoming_dir(st)?, rel, hash, size)?;
        self.commit(st, rel, hash, size, mtime, &tmp)
    }

    /// Where uploads for a stream are staged (inside its library's existing `.siftshot`, so the
    /// final move is a rename). Never creates anything above that.
    pub fn incoming_dir(&mut self, st: Stream) -> Result<PathBuf> {
        let d = self.lib(st)?.root.join(library::STATE_DIR).join("incoming");
        match std::fs::create_dir(&d) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e.into()),
            _ => Ok(d),
        }
    }

    /// File a staged, verified upload into the library (quick: a rename plus bookkeeping).
    pub fn commit(&mut self, st: Stream, rel: &str, hash: &str, size: u64, mtime: Option<i64>, tmp: &Path) -> Result<FileReply> {
        let lib = match self.lib(st) {
            Ok(l) => l,
            Err(e) => {
                let _ = std::fs::remove_file(tmp);
                return Err(e);
            }
        };
        let root = lib.root.clone();
        if let Some(p) = lib.find_by_hash(hash, size)? {
            let _ = std::fs::remove_file(tmp); // another upload of the same content won the race
            return Ok(FileReply { rel: rel_of(&root, &p), existed: true, backup_error: None });
        }
        let rel_path = safe_rel(rel)?;
        let name = rel_path.file_name().ok_or_else(|| anyhow!("no file name in {rel}"))?.to_string_lossy().into_owned();
        let dir = target_dir(lib, &rel_path);
        if nested_between(&root, &dir) {
            let _ = std::fs::remove_file(tmp);
            bail!("{rel}: that folder is another siftshot library inside this one");
        }
        std::fs::create_dir_all(&dir)?;
        // A Lightroom sidecar edited after an earlier send: it belongs to its photo, never a
        // `DSC1_1.xmp` orphan. The newer one (by `xmp:MetadataDate`, else file time) takes the
        // photo's sidecar name; the other is kept in `.siftshot/replaced-sidecars/`.
        if ext_is_xmp(&name) && dir.join(&name).is_file() {
            let existing = dir.join(&name);
            let keep_dir = root.join(library::STATE_DIR).join("replaced-sidecars").join(rel_path.parent().unwrap_or(Path::new("")));
            std::fs::create_dir_all(&keep_dir)?;
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            let incoming_newer = sidecar_time(tmp, mtime) > sidecar_time(&existing, None);
            let (stem, _) = split_name(&name);
            let dest_rel = rel_of(&root, &existing);
            if incoming_newer {
                std::fs::rename(&existing, keep_dir.join(format!("{stem}.{stamp}.xmp")))?;
                std::fs::rename(tmp, &existing)?;
                lib.remember_hash(&existing, hash)?;
                lib.save_hash_cache()?;
            } else {
                std::fs::rename(tmp, keep_dir.join(format!("{stem}.{stamp}.from-travel.xmp")))?;
            }
            return Ok(FileReply { rel: dest_rel, existed: !incoming_newer, backup_error: None });
        }
        // Free name: DSC0001.ARW, then DSC0001_1.ARW … (different content under the same name).
        let mut dest = dir.join(&name);
        let (stem, ext) = split_name(&name);
        let mut n = 1;
        while dest.exists() || lib.exists(&dest) {
            dest = dir.join(format!("{stem}_{n}{ext}"));
            n += 1;
        }
        std::fs::rename(tmp, &dest)?;
        if let Some(t) = mtime.and_then(|t| UNIX_EPOCH.checked_add(Duration::from_secs(t as u64))) {
            let _ = std::fs::File::options().write(true).open(&dest).and_then(|f| f.set_modified(t));
        }
        lib.record(&format!("sync|{hash}"), &dest, size)?;
        lib.remember_hash(&dest, hash)?;
        lib.save_hash_cache()?;
        let rel = rel_of(&root, &dest);
        // The backup drive gets its copy too, as imports do (verified); a missing drive is never
        // recreated, and a failed backup doesn't undo the received file.
        let backup_error = self.backups.get(&st).and_then(|b| backup_received(&dest, b, &rel, hash).err()).map(|e| format!("{e:#}"));
        Ok(FileReply { rel, existed: false, backup_error })
    }

    /// Photo records from a travel machine, already keyed by this library's paths: kind by kind,
    /// the newer change wins (a cleared flag clears it here too); when this library's own change
    /// is newer it is kept, and every replaced or kept value is logged in `.siftshot/sync-log.tsv`.
    pub fn apply_meta(&mut self, m: &Meta, from: &str) -> Result<MetaReply> {
        let lib = self.lib(m.stream.unwrap_or(Stream::Photos))?;
        let root = lib.root.clone();
        let file = |rel: &str| {
            let p = root.join(safe_rel(rel).ok()?);
            (p.is_file() && p.parent().is_some_and(|d| !nested_between(&root, d))).then_some(p)
        };
        let mut recs = Records::load(&root);
        let mut out = MetaReply::default();
        let mut log = String::new();
        let mut changed: Vec<(PathBuf, Vec<String>)> = vec![];
        let when = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        for (rel, r) in &m.photos {
            let Some(p) = file(rel) else { continue };
            let rel = rel_of(&root, &p);
            let mut applied = vec![];
            for (kind, o, mine, theirs) in recs.merge(&rel, r)? {
                let line = |what: &str| format!("{when}\t{from}\t{rel}\t{kind}\t{what}\t{mine}\t{theirs}\n");
                match o {
                    records::Outcome::Applied => {
                        if !mine.is_null() {
                            log += &line("replaced");
                        }
                        applied.push(kind);
                    }
                    records::Outcome::KeptMine => {
                        log += &line("kept this computer's (newer)");
                        out.kept.push((rel.clone(), kind));
                    }
                    records::Outcome::Same => {}
                }
            }
            out.applied += 1;
            if !applied.is_empty() {
                changed.push((p, applied));
            }
        }
        recs.save()?;
        // The other registered stores (records came above, with their log).
        let bundles: std::collections::BTreeMap<crate::relpath::RelPath, crate::photo_state::Bundle> = m
            .state
            .iter()
            .filter_map(|(rel, b)| {
                let p = file(rel)?;
                let mut b = b.clone();
                b.remove(crate::photo_state::Records.name());
                Some((crate::relpath::RelPath::from_abs(&root, &p)?, b))
            })
            .collect();
        if !bundles.is_empty() {
            let got = crate::photo_state::import(&root, &bundles, self.carry);
            for e in got.errors {
                log += &format!("{when}\t{from}\t\tstate\tnot taken in: {}\t\t\n", e.replace(['\t', '\n'], " "));
            }
        }
        if !log.is_empty() {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(root.join(library::STATE_DIR).join("sync-log.tsv"))?;
            f.write_all(log.as_bytes())?;
        }
        for (p, kinds) in changed {
            crate::xmp::after_change(&p, records::force_for(kinds.iter().map(String::as_str)));
        }
        Ok(out)
    }
}

/// Mirror a received file into the backup folder at the same relative path, verified by hash.
fn backup_received(file: &Path, backup_root: &Path, rel: &str, hash: &str) -> Result<()> {
    if !usable_root(backup_root) {
        bail!("the backup drive ({}) isn't plugged in", backup_root.display());
    }
    let dest = backup_root.join(safe_rel(rel)?);
    if dest.exists() {
        if hash_file(&dest)? == hash {
            return Ok(());
        }
        bail!("{} already exists on the backup drive with other content", dest.display());
    }
    std::fs::create_dir_all(dest.parent().unwrap_or(backup_root))?;
    let tmp = dest.with_file_name(format!(".{}.siftshot-part", dest.file_name().unwrap_or_default().to_string_lossy()));
    std::fs::copy(file, &tmp)?;
    std::fs::File::options().write(true).open(&tmp)?.sync_all()?;
    if hash_file(&tmp)? != hash {
        let _ = std::fs::remove_file(&tmp);
        bail!("the backup copy of {rel} didn't verify");
    }
    std::fs::rename(&tmp, &dest)?;
    Ok(())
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
    if !hash_file(&tmp).is_ok_and(|h| h == hash) {
        return fail(format!("{rel}: verify after write failed"));
    }
    Ok(tmp)
}

/// One path component made safe on every OS: characters Windows forbids become `_`, trailing
/// dots and spaces go, and reserved device names get a `_` after their stem (`CON.txt` → `CON_.txt`).
fn safe_component(c: &str) -> String {
    let s: String = c.chars().map(|ch| if ch.is_control() || "<>:\"|?*\\/".contains(ch) { '_' } else { ch }).collect();
    let s = s.trim_end_matches(['.', ' ']);
    if s.is_empty() {
        return "_".into();
    }
    let stem_len = s.find('.').unwrap_or(s.len());
    let stem = s[..stem_len].trim_end_matches(' ').to_lowercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| {
            let mut cs = n.chars();
            matches!((cs.next(), cs.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
        })
    };
    if ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&stem.as_str()) || numbered("com") || numbered("lpt") {
        return format!("{}_{}", &s[..stem_len], &s[stem_len..]);
    }
    s.to_string()
}

/// A relative path from the network, made safe: each component through [`safe_component`];
/// absolute paths, drive letters, `.`/`..`, empty components and the `.siftshot` state folder are
/// refused.
fn safe_rel(rel: &str) -> Result<PathBuf> {
    let b = rel.as_bytes();
    if rel.is_empty() || rel.starts_with(['/', '\\']) || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
        bail!("refusing path {rel}");
    }
    let mut out = PathBuf::new();
    for c in rel.split(['/', '\\']) {
        if c.is_empty() || c == "." || c == ".." {
            bail!("refusing path {rel}");
        }
        let c = safe_component(c);
        if c.eq_ignore_ascii_case(library::STATE_DIR) {
            bail!("refusing path {rel}");
        }
        out.push(c);
    }
    Ok(out)
}

/// [`safe_rel`] as the main library would file it (forward slashes): how a travel machine's
/// path is renamed so it is legal on Windows, macOS and Linux alike.
pub fn sanitize_rel(rel: &str) -> Result<String> {
    Ok(safe_rel(rel)?.to_string_lossy().replace('\\', "/"))
}

fn ext_is_xmp(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp"))
}

/// When a sidecar's metadata last changed: `xmp:MetadataDate` (Lightroom and siftshot set it on
/// every save), else the file's modification time (or `mtime`, the sender's).
fn sidecar_time(p: &Path, mtime: Option<i64>) -> i64 {
    let text = std::fs::read_to_string(p).unwrap_or_default();
    let date = text.find("MetadataDate").and_then(|i| {
        let rest = &text[i + "MetadataDate".len()..];
        let start = rest.find(|c: char| c.is_ascii_digit())?;
        let end = rest[start..].find(['"', '<', '\'']).map(|e| start + e)?;
        chrono::DateTime::parse_from_rfc3339(&rest[start..end]).ok().map(|d| d.timestamp())
    });
    date.or(mtime)
        .or_else(|| std::fs::metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64))
        .unwrap_or(0)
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
    let date = |c: &str| c.get(..10).filter(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()).map(str::to_string);
    // Find the "YYYY-MM-DD…" component; everything up to its date is the layout key.
    if let Some((i, d)) = comps.iter().enumerate().find_map(|(i, c)| date(c).map(|d| (i, d))) {
        let mut key: PathBuf = comps[..i].iter().collect();
        key.push(d);
        let existing = lib.day_dir(&key);
        let base = if existing.is_dir() { existing } else { lib.root.join(comps[..=i].iter().collect::<PathBuf>()) };
        // A segment ("01 Ceremony") lands in the day's segment with that number, whatever either
        // side named it, so two machines never make two "01" folders.
        let mut rest = comps[i + 1..].iter();
        let base = match rest.clone().next().and_then(|c| crate::segments::Segment::parse(c)) {
            Some(seg) => {
                rest.next();
                crate::segments::dir_for(&base, &seg)
            }
            None => base,
        };
        return rest.fold(base, |p, c| p.join(c));
    }
    lib.root.join(parent)
}

// ======================= main machine: the server =======================

/// A pairing attempt waiting for the travel machine's key confirmation.
struct Pending {
    id: String,
    name: String,
    secret: String,
    confirm: String,
    at: Instant,
}

/// Pairing: a 6-digit code the main machine shows, valid for 10 minutes and five attempts.
#[derive(Default)]
pub struct PairWindow {
    pub code: Option<(String, Instant)>,
    tries: u32,
    pending: HashMap<String, Pending>,
}

impl PairWindow {
    pub fn open(&mut self) -> String {
        let n = uuid::Uuid::new_v4().as_u128() % 1_000_000;
        let code = format!("{n:06}");
        self.code = Some((code.clone(), Instant::now()));
        self.tries = 0;
        self.pending.clear();
        code
    }
    /// Seconds the shown code still works, if it does.
    pub fn left(&self) -> Option<u32> {
        let (_, at) = self.code.as_ref()?;
        (self.tries < PAIR_TRIES).then(|| 600u64.checked_sub(at.elapsed().as_secs())).flatten().filter(|s| *s > 0).map(|s| s as u32)
    }
    /// The shown code, for one pairing attempt. The server can't tell a wrong guess (that's the
    /// point of the PAKE), so every attempt counts: after five, show a new code to retry.
    fn attempt(&mut self) -> Option<String> {
        let (code, at) = self.code.clone()?;
        if at.elapsed().as_secs() >= 600 {
            self.code = None;
            return None;
        }
        self.tries += 1;
        if self.tries >= PAIR_TRIES {
            self.code = None;
        }
        Some(code)
    }
}

/// Events the server reports (to the UI).
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ServerEvent {
    Paired {
        name: String,
    },
    Receiving {
        from: String,
        rel: String,
        size: u64,
    },
    Received {
        from: String,
        rel: String,
        existed: bool,
        backup_error: Option<String>,
    },
    Failed {
        from: String,
        rel: String,
        error: String,
    },
    /// Photo records arrived; `kept`: values this computer kept because its change was newer.
    Meta {
        from: String,
        photos: usize,
        kept: usize,
    },
}

/// Serve the main library on the LAN until the process exits. Settings are re-read on each
/// request (pairing adds peers; changing role to non-main makes it refuse).
pub fn serve(pair: Arc<Mutex<PairWindow>>, on_event: Arc<dyn Fn(ServerEvent) + Send + Sync>, ready: impl FnOnce()) -> Result<()> {
    serve_on(port(), Settings::path(), pair, on_event, ready)
}

/// [`serve`] on a given port with the settings kept at `config` (tests run both ends in one process).
pub fn serve_on(
    port: u16,
    config: PathBuf,
    pair: Arc<Mutex<PairWindow>>,
    on_event: Arc<dyn Fn(ServerEvent) + Send + Sync>,
    ready: impl FnOnce(),
) -> Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port)).map_err(|e| anyhow!("can't listen on port {port}: {e}"))?;
    ready(); // listening: now it's safe to advertise
    serve_listener(listener, IDLE_TIMEOUT, config, pair, on_event)
}

/// Serve on a listener that's already bound, dropping connections idle for `idle`.
pub fn serve_listener(
    listener: TcpListener,
    idle: Duration,
    config: PathBuf,
    pair: Arc<Mutex<PairWindow>>,
    on_event: Arc<dyn Fn(ServerEvent) + Send + Sync>,
) -> Result<()> {
    clean_incoming(&Settings::load_from(&config));
    let srv = Arc::new(Server { config, pair, recv: Mutex::new(None), on_event, seen: Mutex::new(HashMap::new()) });
    let active = Arc::new(AtomicUsize::new(0));
    struct Slot(Arc<AtomicUsize>);
    impl Drop for Slot {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    for conn in listener.incoming() {
        let Ok(stream) = conn else {
            std::thread::sleep(Duration::from_millis(50)); // e.g. out of file handles: try again
            continue;
        };
        while active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
            std::thread::sleep(Duration::from_millis(10));
        }
        if stream.set_read_timeout(Some(idle)).is_err() || stream.set_write_timeout(Some(idle)).is_err() {
            continue;
        }
        active.fetch_add(1, Ordering::SeqCst);
        let slot = Slot(active.clone());
        let srv = srv.clone();
        let _ = std::thread::Builder::new().name("sync-conn".into()).spawn(move || {
            let _slot = slot;
            srv.connection(stream);
        });
    }
    Ok(())
}

/// Uploads interrupted by a crash or power cut leave staging files behind. Only at server start:
/// later, a `.part` file may be another travel machine's upload in flight.
fn clean_incoming(s: &Settings) {
    for st in [Stream::Photos, Stream::Videos] {
        let Some(r) = st.root(s).filter(|r| usable_root(r)) else { continue };
        if let Ok(rd) = std::fs::read_dir(r.join(library::STATE_DIR).join("incoming")) {
            for e in rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "part")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// The main library's open libraries, reopened when the folders change or the index is a few
/// minutes old (so files imported here since aren't uploaded again as duplicates).
struct Cached {
    recv: Receiver,
    roots: (Option<PathBuf>, Option<PathBuf>),
    opened: Instant,
}

struct Server {
    config: PathBuf,
    pair: Arc<Mutex<PairWindow>>,
    recv: Mutex<Option<Cached>>,
    on_event: Arc<dyn Fn(ServerEvent) + Send + Sync>,
    /// Nonces of signed requests seen recently → when.
    seen: Mutex<HashMap<String, u64>>,
}

/// A request line and headers (names lowercased).
struct Head {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    len: u64,
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    /// Sign the answer with these keys for this request nonce.
    sign: Option<(Keys, String)>,
}

fn reply<T: Serialize>(v: &T) -> Reply {
    Reply { status: 200, body: serde_json::to_vec(v).unwrap_or_default(), sign: None }
}

fn refuse(status: u16, msg: impl std::fmt::Display) -> Reply {
    Reply { status, body: serde_json::to_vec(&serde_json::json!({ "error": msg.to_string() })).unwrap_or_default(), sign: None }
}

/// Read a request line and headers (at most 32 KB of them).
fn read_head(r: &mut impl BufRead) -> std::result::Result<Option<Head>, String> {
    let mut lines: Vec<String> = vec![];
    let mut total = 0;
    loop {
        let mut line = Vec::new();
        let n = r.by_ref().take(8 << 10).read_until(b'\n', &mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return if lines.is_empty() { Ok(None) } else { Err("connection closed mid-request".into()) };
        }
        total += n;
        if !line.ends_with(b"\n") || total > 32 << 10 {
            return Err("request headers too long".into());
        }
        let line = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
        if line.is_empty() {
            if lines.is_empty() {
                continue; // stray blank line before a request
            }
            break;
        }
        lines.push(line);
    }
    let mut first = lines[0].split(' ');
    let (Some(method), Some(target), Some(version)) = (first.next(), first.next(), first.next()) else {
        return Err("bad request line".into());
    };
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return Err("bad request line".into());
    }
    let mut headers = HashMap::new();
    for l in &lines[1..] {
        let (k, v) = l.split_once(':').ok_or("bad header")?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    if headers.contains_key("transfer-encoding") {
        return Err("send a Content-Length (chunked bodies aren't supported)".into());
    }
    let len = match headers.get("content-length") {
        Some(v) => v.parse().map_err(|_| "bad Content-Length")?,
        None => 0,
    };
    Ok(Some(Head { method: method.to_string(), target: target.to_string(), headers, len }))
}

/// The decoded `key=value` pairs after a request target's `?`.
fn query_of(target: &str) -> HashMap<String, String> {
    let query = target.split_once('?').map(|x| x.1).unwrap_or("");
    query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), percent_decode(v))).collect()
}

/// Fuzzing (src/fuzz.rs): a request's line and headers, and an upload's query with the checks `signed`
/// makes on it, exactly as the server reads them. What's left in `r` is the body.
#[cfg(any(fuzzing, test))]
pub(crate) fn fuzz_head(r: &mut impl BufRead) -> bool {
    let Ok(Some(h)) = read_head(r) else { return false };
    let q = query_of(&h.target);
    let rel = q.get("rel").cloned().unwrap_or_default();
    let _ = (safe_rel(&rel).is_ok(), is_hash(q.get("hash").map(String::as_str).unwrap_or("")), sanitize_rel(&rel));
    let _ = (h.method, h.headers, h.len);
    true
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Payload Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

fn read_limited(body: &mut dyn Read, limit: u64) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    body.take(limit + 1).read_to_end(&mut b)?;
    if b.len() as u64 > limit {
        bail!("request too large");
    }
    Ok(b)
}

impl Server {
    /// One connection, one request. A panic while handling it answers 500 and drops the cached
    /// libraries (they may be half-updated); the server carries on.
    fn connection(&self, stream: TcpStream) {
        let Ok(mut w) = stream.try_clone() else { return };
        let mut r = BufReader::new(stream);
        let out = match read_head(&mut r) {
            Ok(None) => return,
            Err(e) => refuse(if e.contains("chunked") { 411 } else { 400 }, e),
            Ok(Some(head)) => {
                let mut body = (&mut r).take(head.len);
                let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.handle(&head, &mut body))).unwrap_or_else(|_| {
                    *self.recv.lock().unwrap_or_else(|p| p.into_inner()) = None;
                    refuse(500, "internal error")
                });
                // Take what's left of a small body, so closing doesn't reset the connection before
                // the client reads the answer.
                let _ = std::io::copy(&mut body.take(1 << 20), &mut std::io::sink());
                out
            }
        };
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            out.status,
            reason(out.status),
            out.body.len()
        );
        if let Some((k, n)) = &out.sign {
            head += &format!("{H_MAC}: {}\r\n", response_mac(k, n, out.status, &out.body));
        }
        head += "\r\n";
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&out.body);
        let _ = w.write_all(&bytes);
        let _ = w.flush();
    }

    fn handle(&self, h: &Head, body: &mut dyn Read) -> Reply {
        let settings = Settings::load_from(&self.config);
        let (path, _) = h.target.split_once('?').unwrap_or((&h.target, ""));
        let post = h.method == "POST";
        if path == "/v2/hello" {
            return reply(&hello(&settings));
        }
        if settings.sync.role != Role::Main {
            return refuse(409, "this computer isn't the main library");
        }
        match (post, path) {
            (true, "/v2/pair/start") => return self.pair_start(&settings, body).unwrap_or_else(|e| refuse(400, format!("{e:#}"))),
            (true, "/v2/pair/finish") => return self.pair_finish(body).unwrap_or_else(|e| refuse(400, format!("{e:#}"))),
            (true, "/v2/prove" | "/v2/have" | "/v2/meta" | "/v2/verify") => {}
            _ if h.method == "PUT" && path == "/v2/file" => {}
            _ => return refuse(404, "unknown call"),
        }
        // Signed calls. An upload's body is checked against its announced (signed) hash instead.
        let streamed = h.method == "PUT";
        let bytes = if streamed {
            vec![]
        } else {
            match read_limited(body, 64 << 20) {
                Ok(b) => b,
                Err(e) => return refuse(if e.to_string() == "request too large" { 413 } else { 400 }, format!("{e:#}")),
            }
        };
        let bh = if streamed { STREAMED.to_string() } else { body_hash(&bytes) };
        let (peer, keys, n) = match self.authenticate(h, &settings, &bh) {
            Ok(x) => x,
            Err((status, msg)) => return refuse(status, msg),
        };
        let mut out = self.signed(h, path, &settings, &peer, &bytes, body).unwrap_or_else(|e| refuse(500, format!("{e:#}")));
        out.sign = Some((keys, n));
        out
    }

    /// Check a request's signature: a paired travel machine, a fresh time, an unseen nonce.
    fn authenticate(&self, h: &Head, settings: &Settings, body_hash: &str) -> std::result::Result<(Peer, Keys, String), (u16, String)> {
        let get = |k: &str| h.headers.get(k).map(String::as_str).unwrap_or("");
        let no = |m: &str| (401, m.to_string());
        let peer = settings.sync.peers.iter().find(|p| p.id == get(H_ID) && !p.token.is_empty()).ok_or_else(|| no("not paired"))?;
        let time = get(H_TIME);
        let t: u64 = time.parse().map_err(|_| no("unsigned request"))?;
        let now = now_secs();
        if now.abs_diff(t) > MAX_CLOCK_SKEW {
            return Err(no("the two computers' clocks differ by more than 5 minutes: set both to the right time"));
        }
        let n = get(H_NONCE);
        if !(16..=128).contains(&n.len()) || !n.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(no("unsigned request"));
        }
        let keys = Keys::new(&peer.token);
        if !same(get(H_MAC), &request_mac(&keys, &h.method, &h.target, time, n, body_hash)) {
            return Err(no("not paired (bad signature)"));
        }
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        if seen.len() >= MAX_SEEN / 2 {
            seen.retain(|_, at| now.saturating_sub(*at) <= 2 * MAX_CLOCK_SKEW);
        }
        if seen.contains_key(n) {
            return Err(no("replayed request"));
        }
        if seen.len() >= MAX_SEEN {
            return Err((503, "too many requests; try again in a few minutes".into()));
        }
        seen.insert(n.to_string(), now);
        Ok((peer.clone(), keys, n.to_string()))
    }

    fn pair_start(&self, settings: &Settings, body: &mut dyn Read) -> Result<Reply> {
        let start: PairStart = serde_json::from_slice(&read_limited(body, 4096)?)?;
        let Some(code) = self.pair.lock().unwrap_or_else(|p| p.into_inner()).attempt() else {
            return Ok(refuse(403, "no pairing code is showing (or it expired, or was tried five times): show a new one"));
        };
        let (st, msg) = spake(&code);
        let k = st.finish(&unhex(&start.msg)?).map_err(|e| anyhow!("bad pairing message: {e:?}"))?;
        let pk = PairKeys::new(&k);
        let secret = random32();
        let session = nonce();
        let mut offer = PairOffer {
            id: crate::config::device_id(),
            name: settings.sync.device_name.clone(),
            msg: hex(&msg),
            sealed: hex(&pk.seal(&session, &secret)),
            session: session.clone(),
            confirm: String::new(),
        };
        let th = transcript(&start, &offer);
        offer.confirm = mac(&pk.server, &[b"server", &th]);
        let pending = Pending {
            id: start.id,
            name: start.name,
            secret: hex(&secret),
            confirm: mac(&pk.client, &[b"client", &th]),
            at: Instant::now(),
        };
        self.pair.lock().unwrap_or_else(|p| p.into_inner()).pending.insert(session, pending);
        Ok(reply(&offer))
    }

    fn pair_finish(&self, body: &mut dyn Read) -> Result<Reply> {
        let f: PairFinish = serde_json::from_slice(&read_limited(body, 4096)?)?;
        let p = {
            let mut w = self.pair.lock().unwrap_or_else(|p| p.into_inner());
            match w.pending.remove(&f.session) {
                Some(p) if p.at.elapsed().as_secs() < 600 && same(&f.confirm, &p.confirm) => {
                    w.code = None; // used
                    w.pending.clear();
                    p
                }
                _ => return Ok(refuse(403, "wrong or expired code")),
            }
        };
        let mut s = Settings::load_from(&self.config);
        s.sync.peers.retain(|x| x.id != p.id);
        s.sync.peers.push(Peer { id: p.id.clone(), name: p.name.clone(), token: p.secret.clone(), addr: None });
        s.save_to(&self.config)?;
        (self.on_event)(ServerEvent::Paired { name: p.name });
        let mut out = reply(&serde_json::json!({}));
        out.sign = Some((Keys::new(&p.secret), f.session));
        Ok(out)
    }

    fn signed(&self, h: &Head, path: &str, settings: &Settings, peer: &Peer, bytes: &[u8], body: &mut dyn Read) -> Result<Reply> {
        let roots = (Stream::Photos.root(settings), Stream::Videos.root(settings));
        let refresh = path == "/v2/have"; // the start of a push: pick up files imported here since
        // The libraries are shared between requests; each call holds them only briefly.
        let with_recv = |f: &mut dyn FnMut(&mut Receiver) -> Result<()>| -> Result<()> {
            let mut guard = self.recv.lock().unwrap_or_else(|p| p.into_inner());
            let stale = guard.as_ref().is_none_or(|c| c.roots != roots || (refresh && c.opened.elapsed().as_secs() > 120));
            if stale {
                *guard = None;
                *guard = Some(Cached { recv: Receiver::open(settings)?, roots: roots.clone(), opened: Instant::now() });
            }
            let Some(cached) = guard.as_mut() else { bail!("the library receiver didn't open") };
            f(&mut cached.recv)
        };
        let ev = &self.on_event;
        Ok(match path {
            "/v2/prove" => {
                let mut libraries = HashMap::new();
                for st in [Stream::Photos, Stream::Videos] {
                    if let Some(r) = st.root(settings).filter(|r| usable_root(r)) {
                        libraries.insert(st.name().to_string(), library::library_id(&r)?);
                    }
                }
                reply(&ProveReply { libraries })
            }
            "/v2/have" => {
                let h: HaveRequest = serde_json::from_slice(bytes)?;
                let mut have = vec![];
                if let Err(e) = with_recv(&mut |r| {
                    have = r.have(h.stream, &h.items)?;
                    Ok(())
                }) {
                    // Shown on this computer too: the travel machine tried, and couldn't.
                    ev(ServerEvent::Failed { from: peer.name.clone(), rel: String::new(), error: format!("{e:#}") });
                    return Err(e);
                }
                reply(&have)
            }
            "/v2/file" => {
                let q = query_of(&h.target);
                let st = if q.get("stream").map(String::as_str) == Some("videos") { Stream::Videos } else { Stream::Photos };
                let rel = q.get("rel").cloned().unwrap_or_default();
                let hash = q.get("hash").cloned().unwrap_or_default();
                if !is_hash(&hash) || safe_rel(&rel).is_err() {
                    return Ok(refuse(400, "bad file name or checksum"));
                }
                let size: u64 = q.get("size").and_then(|s| s.parse().ok()).unwrap_or(0);
                let mtime: Option<i64> = q.get("mtime").and_then(|s| s.parse().ok());
                ev(ServerEvent::Receiving { from: peer.name.clone(), rel: rel.clone(), size });
                let _awake = crate::awake::KeepAwake::hold("Siftshot is receiving photos from a travel computer");
                // Stage outside the lock (the slow part), then file it in under the lock.
                let mut dir = PathBuf::new();
                let res = with_recv(&mut |r| {
                    dir = r.incoming_dir(st)?;
                    Ok(())
                })
                .and_then(|_| stage(body, &dir, &rel, &hash, size))
                .and_then(|tmp| {
                    let mut reply = None;
                    with_recv(&mut |r| {
                        reply = Some(r.commit(st, &rel, &hash, size, mtime, &tmp)?);
                        Ok(())
                    })
                    .and_then(|_| reply.ok_or_else(|| anyhow!("the library filed nothing")))
                });
                match res {
                    Ok(f) => {
                        ev(ServerEvent::Received {
                            from: peer.name.clone(),
                            rel: f.rel.clone(),
                            existed: f.existed,
                            backup_error: f.backup_error.clone(),
                        });
                        reply(&f)
                    }
                    Err(e) => {
                        ev(ServerEvent::Failed { from: peer.name.clone(), rel, error: format!("{e:#}") });
                        refuse(500, format!("{e:#}"))
                    }
                }
            }
            "/v2/meta" => {
                let m: Meta = serde_json::from_slice(bytes)?;
                let mut got = MetaReply::default();
                with_recv(&mut |r| {
                    got = r.apply_meta(&m, &peer.name)?;
                    Ok(())
                })?;
                ev(ServerEvent::Meta { from: peer.name.clone(), photos: got.applied, kept: got.kept.len() });
                reply(&got)
            }
            "/v2/verify" => {
                let v: VerifyRequest = serde_json::from_slice(bytes)?;
                let mut out = Vec::with_capacity(v.items.len());
                for item in &v.items {
                    // Each file is re-read from disk under the lock only for its own check.
                    let mut ok = Verdict { file: false, meta: false };
                    let _ = with_recv(&mut |r| {
                        ok = r.verify(v.stream, item);
                        Ok(())
                    });
                    out.push(ok);
                }
                reply(&out)
            }
            _ => refuse(404, "unknown call"),
        })
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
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
    let host = format!("siftshot-{}.local.", id.get(..8).unwrap_or(&id));
    let props = [("id", id.as_str()), ("name", s.sync.device_name.as_str()), ("role", "main")];
    let info = mdns_sd::ServiceInfo::new(SERVICE, &format!("Siftshot on {}", s.sync.device_name), &host, "", port(), &props[..])?
        .enable_addr_auto();
    d.register(info)?;
    Ok(d)
}

/// A main library seen on the network.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub addr: String,
}

/// Look for main libraries for up to `secs` seconds.
pub fn discover(secs: u64) -> Vec<Found> {
    let Ok(d) = mdns_sd::ServiceDaemon::new() else { return vec![] };
    let Ok(rx) = d.browse(SERVICE) else { return vec![] };
    let end = Instant::now() + Duration::from_secs(secs);
    let mut out: Vec<Found> = vec![];
    while let Some(left) = end.checked_duration_since(Instant::now()) {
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
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_recv_response(Some(RESPONSE_WAIT))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Read an answer. With `sig` (keys, request nonce), only an answer the paired main library
/// signed for this very request is trusted; an unsigned error is reported as an error.
fn answer<T: DeserializeOwned>(mut r: ureq::http::Response<ureq::Body>, sig: Option<(&Keys, &str)>, who: &str) -> Result<T> {
    let status = r.status().as_u16();
    let got = r.headers().get(H_MAC).and_then(|v| v.to_str().ok()).map(str::to_string);
    let body = r.body_mut().with_config().limit(256 << 20).read_to_vec()?;
    let msg = || {
        serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["error"].as_str().map(String::from))
            .unwrap_or_else(|| String::from_utf8_lossy(&body).chars().take(200).collect())
    };
    if let Some((k, n)) = sig
        && !got.as_deref().is_some_and(|m| same(m, &response_mac(k, n, status, &body)))
    {
        if status >= 400 {
            bail!("{who}: {}", msg());
        }
        bail!(
            "{who} didn't sign its answer: it isn't the paired main library, or something on the network changed it; nothing it said was trusted"
        );
    }
    if !(200..300).contains(&status) {
        bail!("{}", msg());
    }
    Ok(serde_json::from_slice(&body)?)
}

pub fn get_hello(addr: &str) -> Result<Hello> {
    answer(agent().get(&format!("http://{addr}/v2/hello")).call()?, None, addr)
}

/// Signed calls to the paired main library.
struct Client<'a> {
    addr: &'a str,
    name: &'a str,
    me: String,
    keys: Keys,
    agent: ureq::Agent,
}

impl<'a> Client<'a> {
    fn new(addr: &'a str, peer: &'a Peer) -> Client<'a> {
        Client { addr, name: &peer.name, me: crate::config::device_id(), keys: Keys::new(&peer.token), agent: agent() }
    }

    /// POST a JSON body, wait up to `wait` for the answer.
    fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize, wait: Duration) -> Result<T> {
        self.call("POST", path, Some(serde_json::to_vec(body)?), None, wait)
    }

    /// One signed call: a JSON body, or a file streamed as is (its hash and size are in `target`).
    fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        target: &str,
        json: Option<Vec<u8>>,
        file: Option<(std::fs::File, u64)>,
        wait: Duration,
    ) -> Result<T> {
        let (time, n) = (now_secs().to_string(), nonce());
        let bh = if file.is_some() { STREAMED.to_string() } else { body_hash(json.as_deref().unwrap_or_default()) };
        let sig = request_mac(&self.keys, method, target, &time, &n, &bh);
        let url = format!("http://{}{target}", self.addr);
        let rb = if method == "PUT" { self.agent.put(&url) } else { self.agent.post(&url) };
        let rb = rb.header(H_ID, &self.me).header(H_TIME, &time).header(H_NONCE, &n).header(H_MAC, &sig);
        let rb = rb.config().timeout_recv_response(Some(wait)).build();
        let r = match file {
            Some((f, size)) => rb
                .header("Content-Length", &size.to_string())
                .send(ureq::SendBody::from_owned_reader(BufReader::with_capacity(4 << 20, f)))?,
            None => rb.header("Content-Type", "application/json").send(&json.unwrap_or_default()[..])?,
        };
        answer(r, Some((&self.keys, &n)), &format!("{} ({})", self.name, self.addr))
    }

    fn prove(&self) -> Result<HashMap<String, String>> {
        let r: ProveReply = self.post("/v2/prove", &serde_json::json!({}), RESPONSE_WAIT)?;
        Ok(r.libraries)
    }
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
    let a = agent();
    let (st, msg) = spake(code);
    let start = PairStart { id: crate::config::device_id(), name: s.sync.device_name.clone(), msg: hex(&msg) };
    let offer: PairOffer = answer(a.post(&format!("http://{addr}/v2/pair/start")).send_json(&start)?, None, addr)?;
    let k = st.finish(&unhex(&offer.msg)?).map_err(|e| anyhow!("pairing failed: {e:?}"))?;
    let pk = PairKeys::new(&k);
    let th = transcript(&start, &offer);
    if !same(&offer.confirm, &mac(&pk.server, &[b"server", &th])) {
        bail!("wrong code (or {addr} isn't the main library showing it)");
    }
    let sealed = unhex(&offer.sealed)?;
    if sealed.len() != 32 {
        bail!("pairing failed: bad secret");
    }
    let secret = hex(&pk.seal(&offer.session, &sealed));
    let fin = PairFinish { session: offer.session.clone(), confirm: mac(&pk.client, &[b"client", &th]) };
    let _: serde_json::Value =
        answer(a.post(&format!("http://{addr}/v2/pair/finish")).send_json(&fin)?, Some((&Keys::new(&secret), &offer.session)), addr)?;
    let peer = Peer { id: offer.id, name: offer.name, token: secret, addr: Some(addr.into()) };
    s.sync.peers = vec![peer.clone()];
    s.sync.role = Role::Travel;
    Ok(peer)
}

/// Where the paired main library is now: Bonjour first (addresses change), else the last address.
pub fn locate(peer: &Peer) -> Option<String> {
    // Only an address whose answers are signed with our pairing secret counts (ids are public).
    let found = discover(3).into_iter().filter(|f| f.id == peer.id).map(|f| f.addr);
    found.chain(peer.addr.clone()).find(|a| prove(a, peer).is_ok())
}

/// Ask the main library for its storage ids, in a signed exchange: succeeds only if the answer
/// comes from the paired main library (directly, or relayed unchanged).
pub fn prove(addr: &str, peer: &Peer) -> Result<HashMap<String, String>> {
    Client::new(addr, peer).prove()
}

/// One file the travel machine has, and what happened to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Its record (flags, stars, labels, keywords, IPTC, edit) reached the main library, or it has none.
    #[serde(default = "yes")]
    pub meta_ok: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Report {
    pub main: String,
    pub sent: Vec<Sent>,
    pub failed: Vec<(String, String)>,
    pub bytes_sent: u64,
    /// Files this machine has in its libraries (sent, already there, failed and not yet tried).
    #[serde(default)]
    pub total: usize,
    /// Files not tried because the send stopped.
    #[serde(default)]
    pub remaining: usize,
    /// Why the send stopped before the end (the user stopped it, or the main library was lost).
    #[serde(default)]
    pub stopped: Option<String>,
    /// Photo values the main library kept because its own change was newer: (main path, kind).
    #[serde(default)]
    pub kept_main: Vec<(String, String)>,
}

impl Report {
    /// Bytes this machine could free: files the main library has whose records arrived too.
    pub fn freeable(&self) -> u64 {
        self.freeable_by(Keep::Free, 0)
    }

    /// Bytes that choice would free (before the main library re-checks each file).
    pub fn freeable_by(&self, keep: Keep, keep_days: u32) -> u64 {
        candidates(self, keep, keep_days).iter().filter(|x| x.meta_ok).map(|x| x.size).sum()
    }

    /// Everything this machine has is now on the main library, nothing failed or left.
    pub fn complete(&self) -> bool {
        self.failed.is_empty() && self.remaining == 0 && self.stopped.is_none() && self.sent.iter().all(|x| x.meta_ok)
    }
}

// ---------- the last report and what's home, kept beside the settings ----------

fn beside_settings(name: &str) -> PathBuf {
    Settings::path().with_file_name(name)
}

/// Keep the last send's report, so the freeing choice survives a restart.
pub fn save_last(rep: &Report) -> Result<()> {
    write_atomic(&beside_settings("sync-last.json"), &serde_json::to_vec(rep)?)?;
    remember_home(rep)
}

/// The last send's report, if one is waiting for the freeing choice.
pub fn load_last() -> Option<Report> {
    std::fs::read(beside_settings("sync-last.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn clear_last() {
    let _ = std::fs::remove_file(beside_settings("sync-last.json"));
}

/// Files known to be on the main library: stream/rel → size (updated by every send).
fn home() -> HashMap<String, u64> {
    std::fs::read(beside_settings("sync-home.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn remember_home(rep: &Report) -> Result<()> {
    let mut h = home();
    for x in &rep.sent {
        h.insert(format!("{}/{}", x.stream.name(), x.rel), x.size);
    }
    write_atomic(&beside_settings("sync-home.json"), &serde_json::to_vec(&h)?)
}

/// What hasn't gone to the main library yet (files, bytes), from file names and sizes only (no
/// hashing): every file not in a send's report with that size.
pub fn pending(s: &Settings) -> (usize, u64) {
    let h = home();
    let (mut n, mut bytes) = (0, 0);
    for st in [Stream::Photos, Stream::Videos] {
        let Some(root) = st.root(s).filter(|r| r.is_dir()) else { continue };
        for f in media_files(&root) {
            let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            if h.get(&format!("{}/{}", st.name(), rel_of(&root, &f))) != Some(&size) {
                n += 1;
                bytes += size;
            }
        }
    }
    (n, bytes)
}

/// Progress: (files done, files total, bytes done, bytes total, current file).
pub type Progress<'a> = &'a mut dyn FnMut(usize, usize, u64, u64, &str);

/// Uploads failing in a row before a send stops ("lost the main library") instead of failing
/// every remaining file one by one.
const FAILURES_IN_A_ROW: usize = 3;

/// Other siftshot libraries overlapping `root`: one it sits inside, or one nested in it.
fn overlapping_library_ids(root: &Path) -> Vec<(PathBuf, String)> {
    let mut out: Vec<(PathBuf, String)> =
        root.ancestors().skip(1).filter_map(|a| read_library_id(a).map(|id| (a.to_path_buf(), id))).collect();
    let nested = walkdir::WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| e.file_type().is_dir() && !library::skip_app_dir(e))
        .flatten()
        .filter_map(|e| read_library_id(e.path()).map(|id| (e.into_path(), id)));
    out.extend(nested);
    out
}

/// Send everything the main library lacks; returns what it now verifiably has. A file that
/// can't be read here, or that the main library refuses, is listed in the report's `failed`
/// and the rest carries on; after a few failures in a row (the main library is gone) or when
/// `cancel` is set, the send stops and says how many files were left (`remaining`). Sending again
/// picks up where it stopped (files already there are matched by content and not sent again).
pub fn push(addr: &str, peer: &Peer, s: &Settings, progress: Progress, cancel: &std::sync::atomic::AtomicBool) -> Result<Report> {
    let _awake = crate::awake::KeepAwake::hold("Siftshot is sending photos to the main library");
    let c = Client::new(addr, peer);
    // Only the paired main library can answer this; and it mustn't be (or overlap) our own storage.
    let theirs = c.prove()?;
    for st in [Stream::Photos, Stream::Videos] {
        let Some(root) = st.root(s).filter(|r| r.is_dir()) else { continue };
        let mine = library::library_id(&root)?;
        if theirs.values().any(|t| *t == mine) {
            bail!(
                "this computer's {} library and {}'s are the same storage (a shared or synced folder): nothing to send, and freeing space would delete the only copy",
                st.name(),
                peer.name
            );
        }
        if let Some((dir, _)) = overlapping_library_ids(&root).into_iter().find(|(_, id)| theirs.values().any(|t| t == id)) {
            bail!(
                "this computer's {} library and {}'s overlap ({}'s is at {}, around or inside this one: a shared drive?): nothing to send, and freeing space could delete the only copy",
                st.name(),
                peer.name,
                peer.name,
                dir.display()
            );
        }
    }
    let mut rep = Report { main: peer.name.clone(), ..Default::default() };
    // 1. What we have, by content.
    let mut todo: Vec<(Stream, PathBuf, PathBuf, String, u64)> = vec![]; // stream, root, file, hash, size
    for st in [Stream::Photos, Stream::Videos] {
        let Some(root) = st.root(s).filter(|r| r.is_dir()) else { continue };
        let mut lib = match Library::open(&root, &[]) {
            Ok(l) => l,
            Err(e) => {
                rep.failed.push((root.display().to_string(), format!("{e:#}")));
                continue;
            }
        };
        let files = media_files(&root);
        let n = files.len();
        for (i, f) in files.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            progress(i, n, 0, 0, &format!("Checking {}", f.file_name().unwrap_or_default().to_string_lossy()));
            match std::fs::metadata(&f).map_err(anyhow::Error::from).and_then(|m| Ok((m.len(), lib.library_hash(&f)?))) {
                Ok((size, h)) => todo.push((st, root.clone(), f, h, size)),
                Err(e) => rep.failed.push((rel_of(&root, &f), format!("{e:#}"))),
            }
        }
        rep.total += n;
        let _ = lib.save_hash_cache(); // only a cache
    }
    if cancel.load(Ordering::Relaxed) {
        rep.stopped = Some("You stopped it while it was checking this computer's files.".into());
        rep.remaining = rep.total - rep.failed.len();
        return Ok(rep);
    }
    // 2. Which of those the main library already has (a stream it can't take now fails its files).
    let mut where_: Vec<Option<String>> = vec![None; todo.len()];
    let mut refused: Vec<Option<String>> = vec![None; todo.len()];
    for st in [Stream::Photos, Stream::Videos] {
        let idx: Vec<usize> = (0..todo.len()).filter(|&i| todo[i].0 == st).collect();
        for chunk in idx.chunks(2000) {
            let req = HaveRequest { stream: st, items: chunk.iter().map(|&i| (todo[i].3.clone(), todo[i].4)).collect() };
            match c.post::<Vec<Option<String>>>("/v2/have", &req, RESPONSE_WAIT) {
                Ok(have) if have.len() == chunk.len() => chunk.iter().zip(have).for_each(|(&i, h)| where_[i] = h),
                Ok(_) => chunk.iter().for_each(|&i| refused[i] = Some(format!("{} answered for the wrong number of files", peer.name))),
                Err(e) => chunk.iter().for_each(|&i| refused[i] = Some(format!("{e:#}"))),
            }
        }
    }
    // 3. Send the rest, one file at a time, streamed.
    let total_bytes: u64 = (0..todo.len()).filter(|&i| where_[i].is_none() && refused[i].is_none()).map(|i| todo[i].4).sum();
    let total = todo.len();
    let mut done_bytes = 0u64;
    let mut in_a_row = 0;
    for (i, (((st, root, f, hash, size), have), refusal)) in todo.iter().zip(where_).zip(refused).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            rep.stopped = Some("You stopped it.".into());
            rep.remaining = total - i;
            break;
        }
        let rel = rel_of(root, f);
        if let Some(e) = refusal {
            rep.failed.push((rel, e));
            continue;
        }
        if let Some(main_rel) = have {
            rep.sent.push(Sent {
                stream: *st,
                rel,
                path: f.clone(),
                hash: hash.clone(),
                main_rel,
                size: *size,
                existed: true,
                meta_ok: true,
            });
            continue;
        }
        progress(i, total, done_bytes, total_bytes, &rel);
        let mtime =
            std::fs::metadata(f).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs());
        // Path, size and hash are in the signed query; the server checks the bytes against them.
        let target = format!(
            "/v2/file?stream={}&rel={}&hash={hash}&size={size}{}",
            st.name(),
            percent_encode(&rel),
            mtime.map(|t| format!("&mtime={t}")).unwrap_or_default()
        );
        let res = std::fs::File::open(f)
            .map_err(anyhow::Error::from)
            .and_then(|file| c.call::<FileReply>("PUT", &target, None, Some((file, *size)), wait_for(*size)));
        match res {
            Ok(r) => {
                in_a_row = 0;
                done_bytes += size;
                rep.bytes_sent += if r.existed { 0 } else { *size };
                rep.sent.push(Sent {
                    stream: *st,
                    rel,
                    path: f.clone(),
                    hash: hash.clone(),
                    main_rel: r.rel, // where the main library filed it (its names may differ)
                    size: *size,
                    existed: r.existed,
                    meta_ok: true,
                });
            }
            Err(e) => {
                in_a_row += 1;
                rep.failed.push((rel, format!("{e:#}")));
                if in_a_row >= FAILURES_IN_A_ROW {
                    rep.stopped = Some(format!(
                        "Lost {} after {in_a_row} files failed in a row (last: {e:#}). Nothing was lost; send again to finish.",
                        peer.name
                    ));
                    rep.remaining = total - i - 1;
                    break;
                }
            }
        }
        progress(i + 1, total, done_bytes, total_bytes, "");
    }
    // 4. Every photo's record (flags, stars, labels, keywords, IPTC, edit, with when each changed
    //    and explicit clears), keyed by where each photo now lives in the main library.
    for st in [Stream::Photos, Stream::Videos] {
        let Some(root) = st.root(s) else { continue };
        let recs = Records::load(&root);
        let idx: Vec<usize> = (0..rep.sent.len()).filter(|&i| rep.sent[i].stream == st).collect();
        let with: Vec<(usize, Record)> = idx.iter().filter_map(|&i| recs.record(&rep.sent[i].rel).map(|r| (i, r))).collect();
        for chunk in with.chunks(2000) {
            let m = Meta {
                stream: Some(st),
                photos: chunk.iter().map(|(i, r)| (rep.sent[*i].main_rel.clone(), r.clone())).collect(),
                state: HashMap::new(),
            };
            match c.post::<MetaReply>("/v2/meta", &m, RESPONSE_WAIT) {
                Ok(r) => rep.kept_main.extend(r.kept),
                Err(e) => {
                    for (i, _) in chunk {
                        rep.sent[*i].meta_ok = false;
                    }
                    rep.failed.push((format!("{} flags, keywords and edits ({} photos)", st.name(), chunk.len()), format!("{e:#}")));
                }
            }
        }
        // 5. Everything else registered that travels (AI index, clip thumbnails; faces and names
        //    only when names may travel), in smaller batches: vectors and crops are bigger.
        let rels: Vec<(usize, crate::relpath::RelPath)> =
            idx.iter().filter_map(|&i| Some((i, crate::relpath::RelPath::parse(&rep.sent[i].rel).ok()?))).collect();
        let (bundles, errors) =
            crate::photo_state::export(&root, &rels.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>(), crate::photo_state::Carry::sync(s));
        for e in errors {
            rep.failed.push((format!("{} state to send", st.name()), e));
        }
        let mut with: Vec<(String, crate::photo_state::Bundle)> = rels
            .iter()
            .filter_map(|(i, r)| {
                let mut b = bundles.get(r)?.clone();
                b.remove(crate::photo_state::Records.name());
                (!b.is_empty()).then(|| (rep.sent[*i].main_rel.clone(), b))
            })
            .collect();
        while !with.is_empty() {
            let chunk: Vec<(String, crate::photo_state::Bundle)> = with.drain(..with.len().min(200)).collect();
            let n = chunk.len();
            let m = Meta { stream: Some(st), photos: HashMap::new(), state: chunk.into_iter().collect() };
            if let Err(e) = c.post::<MetaReply>("/v2/meta", &m, RESPONSE_WAIT) {
                // Not the user's work (records went above): nothing is held back for it.
                rep.failed.push((format!("{} AI index, thumbnails and faces ({n} photos)", st.name()), format!("{e:#}")));
            }
        }
    }
    Ok(rep)
}

/// Every photo/video file in a library (not its `.siftshot` state, nor a library nested in it).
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

/// Write a file so a crash leaves either the old or the new content (temp file, then rename).
fn write_atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    records::write_atomic(p, bytes)
}

/// Verify calls: at most 500 files and 2 GB to re-read per call.
fn verify_batches<'a>(files: &[&'a Sent]) -> Vec<Vec<&'a Sent>> {
    let mut out: Vec<Vec<&Sent>> = vec![];
    let mut bytes = 0u64;
    for &x in files {
        match out.last_mut() {
            Some(b) if b.len() < 500 && bytes + x.size <= 2 << 30 => {
                b.push(x);
                bytes += x.size;
            }
            _ => {
                out.push(vec![x]);
                bytes = x.size;
            }
        }
    }
    out
}

/// The files a freeing choice would delete (before any checks).
fn candidates(rep: &Report, keep: Keep, keep_days: u32) -> Vec<&Sent> {
    if keep == Keep::All {
        return vec![];
    }
    let cutoff = chrono::Local::now().date_naive() - chrono::Duration::days(keep_days as i64);
    let mut once = HashSet::new();
    rep.sent
        .iter()
        .filter(|x| once.insert(x.path.clone()))
        .filter(|x| {
            keep != Keep::Recent
                || !x
                    .rel
                    .split('/')
                    .find_map(|c| c.get(..10).and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()))
                    .is_some_and(|d| d >= cutoff)
        })
        .collect()
}

/// What freeing did.
#[derive(Debug, Clone, Default, Serialize, Deserialize, specta::Type)]
pub struct Freed {
    pub files: usize,
    pub bytes: u64,
    /// Kept here: changed on this computer since it was sent (content or its flags, keywords,
    /// edits…), or the main library doesn't hold its record yet. Send again, then free.
    pub changed_here: usize,
    /// Kept here: the main library couldn't confirm the file right now.
    pub not_on_main: usize,
}

/// After a sync, free this machine's copies the main library has, per `keep`. A file is deleted only
/// if (1) the main library re-reads that exact content from its disk right now and signs the
/// answer, (2) it holds this photo's current record (flags, stars, labels, keywords, IPTC, edit:
/// re-read here just now) or a newer change of its own, and (3) the local file still has the
/// content that was sent. Records for freed files are dropped here (they live on the main library
/// now); the import ledger stays, so the same card is never imported twice.
pub fn free(addr: &str, peer: &Peer, rep: &Report, keep: Keep, keep_days: u32) -> Result<Freed> {
    let mut out = Freed::default();
    let candidates = candidates(rep, keep, keep_days);
    if candidates.is_empty() {
        return Ok(out);
    }
    // (3) first: local content unchanged since it was sent (re-hashed now, no cache).
    let (local, changed): (Vec<&Sent>, Vec<&Sent>) = candidates.into_iter().partition(|x| hash_file(&x.path).is_ok_and(|h| h == x.hash));
    out.changed_here += changed.len();
    // Each library's records as they are now (a keyword typed after the send counts).
    let mut recs: HashMap<PathBuf, Records> = HashMap::new();
    let root_of = |x: &Sent| x.path.ancestors().find(|a| a.join(library::STATE_DIR).is_dir()).map(Path::to_path_buf);
    // (1) + (2): the main library confirms each file and its record, signed.
    let c = Client::new(addr, peer);
    c.prove()?;
    let mut confirmed: Vec<&Sent> = vec![];
    for st in [Stream::Photos, Stream::Videos] {
        let group: Vec<&Sent> = local.iter().copied().filter(|x| x.stream == st).collect();
        for batch in verify_batches(&group) {
            let bytes = batch.iter().map(|x| x.size).sum();
            let req = VerifyRequest {
                stream: st,
                items: batch
                    .iter()
                    .map(|x| {
                        let record = root_of(x).and_then(|r| recs.entry(r.clone()).or_insert_with(|| Records::load(&r)).record(&x.rel));
                        VerifyItem { main_rel: x.main_rel.clone(), hash: x.hash.clone(), size: x.size, record }
                    })
                    .collect(),
            };
            let got: Vec<Verdict> = c.post("/v2/verify", &req, wait_for(bytes))?;
            if got.len() != batch.len() {
                bail!("{} answered for {} of {} files; nothing was freed", peer.name, got.len(), batch.len());
            }
            for (x, v) in batch.iter().zip(got) {
                match v {
                    Verdict { file: true, meta: true } => confirmed.push(x),
                    Verdict { file: true, meta: false } => out.changed_here += 1,
                    _ => out.not_on_main += 1,
                }
            }
        }
    }
    let mut errors: Vec<String> = vec![];
    let mut by_root: HashMap<PathBuf, Vec<&Sent>> = HashMap::new();
    for x in confirmed {
        by_root.entry(root_of(x).unwrap_or_default()).or_default().push(x);
    }
    for (root, files) in by_root {
        let mut dirs = BTreeSet::new();
        let mut gone = vec![];
        for x in files {
            match std::fs::remove_file(&x.path) {
                Ok(()) => {
                    out.files += 1;
                    out.bytes += x.size;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    errors.push(format!("{}: {e}", x.path.display()));
                    continue;
                }
            }
            gone.push(x.rel.clone());
            if let Some(d) = x.path.parent() {
                dirs.insert(d.to_path_buf());
            }
        }
        if root.as_os_str().is_empty() {
            continue;
        }
        // Bookkeeping for everything that went, even if something else couldn't be removed.
        let gone: Vec<crate::relpath::RelPath> = gone.iter().filter_map(|r| crate::relpath::RelPath::parse(r).ok()).collect();
        for e in crate::photo_state::forget(&root, &gone) {
            errors.push(format!("updating siftshot's records in {}: {e}", root.display()));
        }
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
    if let Some(first) = errors.first() {
        bail!("freed {} files, but {} couldn't be finished: {first}", out.files, errors.len());
    }
    Ok(out)
}

/// The report after freeing: only files still on this computer stay in it.
pub fn after_free(rep: &Report) -> Report {
    let mut r = rep.clone();
    r.sent.retain(|x| x.path.exists());
    r
}

/// When a computer is made the main library (a deliberate choice, with its drives present): mark
/// its library folders as libraries, so even a new, empty folder can receive. Sync itself never
/// creates or marks a library (an unplugged drive's empty mount point must stay unusable).
pub fn mark_main_libraries(s: &Settings) -> Result<()> {
    for st in [Stream::Photos, Stream::Videos] {
        if let Some(root) = st.root(s).filter(|r| r.is_dir()) {
            library::library_id(&root)?;
        }
    }
    Ok(())
}
