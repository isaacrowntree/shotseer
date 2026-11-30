//! Phones as a tether source: [Shutterdrop](https://github.com/isaacrowntree/shutterdrop)'s
//! receiver protocol, so its iOS and Android apps send each shot to siftshot as they would to its
//! own Python receiver. Shots land in the same staging folder as FTP and USB uploads and go through
//! the same [`super::Importer`] (segments, RAW+JPEG rules, the ledger), so culling on arrival and
//! Show latest work the same.
//!
//! The wire protocol, as the apps speak it (plain HTTP/1.x on the LAN, one request per connection):
//!
//! ```text
//! GET  /health  -> {"ok": true}                       anyone (the apps ping it every 8 s, without a token)
//!               -> {"ok": true, "peer": "…", "paired": true}   with a valid Bearer token
//! POST /pair    {"code": "123456", "peerName": "…"} -> {"secret": "…", "peer": "…"}
//!               only while a pairing window is open on the computer; 403 otherwise
//! POST /submit  multipart/form-data with a "photo" part, Authorization: Bearer <secret>
//!               -> {"jobId": "…", "accepted": true}; 401 unpaired, 413 over [`MAX_BODY`]
//! ```
//!
//! and found over Bonjour as `_shutterdrop._tcp` ([`advertise`], only while the source is on, and
//! never under `SIFTSHOT_TEST_INSTANCE`: see [`may_use_local_network`]).
//!
//! What siftshot does beyond the reference receiver, without the apps noticing:
//! - **A token per phone**, stored only as a hash ([`Phones`]): each phone can be forgotten on its own,
//!   and a copy of the file lets nobody in.
//! - **A code is burned after [`PAIR_TRIES`] wrong tries** (a new one must be shown), instead of a
//!   timed lockout of the same code.
//! - **The client's file name is never used**: a shot is named by its arrival time and its sniffed
//!   type (JPEG, HEIC, PNG; anything else is refused), so no path from the phone reaches the disk.
//! - **The multipart body is streamed to disk** (never held in memory) and a body is never rewritten
//!   (the reference receiver turns every lone LF byte of a photo into CR LF).
//! - **A stalled upload fails** after [`super::STALL`] without a byte, like a stalled FTP upload; at most
//!   [`MAX_CONNECTIONS`] phones are served at once.
//!
//! The token crosses the network in clear, once when pairing and with every upload: anyone who can
//! read the Wi-Fi's traffic can copy it (as with any camera's FTP password). See docs/research/tethering.md.

use super::free_name;
use crate::config::Settings;
use anyhow::Result;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The Bonjour service type the apps browse for.
pub const SERVICE: &str = "_shutterdrop._tcp.local.";
/// Shutterdrop's port (the apps learn it from Bonjour, so any port works).
pub const DEFAULT_PORT: u16 = 47010;
/// The largest upload taken, as Shutterdrop's receiver (a phone's HEIC or JPEG is a few MB).
pub const MAX_BODY: u64 = 100 * 1024 * 1024;
/// How long a pairing code works once shown.
pub const PAIR_WINDOW: Duration = Duration::from_secs(5 * 60);
/// Wrong codes a pairing window takes before its code is burned (show a new one to try again).
pub const PAIR_TRIES: u32 = 5;
/// Phones served at once; more wait in the OS's queue.
pub const MAX_CONNECTIONS: usize = 16;
/// A phone that pinged or sent within this long is connected (the apps ping every 8 s).
pub const ONLINE: Duration = Duration::from_secs(20);
/// Request line and headers, at most.
const MAX_HEAD: usize = 32 << 10;
/// A pairing request's body, at most (as the reference receiver).
const MAX_PAIR_BODY: u64 = 1024;
/// The file beside the settings that holds the paired phones and the open pairing window.
const STORE_FILE: &str = "tether-phones.json";

// ======================= paired phones and the pairing window =======================

/// A phone paired with this computer, as the app and the CLI show it (never its token).
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
pub struct PairedPhone {
    /// Stable id (for Forget).
    pub id: String,
    /// The name the phone gave when pairing ("Anna's iPhone", "Google Pixel 9").
    pub name: String,
    /// When it paired (milliseconds since 1970).
    pub paired_ms: f64,
    /// When its last shot arrived (milliseconds since 1970).
    pub last_ms: Option<f64>,
    /// The address it last sent from.
    pub address: Option<String>,
}

/// A pairing code being shown, and until when it works (milliseconds since 1970).
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
pub struct PairingCode {
    pub code: String,
    pub until_ms: f64,
    /// Wrong codes tried so far (the code is burned at [`PAIR_TRIES`]).
    pub wrong: u32,
}

/// What Settings › Tethering shows for phones.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
pub struct PhoneInfo {
    /// The port phones send to (found over Bonjour: nothing to type).
    pub port: u16,
    /// What the phone lists this computer as ("Siftshot on Studio Mac").
    pub name: String,
    /// Advertised over Bonjour now (off under test, or when the local network may not be used).
    pub advertised: bool,
    /// The code being shown, if pairing is open.
    pub pairing: Option<PairingCode>,
    pub phones: Vec<PairedPhone>,
    /// Phones there now (pinged or sent within [`ONLINE`]), by name.
    pub online: Vec<String>,
}

/// Why a pairing attempt was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairRefusal {
    /// No pairing window is open (or it timed out).
    Closed,
    /// A wrong code; `left` tries before it's burned.
    Wrong { left: u32 },
    /// That was the last try: the code no longer works.
    Burned,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct StoredPhone {
    id: String,
    name: String,
    /// `blake3::derive_key(TOKEN_CONTEXT, token)` in hex: the token itself is never stored.
    token_hash: String,
    paired_ms: f64,
    #[serde(default)]
    last_ms: Option<f64>,
    #[serde(default)]
    address: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct StoredPairing {
    code: String,
    until_ms: f64,
    #[serde(default)]
    wrong: u32,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Store {
    #[serde(default)]
    phones: Vec<StoredPhone>,
    #[serde(default)]
    pairing: Option<StoredPairing>,
}

const TOKEN_CONTEXT: &str = "siftshot shutterdrop phone token v1";

fn token_hash(token: &str) -> String {
    blake3::Hash::from(blake3::derive_key(TOKEN_CONTEXT, token.as_bytes())).to_hex().to_string()
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

/// 32 bytes from the OS random source (two v4 UUIDs, 244 random bits, hashed together), as sync's keys.
fn random32() -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(uuid::Uuid::new_v4().as_bytes());
    h.update(uuid::Uuid::new_v4().as_bytes());
    *h.finalize().as_bytes()
}

/// Constant-time equality.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// The paired phones and the pairing window, in one small file beside the settings
/// (`tether-phones.json`, 0600). Shared by every process (the app, `siftshot tether`, `siftshot
/// phone pair`): a code opened from the CLI is the one the running receiver checks. Each change is
/// made under an OS file lock and written whole (temporary file, renamed over it).
#[derive(Debug, Clone)]
pub struct Phones {
    path: PathBuf,
}

impl Phones {
    /// Beside the settings in use (`SIFTSHOT_CONFIG` under test).
    pub fn beside_settings() -> Phones {
        Phones::beside(&Settings::path())
    }
    /// Beside the settings file `config`.
    pub fn beside(config: &Path) -> Phones {
        Phones { path: config.with_file_name(STORE_FILE) }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn load(&self) -> Store {
        std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Read, change and write the file under its lock.
    fn update<T>(&self, f: impl FnOnce(&mut Store) -> T) -> Result<T> {
        if let Some(d) = self.path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let lock = std::fs::File::create(self.path.with_extension("lock"))?;
        lock.lock()?;
        let mut s = self.load();
        let out = f(&mut s);
        let r = write_private(&self.path, &serde_json::to_vec_pretty(&s)?);
        let _ = lock.unlock();
        r.map(|()| out)
    }

    /// Every paired phone, in pairing order.
    pub fn list(&self) -> Vec<PairedPhone> {
        self.load().phones.iter().map(shown).collect()
    }

    /// The code being shown, if a window is open.
    pub fn pairing(&self) -> Option<PairingCode> {
        self.load().pairing.filter(|p| p.until_ms > now_ms()).map(|p| PairingCode { code: p.code, until_ms: p.until_ms, wrong: p.wrong })
    }

    /// Open a pairing window with a new 6-digit code (any code shown before stops working).
    pub fn open_pairing(&self) -> Result<PairingCode> {
        let code = format!("{:06}", uuid::Uuid::new_v4().as_u128() % 1_000_000);
        let until_ms = now_ms() + PAIR_WINDOW.as_millis() as f64;
        self.update(|s| s.pairing = Some(StoredPairing { code: code.clone(), until_ms, wrong: 0 }))?;
        Ok(PairingCode { code, until_ms, wrong: 0 })
    }

    /// Stop showing the code: no phone can pair until a new window opens.
    pub fn close_pairing(&self) -> Result<()> {
        self.update(|s| s.pairing = None)
    }

    /// A phone's pairing attempt. The right code pairs it (once: the window closes) and returns its
    /// new token, which only that phone gets.
    pub fn pair(&self, code: &str, name: &str, ip: IpAddr) -> Result<std::result::Result<(String, PairedPhone), PairRefusal>> {
        self.update(|s| {
            let Some(p) = s.pairing.as_mut().filter(|p| p.until_ms > now_ms()) else {
                s.pairing = None;
                return Err(PairRefusal::Closed);
            };
            if !same(code.trim(), &p.code) {
                p.wrong += 1;
                if p.wrong >= PAIR_TRIES {
                    s.pairing = None;
                    return Err(PairRefusal::Burned);
                }
                return Err(PairRefusal::Wrong { left: PAIR_TRIES - p.wrong });
            }
            s.pairing = None;
            let r = random32();
            let token = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, r);
            let id = blake3::hash(&r).to_hex()[..12].to_string();
            let phone = StoredPhone {
                id,
                name: clean_name(name),
                token_hash: token_hash(&token),
                paired_ms: now_ms(),
                last_ms: None,
                address: Some(ip.to_string()),
            };
            let shown = shown(&phone);
            s.phones.push(phone);
            Ok((token, shown))
        })
    }

    /// The phone this token belongs to.
    pub fn authorize(&self, token: &str) -> Option<PairedPhone> {
        if token.is_empty() {
            return None;
        }
        let h = token_hash(token);
        // Every stored hash is compared, so the time taken says nothing about which one matched.
        let mut found = None;
        for p in &self.load().phones {
            if same(&p.token_hash, &h) {
                found = Some(shown(p));
            }
        }
        found
    }

    /// The paired phone that last used this address.
    pub fn at_address(&self, ip: IpAddr) -> Option<PairedPhone> {
        let ip = ip.to_string();
        self.load().phones.iter().find(|p| p.address.as_deref() == Some(ip.as_str())).map(shown)
    }

    /// A shot arrived from `id` at `ip`.
    pub fn arrived(&self, id: &str, ip: IpAddr) -> Result<()> {
        self.update(|s| {
            if let Some(p) = s.phones.iter_mut().find(|p| p.id == id) {
                p.last_ms = Some(now_ms());
                p.address = Some(ip.to_string());
            }
        })
    }

    /// Forget phones by id or name (`None`: every one). Returns those forgotten.
    pub fn forget(&self, which: Option<&str>) -> Result<Vec<PairedPhone>> {
        self.update(|s| {
            let (gone, kept): (Vec<_>, Vec<_>) = s.phones.drain(..).partition(|p| which.is_none_or(|w| p.id == w || p.name == w));
            s.phones = kept;
            gone.iter().map(shown).collect()
        })
    }
}

fn shown(p: &StoredPhone) -> PairedPhone {
    PairedPhone { id: p.id.clone(), name: p.name.clone(), paired_ms: p.paired_ms, last_ms: p.last_ms, address: p.address.clone() }
}

/// A phone's name as it gave it: no control characters, at most 64 characters, "phone" if empty.
fn clean_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    let n = n.trim();
    if n.is_empty() { "phone".into() } else { n.to_string() }
}

/// [`crate::records::write_atomic`], readable by this user alone (the file names the paired phones).
pub(crate) fn write_private(p: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = p.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let r = (|| -> Result<()> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, p)?;
        Ok(())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

// ======================= what the receiver reports =======================

/// What the phone receiver reports as it happens (for the tether bar, see `status::Tracker::phone`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhoneEvent {
    /// A paired phone is there: it pinged `/health` (from the address it last sent from, or with its
    /// token) or sent a shot.
    Seen { phone: String, ip: IpAddr },
    /// A phone paired.
    Paired { phone: String, ip: IpAddr },
    /// A wrong pairing code; `left` tries before the code is burned.
    WrongCode { ip: IpAddr, left: u32 },
    /// The last wrong code: the code is burned.
    CodeBurned { ip: IpAddr },
    /// An upload without a token this computer gave (a phone paired with another computer, or
    /// forgotten here).
    Unpaired { ip: IpAddr },
    /// An upload stopped arriving (the phone walked out of range) or was cut off; nothing was kept.
    Stalled { ip: IpAddr, why: String },
}

// ======================= the receiver =======================

/// The running phone receiver's switch and stop. Clones share it.
#[derive(Clone)]
pub struct PhoneControl(Arc<Ctl>);

struct Ctl {
    on: AtomicBool,
    stop: AtomicBool,
    phones: Phones,
    /// What the phone shows it's paired with ("Siftshot on Studio Mac").
    name: RwLock<String>,
}

impl std::fmt::Debug for PhoneControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhoneControl").field("on", &self.is_on()).finish_non_exhaustive()
    }
}

impl PhoneControl {
    /// Switched on, with this store of paired phones, showing phones `name`.
    pub fn new(phones: Phones, name: &str) -> PhoneControl {
        PhoneControl(Arc::new(Ctl { on: AtomicBool::new(true), stop: AtomicBool::new(false), phones, name: RwLock::new(name.to_string()) }))
    }
    /// Turn shots away (503: the phone keeps them in its outbox and sends them again) or take them.
    pub fn set_on(&self, on: bool) {
        self.0.on.store(on, Ordering::SeqCst);
    }
    pub fn is_on(&self) -> bool {
        self.0.on.load(Ordering::SeqCst)
    }
    /// Stop serving: [`serve_bound`] returns (its port is free once it has).
    pub fn stop(&self) {
        self.0.stop.store(true, Ordering::SeqCst);
    }
    pub fn is_stopped(&self) -> bool {
        self.0.stop.load(Ordering::SeqCst)
    }
    pub fn phones(&self) -> &Phones {
        &self.0.phones
    }
    fn name(&self) -> String {
        self.0.name.read().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// Bonjour's instance name for this computer ("Siftshot on Studio Mac"): what the apps list. At most
/// 63 bytes, without dots or control characters.
pub fn instance_name(device: &str) -> String {
    let cleaned: String = format!("Siftshot on {device}").chars().map(|c| if c.is_control() || c == '.' { '-' } else { c }).collect();
    let mut out = String::new();
    for c in cleaned.chars() {
        if out.len() + c.len_utf8() > 63 {
            break;
        }
        out.push(c);
    }
    out
}

/// May siftshot use the local network (listen beyond loopback, Bonjour) for `what`? Always, except
/// under test (`SIFTSHOT_TEST_INSTANCE`) unless `SIFTSHOT_TEST_NETWORK=1` asks for it: macOS asks the
/// user before an app touches the local network, and a test must never cause that. Every use is
/// logged as `siftshot: local network: <what>` (the UI test asserts there was none), as the app's own
/// gate (`app/src/sync.rs`).
pub fn may_use_local_network(what: &str) -> bool {
    let allowed =
        network_allowed(std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some(), std::env::var_os("SIFTSHOT_TEST_NETWORK").is_some());
    if allowed {
        tracing::info!("siftshot: local network: {what}");
    }
    allowed
}

fn network_allowed(test_instance: bool, test_network: bool) -> bool {
    !test_instance || test_network
}

/// Where the receiver listens on `port`: every address, or loopback alone where the local network
/// may not be used ([`may_use_local_network`]).
pub fn listen_addr(port: u16) -> SocketAddr {
    let ip = if may_use_local_network("phone receiver (shutterdrop)") { [0, 0, 0, 0] } else { [127, 0, 0, 1] };
    SocketAddr::from((ip, port))
}

/// A Bonjour advertisement of `_shutterdrop._tcp`; withdrawn when dropped.
pub struct Advert {
    daemon: mdns_sd::ServiceDaemon,
    fullname: String,
}

impl Drop for Advert {
    fn drop(&mut self) {
        if let Ok(rx) = self.daemon.unregister(&self.fullname) {
            let _ = rx.recv_timeout(Duration::from_secs(1));
        }
        let _ = self.daemon.shutdown();
    }
}

/// Advertise the receiver on `port` as `name` ([`instance_name`]) so the apps find it. `None` (and
/// nothing sent) where the local network may not be used ([`may_use_local_network`]).
pub fn advertise(name: &str, port: u16) -> Result<Option<Advert>> {
    if !may_use_local_network("Bonjour advertisement (shutterdrop)") {
        return Ok(None);
    }
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let id = crate::config::device_id();
    let host = format!("siftshot-phone-{}.local.", id.get(..8).unwrap_or(&id));
    let info = mdns_sd::ServiceInfo::new(SERVICE, name, &host, "", port, &[("version", "1")][..])?.enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon.register(info)?;
    Ok(Some(Advert { daemon, fullname }))
}

/// Serve phones on `listener` until `control` is stopped. Each shot is written into `staging` (under
/// a hidden `.part` name, synced, then renamed) and handed to `on_upload`; what phones do goes to
/// `on_event`. An upload that receives nothing for `stall` fails and leaves nothing behind.
pub fn serve_bound(
    listener: TcpListener,
    control: &PhoneControl,
    staging: &Path,
    stall: Duration,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
    on_event: impl Fn(PhoneEvent) + Send + Sync + 'static,
) -> Result<()> {
    std::fs::create_dir_all(staging)?;
    clean_parts(staging);
    let ctx = Arc::new(Ctx {
        control: control.clone(),
        staging: staging.to_path_buf(),
        on_upload: Box::new(on_upload),
        on_event: Box::new(on_event),
    });
    listener.set_nonblocking(true)?;
    let active = Arc::new(AtomicUsize::new(0));
    struct Slot(Arc<AtomicUsize>);
    impl Drop for Slot {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }
    while !control.0.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                // Accepted sockets inherit non-blocking mode on macOS and the BSDs.
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                if active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    // Busy: the phone retries (its shot stays in its outbox).
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                    let _ = respond(&stream, &Reply::new(503, json_error("busy: try again in a moment")));
                    continue;
                }
                if stream.set_read_timeout(Some(stall)).is_err() || stream.set_write_timeout(Some(stall)).is_err() {
                    continue;
                }
                active.fetch_add(1, Ordering::SeqCst);
                let (slot, ctx) = (Slot(active.clone()), ctx.clone());
                let _ = std::thread::Builder::new().name("phone-conn".into()).spawn(move || {
                    let _slot = slot;
                    ctx.connection(stream, peer.ip());
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                tracing::warn!("siftshot: phone receiver: accept: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Ok(())
}

/// Bind the phone port now, so a port that's taken is reported straight away (see [`super::bind`]).
pub fn bind(addr: SocketAddr) -> Result<TcpListener> {
    super::bind(addr)
}

/// Uploads cut off by a crash leave `.phone-*.part` files: cleared when the receiver starts.
fn clean_parts(staging: &Path) {
    if let Ok(rd) = std::fs::read_dir(staging) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(".phone-") && n.ends_with(".part") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

struct Ctx {
    control: PhoneControl,
    staging: PathBuf,
    on_upload: Box<dyn Fn(PathBuf) + Send + Sync>,
    on_event: Box<dyn Fn(PhoneEvent) + Send + Sync>,
}

/// A request line and headers (names lowercased).
#[derive(Debug)]
struct Head {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    len: Option<u64>,
}

impl Head {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
    fn bearer(&self) -> Option<&str> {
        let v = self.header("authorization")?;
        let (scheme, token) = v.split_once(' ')?;
        scheme.eq_ignore_ascii_case("bearer").then(|| token.trim())
    }
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    /// Read the rest of the body before answering (up to [`MAX_BODY`]), so a phone that sends
    /// without waiting sees the answer rather than a reset.
    drain: bool,
}

impl Reply {
    fn new(status: u16, v: serde_json::Value) -> Reply {
        Reply { status, body: serde_json::to_vec(&v).unwrap_or_default(), drain: false }
    }
    fn drained(mut self) -> Reply {
        self.drain = true;
        self
    }
}

fn json_error(msg: &str) -> serde_json::Value {
    serde_json::json!({ "error": msg })
}

fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

fn respond(mut w: &TcpStream, r: &Reply) -> std::io::Result<()> {
    let mut b = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        r.status,
        reason(r.status),
        r.body.len()
    )
    .into_bytes();
    b.extend_from_slice(&r.body);
    w.write_all(&b)?;
    w.flush()
}

/// A malformed request: its status and why.
type Bad = (u16, String);

/// Read a request line and headers (at most [`MAX_HEAD`] bytes). `Ok(None)`: closed before a request.
fn read_head(r: &mut impl BufRead) -> std::result::Result<Option<Head>, Bad> {
    let mut lines: Vec<String> = vec![];
    let mut total = 0;
    loop {
        let mut line = Vec::new();
        let n = r.by_ref().take((MAX_HEAD - total + 1) as u64).read_until(b'\n', &mut line).map_err(|e| {
            let quiet = matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut);
            (if quiet { 408 } else { 400 }, if quiet { "the phone sent nothing".to_string() } else { e.to_string() })
        })?;
        if n == 0 {
            return if lines.is_empty() { Ok(None) } else { Err((400, "connection closed mid-request".into())) };
        }
        total += n;
        if total > MAX_HEAD {
            return Err((431, "request headers too long".into()));
        }
        if !line.ends_with(b"\n") {
            return Err((400, "connection closed mid-request".into()));
        }
        let line = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
        if line.is_empty() {
            if lines.is_empty() {
                continue;
            }
            break;
        }
        lines.push(line);
    }
    let mut first = lines[0].split(' ');
    let (Some(method), Some(target), Some(version)) = (first.next(), first.next(), first.next()) else {
        return Err((400, "bad request line".into()));
    };
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return Err((400, "bad request line".into()));
    }
    let mut headers = HashMap::new();
    for l in &lines[1..] {
        let (k, v) = l.split_once(':').ok_or((400, "bad header".to_string()))?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    if headers.contains_key("transfer-encoding") {
        return Err((411, "Content-Length required (chunked bodies aren't supported)".into()));
    }
    let len = match headers.get("content-length") {
        Some(v) => Some(v.parse::<u64>().map_err(|_| (400, "invalid Content-Length".to_string()))?),
        None => None,
    };
    let path = target.split(['?', '#']).next().unwrap_or("").to_string();
    Ok(Some(Head { method: method.to_ascii_uppercase(), path, headers, len }))
}

impl Ctx {
    fn event(&self, e: PhoneEvent) {
        (self.on_event)(e)
    }

    /// One connection, one request.
    fn connection(&self, stream: TcpStream, ip: IpAddr) {
        let Ok(rd) = stream.try_clone() else { return };
        let mut r = BufReader::with_capacity(64 << 10, rd);
        let head = match read_head(&mut r) {
            Ok(Some(h)) => h,
            Ok(None) => return,
            Err((status, why)) => {
                let _ = respond(&stream, &Reply::new(status, json_error(&why)));
                return;
            }
        };
        let len = head.len.unwrap_or(0);
        let mut body = (&mut r).take(len);
        let reply = match (head.method.as_str(), head.path.as_str()) {
            ("GET", "/health") => self.health(&head, ip),
            ("POST", "/pair") => self.pair(&head, &mut body, ip),
            ("POST", "/submit") => self.submit(&head, &mut body, &stream, ip),
            (_, "/health" | "/pair" | "/submit") => Reply::new(405, json_error("method not allowed")),
            _ => Reply::new(404, json_error("not found")),
        };
        // A refused shot from a phone that sends its whole body before reading: read it first, so the
        // phone sees the answer rather than a reset. One waiting for `100 Continue` sent nothing more.
        let waits = head.header("expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue"));
        if reply.drain && !waits {
            let _ = std::io::copy(&mut (&mut body).take(MAX_BODY), &mut std::io::sink());
        }
        let _ = respond(&stream, &reply);
        // The answer goes first (FIN), then whatever is still on its way is read for a moment, so
        // closing never resets the connection before the phone has read the answer.
        let _ = stream.shutdown(std::net::Shutdown::Write);
        if body.limit() > 0 && stream.set_read_timeout(Some(Duration::from_secs(1))).is_ok() {
            let _ = std::io::copy(&mut body.take(1 << 20), &mut std::io::sink());
        }
    }

    fn health(&self, h: &Head, ip: IpAddr) -> Reply {
        let phones = self.control.phones();
        if let Some(p) = h.bearer().and_then(|t| phones.authorize(t)) {
            self.event(PhoneEvent::Seen { phone: p.name.clone(), ip });
            return Reply::new(200, serde_json::json!({ "ok": true, "peer": p.name, "paired": true }));
        }
        // The apps ping without their token: a ping from where a paired phone last sent is that phone.
        if let Some(p) = phones.at_address(ip) {
            self.event(PhoneEvent::Seen { phone: p.name, ip });
        }
        Reply::new(200, serde_json::json!({ "ok": true }))
    }

    fn pair(&self, h: &Head, body: &mut impl Read, ip: IpAddr) -> Reply {
        let Some(len) = h.len.filter(|n| *n <= MAX_PAIR_BODY) else {
            return Reply::new(400, json_error("invalid request"));
        };
        let mut b = Vec::with_capacity(len as usize);
        if body.read_to_end(&mut b).is_err() || b.len() as u64 != len {
            return Reply::new(400, json_error("client disconnected"));
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(if b.is_empty() { b"{}" } else { &b }) else {
            return Reply::new(400, json_error("expected JSON"));
        };
        let code = v.get("code").and_then(|c| c.as_str()).unwrap_or_default();
        let name = v.get("peerName").and_then(|c| c.as_str()).unwrap_or_default();
        match self.control.phones().pair(code, name, ip) {
            Err(e) => {
                tracing::warn!("siftshot: phone receiver: can't record a pairing: {e:#}");
                Reply::new(500, json_error("couldn't save the pairing"))
            }
            Ok(Ok((token, phone))) => {
                tracing::info!("siftshot: phone receiver: paired with {} from {ip}", phone.name);
                self.event(PhoneEvent::Paired { phone: phone.name, ip });
                Reply::new(200, serde_json::json!({ "secret": token, "peer": self.control.name() }))
            }
            Ok(Err(PairRefusal::Closed)) => Reply::new(403, json_error("pairing not open on receiver")),
            Ok(Err(PairRefusal::Wrong { left })) => {
                self.event(PhoneEvent::WrongCode { ip, left });
                Reply::new(403, json_error("wrong code"))
            }
            Ok(Err(PairRefusal::Burned)) => {
                self.event(PhoneEvent::CodeBurned { ip });
                Reply::new(403, json_error("wrong code: too many tries, start pairing again on the computer"))
            }
        }
    }

    fn submit(&self, h: &Head, body: &mut impl Read, stream: &TcpStream, ip: IpAddr) -> Reply {
        let Some(phone) = h.bearer().and_then(|t| self.control.phones().authorize(t)) else {
            self.event(PhoneEvent::Unpaired { ip });
            return Reply::new(401, json_error("unauthorized")).drained();
        };
        if !self.control.is_on() {
            return Reply::new(503, json_error("paused on the computer: the phone sends it again later")).drained();
        }
        let ctype = h.header("content-type").unwrap_or_default();
        if !ctype.to_ascii_lowercase().starts_with("multipart/form-data") {
            return Reply::new(400, json_error("expected multipart/form-data")).drained();
        }
        let Some(boundary) = boundary_of(ctype) else {
            return Reply::new(400, json_error("missing boundary")).drained();
        };
        let Some(len) = h.len else {
            return Reply::new(411, json_error("Content-Length required"));
        };
        if len > MAX_BODY {
            return Reply::new(413, json_error(&format!("body too large (>{MAX_BODY} bytes)")));
        }
        if h.header("expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue")) {
            let mut w = stream;
            if w.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").and_then(|()| w.flush()).is_err() {
                return Reply::new(400, json_error("client disconnected"));
            }
        }
        static N: AtomicU64 = AtomicU64::new(0);
        let part = self.staging.join(format!(".phone-{}-{}.part", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let got = (|| -> std::io::Result<Got> {
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
            let mut out = Sniff { f: &mut f, head: Vec::new(), n: 0 };
            let got = photo_part(body, &boundary, &mut out)?;
            let (head, n) = (std::mem::take(&mut out.head), out.n);
            f.sync_all()?;
            Ok(match got {
                false => Got::Missing,
                true if n == 0 => Got::Empty,
                true => Got::Photo(head),
            })
        })();
        let fail = |status: u16, why: &str| {
            let _ = std::fs::remove_file(&part);
            Reply::new(status, json_error(why))
        };
        let ext = match got {
            Ok(Got::Photo(head)) => match sniff(&head) {
                Some(ext) => ext,
                None => return fail(415, "not a photo (JPEG, HEIC or PNG)"),
            },
            Ok(Got::Missing) => return fail(400, "missing photo part"),
            Ok(Got::Empty) => return fail(400, "empty photo part"),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::UnexpectedEof
                ) =>
            {
                let why = if e.kind() == std::io::ErrorKind::UnexpectedEof {
                    "the phone stopped sending mid-shot".to_string()
                } else {
                    format!("the phone sent nothing for {} s", stream.read_timeout().ok().flatten().unwrap_or_default().as_secs())
                };
                self.event(PhoneEvent::Stalled { ip, why: why.clone() });
                return fail(408, &why);
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return fail(400, &e.to_string()),
            Err(e) => return fail(500, &format!("couldn't write the shot: {e}")),
        };
        let to = free_name(&self.staging, &arrival_name(ext));
        if let Err(e) = std::fs::rename(&part, &to) {
            return fail(500, &format!("couldn't keep the shot: {e}"));
        }
        let job = to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if let Err(e) = self.control.phones().arrived(&phone.id, ip) {
            tracing::warn!("siftshot: phone receiver: {e:#}");
        }
        self.event(PhoneEvent::Seen { phone: phone.name, ip });
        (self.on_upload)(to);
        Reply::new(200, serde_json::json!({ "jobId": job, "accepted": true }))
    }
}

enum Got {
    Photo(Vec<u8>),
    Missing,
    Empty,
}

/// A writer that counts what it writes and keeps the first bytes (to tell the file's type).
struct Sniff<'a> {
    f: &'a mut std::fs::File,
    head: Vec<u8>,
    n: u64,
}

impl Write for Sniff<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.f.write(b)?;
        if self.head.len() < 16 {
            let take = (16 - self.head.len()).min(n);
            self.head.extend_from_slice(&b[..take]);
        }
        self.n += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.f.flush()
    }
}

/// A multipart body's boundary, from its Content-Type.
fn boundary_of(content_type: &str) -> Option<String> {
    content_type.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        let v = v.trim().trim_matches('"');
        (k.trim().eq_ignore_ascii_case("boundary") && !v.is_empty() && v.len() <= 200).then(|| v.to_string())
    })
}

/// What a shot is, from its first bytes: `jpg`, `heic` or `png`; `None` for anything else.
fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0xFF, 0xD8]) {
        return Some("jpg");
    }
    if b.starts_with(b"\x89PNG") {
        return Some("png");
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        let brand = &b[8..12];
        if [&b"heic"[..], b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1"].contains(&brand) {
            return Some("heic");
        }
    }
    None
}

/// The name a shot gets in staging: its arrival time, as phone cameras name theirs
/// (`IMG_20261129_143012_123.heic`); `free_name` adds `_1` if two arrive in the same millisecond.
fn arrival_name(ext: &str) -> String {
    format!("IMG_{}.{ext}", chrono::Local::now().format("%Y%m%d_%H%M%S_%3f"))
}

/// Read a multipart body up to its `photo` part and write that part's contents to `out`. Returns
/// whether there was one. Streams: nothing is held in memory but a 64 KB window. Lines may end in
/// CR LF or a lone LF (as the reference receiver accepts); a part's contents are never changed.
fn photo_part(r: &mut impl Read, boundary: &str, out: &mut impl Write) -> std::io::Result<bool> {
    let mut p = Parts { r, buf: Vec::with_capacity(128 << 10), pos: 0, eof: false };
    let dash = format!("--{boundary}");
    // The preamble, up to the first boundary line.
    let mut skipped = 0;
    loop {
        let Some(line) = p.line(8 << 10)? else { return Ok(false) };
        skipped += line.len();
        let l = trim_eol(&line);
        if l == dash.as_bytes() {
            break;
        }
        if l == format!("{dash}--").as_bytes() || skipped > 64 << 10 {
            return Ok(false);
        }
    }
    let delim = format!("\n{dash}").into_bytes();
    loop {
        // The part's headers, up to a blank line.
        let mut name = None;
        let mut total = 0;
        loop {
            let Some(line) = p.line(8 << 10)? else { return Err(eof()) };
            total += line.len();
            if total > 16 << 10 {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "part headers too long"));
            }
            let l = trim_eol(&line);
            if l.is_empty() {
                break;
            }
            let l = String::from_utf8_lossy(l);
            if let Some((k, v)) = l.split_once(':')
                && k.trim().eq_ignore_ascii_case("content-disposition")
            {
                name = disposition_name(v);
            }
        }
        let is_photo = name.as_deref() == Some("photo");
        let found = if is_photo { p.copy_until(&delim, out)? } else { p.copy_until(&delim, &mut std::io::sink())? };
        if !found {
            return Err(eof());
        }
        if is_photo {
            return Ok(true);
        }
        // After a boundary: "--" ends the body, else the line ends and the next part starts.
        let Some(rest) = p.line(8 << 10)? else { return Err(eof()) };
        if rest.starts_with(b"--") {
            return Ok(false);
        }
    }
}

fn eof() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the body ended mid-part")
}

fn trim_eol(l: &[u8]) -> &[u8] {
    let l = l.strip_suffix(b"\n").unwrap_or(l);
    l.strip_suffix(b"\r").unwrap_or(l)
}

/// The `name` parameter of a Content-Disposition value (`form-data; name="photo"; filename="x.heic"`).
fn disposition_name(v: &str) -> Option<String> {
    v.split(';').skip(1).find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.trim().eq_ignore_ascii_case("name").then(|| v.trim().trim_matches('"').to_string())
    })
}

/// A read buffer over the body for [`photo_part`].
struct Parts<'a, R> {
    r: &'a mut R,
    buf: Vec<u8>,
    pos: usize,
    eof: bool,
}

impl<R: Read> Parts<'_, R> {
    /// Read more; false at the end of the body.
    fn fill(&mut self) -> std::io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        if self.pos > 0 {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        let old = self.buf.len();
        self.buf.resize(old + (64 << 10), 0);
        let n = loop {
            let r = self.r.read(&mut self.buf[old..]);
            if !matches!(&r, Err(e) if e.kind() == std::io::ErrorKind::Interrupted) {
                break r;
            }
        };
        let n = match n {
            Ok(n) => n,
            Err(e) => {
                self.buf.truncate(old);
                return Err(e);
            }
        };
        self.buf.truncate(old + n);
        if n == 0 {
            self.eof = true;
        }
        Ok(n > 0)
    }

    /// The next line, with its line end (at most `max` bytes); `None` at the end of the body.
    fn line(&mut self, max: usize) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(i) = self.buf[self.pos..].iter().position(|&b| b == b'\n') {
                let l = self.buf[self.pos..self.pos + i + 1].to_vec();
                self.pos += i + 1;
                return Ok(Some(l));
            }
            if self.buf.len() - self.pos > max {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long in the body"));
            }
            if !self.fill()? {
                return if self.pos < self.buf.len() { Err(eof()) } else { Ok(None) };
            }
        }
    }

    /// Copy until `delim` (`\n--boundary`), which is consumed; a CR just before it belongs to the
    /// line end, not the contents. False if the body ends first.
    fn copy_until(&mut self, delim: &[u8], out: &mut impl Write) -> std::io::Result<bool> {
        loop {
            let hay = &self.buf[self.pos..];
            let mut from = 0;
            let mut hit = None;
            while let Some(i) = hay[from..].iter().position(|&b| b == b'\n') {
                let at = from + i;
                if hay.len() - at < delim.len() {
                    break; // maybe the boundary, cut off: read more first
                }
                if hay[at..].starts_with(delim) {
                    hit = Some(at);
                    break;
                }
                from = at + 1;
            }
            if let Some(at) = hit {
                let end = if at > 0 && hay[at - 1] == b'\r' { at - 1 } else { at };
                out.write_all(&hay[..end])?;
                self.pos += at + delim.len();
                return Ok(true);
            }
            // Keep the last `delim.len()` bytes (a boundary cut off by the read, and the CR before it).
            let keep = delim.len().min(hay.len());
            let safe = hay.len() - keep;
            out.write_all(&hay[..safe])?;
            self.pos += safe;
            if !self.fill()? {
                return Ok(false);
            }
        }
    }
}

/// The pairing code to show, split in two for reading aloud ("482 917").
pub fn spaced(code: &str) -> String {
    if code.len() == 6 { format!("{} {}", &code[..3], &code[3..]) } else { code.to_string() }
}

#[cfg(test)]
mod tests;
