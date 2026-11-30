//! Tethered shooting without controlling the camera: the camera's own FTP transfer sends each
//! shot as it's taken (Sony: MENU → Network → Transfer/Remote → FTP Transfer Func.; Nikon, Canon
//! and others likewise; over Wi-Fi, wired LAN or USB), siftshot receives it and files it like a card
//! import. A camera on USB ([`usb`]) and a phone running Shutterdrop ([`phone`]) are the other
//! sources (one at a time, `TetherSettings::source`); all three land in the same staging folder.
//!
//! The FTP server is [libunftp](https://github.com/bolcom/libunftp) (Apache-2.0), see [`serve_on`]:
//! uploads arrive in `<library>/.siftshot/tether/.incoming` and move into the staging folder only
//! once complete, so the importer never sees half a file. When uploads pause for a moment, the
//! [`Importer`] runs the normal import plan in move mode: dated folders (and segments), checksums,
//! the ledger (so importing the card afterwards skips these shots), RAW+JPEG rules.
//!
//! Plain FTP, passive mode: the password crosses the local network in clear, as with any camera FTP
//! without TLS. The one login only reaches `.incoming`; nothing already received can be read back.

pub mod phone;
pub mod status;
pub mod usb;

pub use status::{FtpEvent, Refusal, TetherState, TetherStatus, Tracker};

use crate::config::{Settings, TetherSettings};
use crate::plan::{self, Mode, PlanOptions, Progress, Skip};
use anyhow::{Result, anyhow};
use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::Duration;

/// Wrong passwords allowed (per user and address) before that login is locked for a while.
pub const MAX_LOGIN_TRIES: u32 = 3;
/// A camera that stops talking for this long is disconnected (it reconnects for the next shot).
const IDLE: Duration = Duration::from_secs(300);
/// Import once uploads have paused this long (a RAW and its JPEG arrive back to back).
const SETTLE: Duration = Duration::from_secs(2);
/// An upload that receives nothing for this long has failed: a camera that walks out of Wi-Fi range
/// just goes silent (no reset arrives), and libunftp would otherwise wait 5 minutes on it.
pub const STALL: Duration = Duration::from_secs(30);

/// Where uploads wait to be imported: on the photo library's drive, so moving them in is a rename.
pub fn staging_dir(settings: &Settings) -> Option<PathBuf> {
    let dest = settings.photos.dest.as_ref().or(settings.videos.dest.as_ref())?;
    Some(dest.join(crate::library::STATE_DIR).join("tether"))
}

/// Fill in a password the first time; returns true if the settings changed (save them).
pub fn ensure_password(t: &mut TetherSettings) -> bool {
    if t.password.is_empty() {
        t.password = new_password();
        return true;
    }
    false
}

/// Letters a camera's dial can reach quickly that can't be misread: lowercase, without l, i, o
/// (1, l and I; 0 and o).
const PASSWORD_LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz";

/// A password made to be typed on a camera: 8 lowercase letters in two groups ("kmrt-vbza"),
/// ~36 bits, enough for a login that locks after [`MAX_LOGIN_TRIES`] wrong tries.
pub fn new_password() -> String {
    // A v4 UUID's random bytes (6 and 8 carry its version and variant bits).
    let bytes = *uuid::Uuid::new_v4().as_bytes();
    let mut s = String::with_capacity(9);
    for (i, b) in [0, 1, 2, 3, 4, 5, 7, 9].map(|k| bytes[k]).iter().enumerate() {
        if i == 4 {
            s.push('-');
        }
        s.push(PASSWORD_LETTERS[*b as usize % PASSWORD_LETTERS.len()] as char);
    }
    s
}

/// This computer's address on the local network, for the camera's "Host Name" setting: the best
/// of [`host_addresses`]. A VPN or other tunnel is never chosen while a real network is up (the
/// camera can't reach a tunnel's address); without any real network, the route to the internet decides.
pub fn local_ip() -> Option<IpAddr> {
    host_addresses().first().and_then(|a| a.ip.parse().ok()).or_else(routed_ip)
}

/// How a camera reaches one of this computer's addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub enum AddressKind {
    /// Wi-Fi or Ethernet through a router or hotspot (the usual case).
    Network,
    /// A network this computer shares itself: macOS Internet Sharing's `bridge…` adapter (also
    /// used by virtual machines, so it comes after real networks).
    Sharing,
    /// A self-assigned 169.254.x.x address: a camera cabled straight to this computer with no
    /// router; the camera needs a fixed address in the same range.
    DirectCable,
}

/// One address the camera's "Host Name" could be, with its adapter's name ("en0", "Wi-Fi").
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, specta::Type)]
pub struct HostAddress {
    pub adapter: String,
    pub ip: String,
    pub kind: AddressKind,
}

/// Every IPv4 address a camera could reach, best first (see [`camera_reachable`]).
pub fn host_addresses() -> Vec<HostAddress> {
    let all = if_addrs::get_if_addrs().unwrap_or_default().into_iter().map(|i| (i.name, i.addr.ip())).collect::<Vec<_>>();
    camera_reachable(all)
}

/// The address the OS would use to reach the internet (only a fallback: with a VPN up, that's the tunnel).
fn routed_ip() -> Option<IpAddr> {
    // Routing only: nothing is sent.
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

/// Tunnels and virtual adapters, by interface name (macOS/Linux) or adapter friendly name (Windows).
pub(crate) fn virtual_adapter(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    const PREFIXES: [&str; 20] = [
        "utun",
        "tun",
        "tap",
        "wg",
        "ipsec",
        "ppp",
        "gif",
        "stf",
        "awdl",
        "llw",
        "anpi",
        "ap1",
        "docker",
        "br-",
        "veth",
        "vmnet",
        "vboxnet",
        "virbr",
        "zt",
        "tailscale",
    ];
    const WORDS: [&str; 10] = ["vpn", "virtual", "vethernet", "wsl", "hyper-v", "tailscale", "wireguard", "zerotier", "loopback", "tap-"];
    PREFIXES.iter().any(|p| n.starts_with(p)) || WORDS.iter().any(|w| n.contains(w))
}

/// Pure part of [`host_addresses`]: keep IPv4 addresses a camera can reach, real networks first
/// (private RFC 1918 ranges before others), then macOS Internet Sharing bridges, then self-assigned
/// link-local addresses (a camera cabled straight in); by name within each for a stable order.
fn camera_reachable(all: Vec<(String, IpAddr)>) -> Vec<HostAddress> {
    let mut v: Vec<(AddressKind, bool, String, std::net::Ipv4Addr)> = all
        .into_iter()
        .filter_map(|(name, ip)| {
            let IpAddr::V4(v4) = ip else { return None };
            if v4.is_loopback() || v4.is_unspecified() || virtual_adapter(&name) {
                return None;
            }
            let kind = if v4.is_link_local() {
                AddressKind::DirectCable
            } else if name.to_ascii_lowercase().starts_with("bridge") {
                // Internet Sharing hands out private addresses; anything else on a bridge isn't for a camera.
                if !v4.is_private() {
                    return None;
                }
                AddressKind::Sharing
            } else {
                AddressKind::Network
            };
            Some((kind, !v4.is_private(), name, v4))
        })
        .collect();
    v.sort();
    v.dedup();
    v.into_iter().map(|(kind, _, adapter, ip)| HostAddress { adapter, ip: ip.to_string(), kind }).collect()
}

/// What the app's Settings sheet shows for setting up the camera.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct TetherInfo {
    /// This computer's address on the network (the camera's "Host Name").
    pub host: Option<String>,
    /// Every address the camera could use, best first, with adapter names.
    pub addresses: Vec<HostAddress>,
    /// The address the last camera connected to (one of `addresses`).
    pub camera_used: Option<String>,
    pub port: u16,
    pub user: String,
    pub password: String,
    /// Receiving (FTP listening, or USB with FTP failed), switched on and not paused: segments work.
    pub running: bool,
    /// Switched on (the tether bar shows, even when receiving failed).
    pub enabled: bool,
    /// What the tether bar says.
    pub status: TetherStatus,
    /// Why it isn't (port taken, no library…).
    pub error: Option<String>,
    /// The segment new shots go into, and its day folder (library-relative).
    pub segment: Option<crate::segments::Segment>,
    pub segment_day: Option<String>,
    /// Where shots come from.
    pub source: crate::config::TetherSource,
    /// Phones (`None`: another source is chosen).
    pub phone: Option<phone::PhoneInfo>,
    /// Cameras on USB (`None`: receiving over USB is off).
    pub usb: Option<usb::UsbStatus>,
}

/// What the importer did with one batch of uploads.
#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct Batch {
    /// Files filed into the library.
    pub imported: usize,
    /// Day folders they went into (library-relative, `2026/2026-11-24`).
    pub days: Vec<String>,
    /// Already in the library or left out by your import rules (stay in staging).
    pub skipped: usize,
    pub errors: Vec<String>,
    /// The segment they were filed into (`None`: the day folder itself).
    pub segment: Option<crate::segments::Segment>,
    /// Where each filed file is now (full paths).
    pub paths: Vec<String>,
    /// Shots (a RAW and its JPEG count once) now in the folder this batch went into: the segment,
    /// or the day folder. `None` when nothing was filed.
    pub in_segment: Option<u32>,
    /// Files still waiting in staging after this batch (not filed because of `errors`; they're
    /// tried again with the next batch).
    pub waiting: usize,
}

/// Imports whatever is in `staging` whenever uploads pause. Send a path per finished upload.
pub struct Importer {
    tx: mpsc::Sender<Msg>,
}

enum Msg {
    Uploaded,
    /// Start the next segment: file what has arrived into the current one, then switch.
    Segment(Option<String>, Option<String>, mpsc::Sender<Option<crate::segments::Segment>>),
    /// Name (or rename) the current segment.
    Name(Option<String>, Option<String>, mpsc::Sender<Result<crate::segments::Segment, String>>),
    /// Stop using segments: back to the day folder.
    NoSegments(mpsc::Sender<()>),
}

impl Importer {
    pub fn start(staging: PathBuf, config: PathBuf, on_batch: impl Fn(Batch) + Send + 'static) -> Importer {
        let (tx, rx) = mpsc::channel::<Msg>();
        std::thread::spawn(move || {
            let run = |on_batch: &dyn Fn(Batch)| {
                let b = import_staged(&staging, &Settings::load_from(&config));
                if b.imported + b.skipped + b.errors.len() > 0 {
                    on_batch(b);
                }
            };
            // Anything left from last time (siftshot closed mid-shoot) goes in first.
            if has_files(&staging) {
                run(&on_batch);
            }
            let mut next = rx.recv().ok();
            while let Some(msg) = next.take() {
                match msg {
                    Msg::Uploaded => {
                        // Wait for a pause, then import everything that's there.
                        loop {
                            match rx.recv_timeout(SETTLE) {
                                Ok(Msg::Uploaded) => {}
                                Ok(m) => {
                                    next = Some(m); // a segment change: handled right after this import
                                    break;
                                }
                                Err(_) => break,
                            }
                        }
                        run(&on_batch);
                    }
                    Msg::Segment(name, place, ack) => {
                        // What arrived before the switch belongs to the segment it arrived in.
                        run(&on_batch);
                        let mut s = Settings::load_from(&config);
                        let seg = next_segment(&s, name, place);
                        s.tether.segment_day = today_rel(&s);
                        s.tether.segment = seg.clone();
                        let _ = s.save_to(&config);
                        let _ = ack.send(seg);
                    }
                    Msg::Name(name, place, ack) => {
                        run(&on_batch);
                        let _ = ack.send(name_current(&config, name, place).map_err(|e| format!("{e:#}")));
                    }
                    Msg::NoSegments(ack) => {
                        run(&on_batch);
                        let mut s = Settings::load_from(&config);
                        s.tether.segment = None;
                        s.tether.segment_day = None;
                        let _ = s.save_to(&config);
                        let _ = ack.send(());
                    }
                }
                if next.is_none() {
                    next = rx.recv().ok();
                }
            }
        });
        Importer { tx }
    }
    pub fn uploaded(&self, _path: PathBuf) {
        let _ = self.tx.send(Msg::Uploaded);
    }
    /// Start the next segment of today (`name` and `place` optional: name it later). Shots already
    /// received are filed into the current one first. Returns the segment now in use.
    pub fn new_segment(&self, name: Option<String>, place: Option<String>) -> Option<crate::segments::Segment> {
        let (ack, done) = mpsc::channel();
        self.tx.send(Msg::Segment(name, place, ack)).ok()?;
        done.recv_timeout(Duration::from_secs(600)).ok().flatten()
    }
    /// Name the current segment: renames its folder if shots are already in it.
    pub fn name_segment(&self, name: Option<String>, place: Option<String>) -> Result<crate::segments::Segment> {
        let (ack, done) = mpsc::channel();
        self.tx.send(Msg::Name(name, place, ack)).map_err(|_| anyhow!("the receiver has stopped"))?;
        done.recv_timeout(Duration::from_secs(600)).map_err(|_| anyhow!("the receiver didn't answer"))?.map_err(|e| anyhow!(e))
    }
    /// Stop using segments: new shots go to the day folder itself.
    pub fn end_segments(&self) {
        let (ack, done) = mpsc::channel();
        if self.tx.send(Msg::NoSegments(ack)).is_ok() {
            let _ = done.recv_timeout(Duration::from_secs(600));
        }
    }
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

/// Today's day folder (library-relative), as a shot taken now would be filed.
fn today_rel(s: &Settings) -> Option<String> {
    let dest = s.photos.dest.as_ref()?;
    let now = chrono::Local::now().naive_local() - chrono::Duration::hours(s.day_starts_at_hour as i64);
    let day = crate::library::day_dir_in(dest, &plan::render_layout(&s.photos.layout, now));
    day.strip_prefix(dest).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
}

/// The segment that follows the current one today. The current one is reused (renamed) if
/// nothing has arrived in it yet, so a stray Space doesn't leave gaps in the numbering.
fn next_segment(s: &Settings, name: Option<String>, place: Option<String>) -> Option<crate::segments::Segment> {
    let dest = s.photos.dest.as_ref()?;
    let rel = today_rel(s)?;
    let day = dest.join(&rel);
    let place = clean(place);
    let unused = s
        .tether
        .segment
        .as_ref()
        .filter(|c| s.tether.segment_day.as_deref() == Some(rel.as_str()) && crate::segments::find(&day, c.number).is_none());
    let number = match unused {
        Some(c) => c.number,
        None => crate::segments::next_number(&day),
    };
    Some(crate::segments::Segment { number, name: clean(name), place })
}

/// Name the current segment: in the settings, and on disk if its folder exists.
fn name_current(config: &Path, name: Option<String>, place: Option<String>) -> Result<crate::segments::Segment> {
    let mut s = Settings::load_from(config);
    let mut seg = s.tether.segment.clone().ok_or_else(|| anyhow!("no segment has been started"))?;
    seg.name = clean(name);
    seg.place = clean(place);
    if let (Some(dest), Some(rel)) = (s.photos.dest.clone(), s.tether.segment_day.clone()) {
        let day = dest.join(rel);
        if crate::segments::find(&day, seg.number).is_some() {
            crate::segments::rename(
                &dest,
                &day,
                seg.number,
                seg.name.clone(),
                seg.place.clone(),
                crate::config::lightroom_catalog(&s).as_deref(),
            )?;
        }
    }
    s.tether.segment = Some(seg.clone());
    s.save_to(config)?;
    Ok(seg)
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut r| r.any(|e| e.is_ok_and(|e| e.path().is_file() && !e.file_name().to_string_lossy().starts_with('.'))))
        .unwrap_or(false)
}

/// Staged files the import rules left out (JPEG twins when RAW only, shots already in the library)
/// move here, so they're kept but never considered again (the scan isn't recursive).
pub const LEFT_OUT: &str = "left-out";
/// The RAWs filed from staging (`group<TAB>shot time`), so a JPEG twin that arrives, or stays,
/// after its RAW was filed is still recognised as a twin.
const FILED_RAWS: &str = ".filed-raws";

/// Run the normal import, in move mode, over the staging folder.
pub fn import_staged(staging: &Path, settings: &Settings) -> Batch {
    use crate::media::Kind;
    let mut b = Batch {
        imported: 0,
        days: vec![],
        skipped: 0,
        errors: vec![],
        segment: settings.tether.segment.clone(),
        paths: vec![],
        in_segment: None,
        waiting: 0,
    };
    let filed_path = staging.join(FILED_RAWS);
    let filed: std::collections::HashSet<String> =
        std::fs::read_to_string(&filed_path).unwrap_or_default().lines().map(str::to_string).collect();
    let key = |i: &crate::media::Item| format!("{}\t{}", i.group, i.taken);
    let mut items = crate::card::scan_with(staging, false);
    if !settings.photos.keep_companions {
        let (twins, rest): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.kind == Kind::Jpeg && filed.contains(&key(i)));
        for i in &twins {
            set_aside(staging, &i.path);
        }
        b.skipped += twins.len();
        items = rest;
    }
    let raw_keys: std::collections::HashMap<PathBuf, String> =
        items.iter().filter(|i| i.kind == Kind::Raw).map(|i| (i.path.clone(), key(i))).collect();
    let mut opts = PlanOptions::from_settings(settings);
    opts.mode = Mode::Move;
    opts.segment = settings.tether.segment.clone();
    let plan = match plan::build_from_items(staging, items, &opts) {
        Ok(p) => p,
        Err(e) => {
            b.errors.push(format!("{e:#}"));
            b.waiting = waiting(staging);
            return b;
        }
    };
    let left_out: Vec<PathBuf> = plan
        .skipped
        .iter()
        .filter(|(_, s)| matches!(s, Skip::CompanionOff | Skip::AlreadyImported | Skip::Duplicate(_)))
        .map(|(i, _)| i.path.clone())
        .collect();
    b.skipped += left_out.len();
    if !plan.copies.is_empty() {
        if !plan.fits() {
            b.errors.push("not enough free space in the library".into());
            b.waiting = waiting(staging);
            return b;
        }
        let roots: Vec<PathBuf> = [&settings.photos.dest, &settings.videos.dest].into_iter().flatten().cloned().collect();
        let out = plan::execute(plan, &Progress::default());
        b.imported = out.copied;
        let mut log = String::new();
        for (from, to) in &out.moves {
            b.paths.push(to.display().to_string());
            if let Some(k) = raw_keys.get(from) {
                log.push_str(k);
                log.push('\n');
            }
            // The day folder (a segment's parent), as the library lists days.
            let day = to.parent().map(|d| if crate::segments::is_segment_dir(d) { d.parent().unwrap_or(d) } else { d });
            if let Some(day) = day
                && let Some(rel) = roots.iter().find_map(|r| day.strip_prefix(r).ok())
            {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if !b.days.contains(&rel) {
                    b.days.push(rel);
                }
            }
        }
        if !log.is_empty()
            && let Err(e) =
                std::fs::OpenOptions::new().create(true).append(true).open(&filed_path).and_then(|mut f| f.write_all(log.as_bytes()))
        {
            b.errors.push(format!("{}: {e}", filed_path.display()));
        }
        b.errors.extend(out.errors.iter().map(|(p, e)| format!("{}: {e}", p.display())));
        b.in_segment = out.moves.last().and_then(|(_, to)| to.parent()).map(count_shots);
    }
    for p in &left_out {
        set_aside(staging, p);
    }
    b.waiting = waiting(staging);
    b
}

/// Files waiting in staging to be filed (hidden files and the `left-out` folder aren't).
fn waiting(staging: &Path) -> usize {
    std::fs::read_dir(staging)
        .map(|r| r.flatten().filter(|e| e.path().is_file() && !e.file_name().to_string_lossy().starts_with('.')).count())
        .unwrap_or(0)
}

/// Shots in a folder: photos and clips, a RAW and its JPEG twin once (by file name stem).
fn count_shots(dir: &Path) -> u32 {
    use crate::media::Kind;
    let stems: std::collections::HashSet<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && matches!(crate::media::classify(p), Some(Kind::Raw | Kind::Jpeg | Kind::Video)))
                .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
                .collect()
        })
        .unwrap_or_default();
    stems.len() as u32
}

/// Move a staged file into `left-out/` (kept, but out of the importer's way).
fn set_aside(staging: &Path, p: &Path) {
    let dir = staging.join(LEFT_OUT);
    if std::fs::create_dir_all(&dir).is_ok()
        && let Some(n) = p.file_name()
    {
        let _ = std::fs::rename(p, free_name(&dir, &n.to_string_lossy()));
    }
}

/// What the app changes on a running receiver, applied at once: the camera login (Settings saved),
/// the on/off switch, the wrong-password lockouts ("Let the camera try again"), and stopping it
/// (a new port). Clones share the same receiver.
#[derive(Clone)]
pub struct Control(Arc<ControlState>);

struct ControlState {
    on: AtomicBool,
    /// User name and password.
    login: RwLock<(String, String)>,
    /// Wrong passwords per (user, address).
    failures: Mutex<HashMap<(String, IpAddr), Failures>>,
    lockout: Duration,
    /// Bumped to stop the receivers serving with this control.
    stop: tokio::sync::watch::Sender<u64>,
}

impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Control").field("user", &self.user()).field("on", &self.is_on()).finish_non_exhaustive()
    }
}

impl Control {
    /// Switched on, with this login.
    pub fn new(user: &str, password: &str) -> Control {
        Control::with_lockout(user, password, LOCKOUT)
    }
    fn with_lockout(user: &str, password: &str, lockout: Duration) -> Control {
        Control(Arc::new(ControlState {
            on: AtomicBool::new(true),
            login: RwLock::new((user.to_string(), password.to_string())),
            failures: Mutex::new(HashMap::new()),
            lockout,
            stop: tokio::sync::watch::Sender::new(0),
        }))
    }
    /// Turn cameras away (false) or let them in again; the port stays bound either way.
    pub fn set_on(&self, on: bool) {
        self.0.on.store(on, Ordering::Relaxed);
    }
    pub fn is_on(&self) -> bool {
        self.0.on.load(Ordering::Relaxed)
    }
    /// The login cameras must use from the next login on (a camera already logged in carries on).
    /// Returns whether it changed. A change forgets every wrong try and lockout: the camera is about
    /// to be set up again, and its tries with the old login say nothing about the new one.
    pub fn set_login(&self, user: &str, password: &str) -> bool {
        let mut l = self.0.login.write().unwrap_or_else(|p| p.into_inner());
        if l.0 == user && l.1 == password {
            return false;
        }
        *l = (user.to_string(), password.to_string());
        drop(l);
        self.unlock();
        true
    }
    /// The user name cameras must log in with.
    pub fn user(&self) -> String {
        self.0.login.read().unwrap_or_else(|p| p.into_inner()).0.clone()
    }
    /// Forget wrong passwords and lockouts: every camera may try again now.
    pub fn unlock(&self) {
        self.0.failures.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }
    /// Stop the receiver serving with this control: it stops accepting, drops its connections and
    /// returns (its port is free again once `serve…` has returned).
    pub fn stop(&self) {
        self.0.stop.send_modify(|g| *g += 1);
    }
}

/// Serve forever on `t.port` with `t`'s login. `on_upload` gets each finished file in `staging`.
pub fn serve(t: &TetherSettings, staging: &Path, on_upload: impl Fn(PathBuf) + Send + Sync + 'static) -> Result<()> {
    serve_on(SocketAddr::from(([0, 0, 0, 0], t.port)), &Control::new(&t.user, &t.password), staging, STALL, on_upload)
}

/// The FTP server itself is [libunftp](https://github.com/bolcom/libunftp) (Apache-2.0) with its
/// filesystem back-end rooted at `<staging>/.incoming`. A file there is only ever moved into
/// staging once libunftp reports its STOR complete, so the importer never sees half a file, and
/// whatever a dropped connection left in `.incoming` is cleared at the next start.
pub fn serve_on(
    addr: SocketAddr,
    control: &Control,
    staging: &Path,
    stall: Duration,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
) -> Result<()> {
    serve_bound(bind(addr)?, control, staging, stall, on_upload)
}

/// Bind the camera's FTP port now, so a port that's taken is reported straight away with the
/// OS's reason (and port 0 gets a free port, see [`std::net::TcpListener::local_addr`]).
///
/// "Address in use" is tried again for up to a second: a receiver that was just stopped on this port
/// (Tether's Start after a stop, a port changed back) has closed its listener and connections, but
/// macOS can still refuse the port for a millisecond or so after those closes on a busy machine
/// (`stopping_frees_the_port` met it about once in 150 runs with the tether tests side by side; the
/// port was free again within 1 ms). A port another program holds is still reported, a second later.
pub fn bind(addr: SocketAddr) -> Result<std::net::TcpListener> {
    let t0 = std::time::Instant::now();
    loop {
        match std::net::TcpListener::bind(addr) {
            Ok(l) => return Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && addr.port() != 0 && t0.elapsed() < Duration::from_secs(1) => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => return Err(anyhow!("can't listen on port {}: {e}", addr.port())),
        }
    }
}

/// [`serve_on`] with a listener that's already bound: siftshot accepts each camera connection and
/// hands it to libunftp. (The wrong-password lockout lives in [`Control`], so it holds across a
/// camera's reconnections.) Returns when `control` is stopped.
pub fn serve_bound(
    listener: std::net::TcpListener,
    control: &Control,
    staging: &Path,
    stall: Duration,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
) -> Result<()> {
    serve_bound_with(listener, control, staging, stall, on_upload, |_| {})
}

/// What a connection reports for the tether bar's status.
type Events = Arc<dyn Fn(FtpEvent) + Send + Sync>;

/// [`serve_bound`], reporting what cameras do ([`FtpEvent`]: connections opened and closed, logins
/// and logouts from libunftp's presence events, refused logins and lockouts from [`Auth`], stalled
/// uploads) to `on_event`.
#[expect(
    clippy::expect_used,
    reason = "libunftp builds a filesystem per connection without a Result; the incoming folder is created above, so `new` (which only stores the path) can't fail"
)]
pub fn serve_bound_with(
    listener: std::net::TcpListener,
    control: &Control,
    staging: &Path,
    stall: Duration,
    on_upload: impl Fn(PathBuf) + Send + Sync + 'static,
    on_event: impl Fn(FtpEvent) + Send + Sync + 'static,
) -> Result<()> {
    let events: Events = Arc::new(on_event);
    let incoming = staging.join(INCOMING);
    let _ = std::fs::remove_dir_all(&incoming); // partial uploads from last time
    std::fs::create_dir_all(&incoming)?;
    let auth = Arc::new(Auth { control: control.clone(), events: events.clone() });
    let arrivals = Arc::new(Arrivals {
        incoming: incoming.clone(),
        staging: staging.to_path_buf(),
        on_upload: Arc::new(on_upload),
        moved: Mutex::new(HashMap::new()),
    });
    // One libunftp server per connection (its `service`), all sharing the login check and the
    // arrivals; each knows its camera's address for the status.
    let server = move |presence: Arc<Presence>| {
        let root = incoming.clone();
        let p2 = presence.clone();
        libunftp::ServerBuilder::with_authenticator(
            Box::new(move || CameraFs(unftp_sbe_fs::Filesystem::new(root.clone()).expect("the incoming folder exists"), stall, p2.clone())),
            Arc::new(ConnAuth(auth.clone(), presence.clone())),
        )
        .greeting("siftshot ready")
        .idle_session_timeout(IDLE.as_secs())
        // Passive only: libunftp's active mode would connect wherever a client's PORT says.
        .active_passive_mode(libunftp::options::ActivePassiveMode::PassiveOnly)
        .notify_data(ArrivalsRef(arrivals.clone()))
        .notify_presence(PresenceRef(presence))
        .build()
    };
    let mut stopped = control.0.stop.subscribe();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let r = rt.block_on(async move {
        listener.set_nonblocking(true)?;
        let listener = tokio::net::TcpListener::from_std(listener)?;
        loop {
            let accepted = tokio::select! {
                a = listener.accept() => a,
                _ = stopped.changed() => return Ok(()),
            };
            match accepted {
                Ok((stream, peer)) => {
                    // Closed with a reset when the receiver stops, not a FIN: a camera that keeps its end
                    // open would otherwise leave this side holding the port (FIN_WAIT_2), and listening on
                    // it again (Tether's Start, or a port changed back) fails with "address in use".
                    let _ = socket2::SockRef::from(&stream).set_linger(Some(Duration::ZERO));
                    let host = stream.local_addr().map(|a| a.ip()).unwrap_or(peer.ip());
                    let presence = Arc::new(Presence {
                        ip: peer.ip(),
                        logged_in: AtomicBool::new(false),
                        ever: AtomicBool::new(false),
                        tried: AtomicBool::new(false),
                        events: events.clone(),
                    });
                    (events)(FtpEvent::Opened { camera: peer.ip(), host });
                    match server(presence.clone()) {
                        Ok(s) => {
                            tokio::spawn(async move {
                                let _ = s.service(stream).await;
                                // However the connection ended (libunftp reports most as a logout).
                                presence.closed();
                            });
                        }
                        Err(e) => {
                            tracing::warn!("siftshot: FTP server: {e}");
                            presence.closed();
                        }
                    }
                }
                // A connection that failed before it was accepted: keep serving the others.
                Err(e) => tracing::warn!("siftshot: FTP accept: {e}"),
            }
        }
    });
    // Connections still open end with the receiver (a camera reconnects for its next shot).
    rt.shutdown_timeout(Duration::from_secs(2));
    r
}

/// The camera's view of `.incoming`: libunftp's filesystem back-end, except that changing into a
/// folder creates it (cameras CWD into their upload folder without always making it first, and a
/// camera that can't is a camera that stops sending), and nothing can be downloaded back.
#[derive(Debug)]
struct CameraFs(unftp_sbe_fs::Filesystem, Duration, Arc<Presence>);

#[async_trait::async_trait]
impl unftp_core::storage::StorageBackend<unftp_core::auth::DefaultUser> for CameraFs {
    type Metadata = unftp_sbe_fs::Meta;
    fn supported_features(&self) -> u32 {
        unftp_core::storage::StorageBackend::<unftp_core::auth::DefaultUser>::supported_features(&self.0)
    }
    async fn metadata<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<Self::Metadata> {
        self.0.metadata(u, path).await
    }
    async fn list<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<Vec<unftp_core::storage::Fileinfo<PathBuf, Self::Metadata>>> {
        self.0.list(u, path).await
    }
    async fn get<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        _u: &unftp_core::auth::DefaultUser,
        _path: P,
        _start: u64,
    ) -> unftp_core::storage::Result<Box<dyn tokio::io::AsyncRead + Send + Sync + Unpin>> {
        Err(unftp_core::storage::ErrorKind::PermissionDenied.into())
    }
    async fn put<P: AsRef<Path> + Send + std::fmt::Debug, R: tokio::io::AsyncRead + Send + Sync + Unpin + 'static>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        input: R,
        path: P,
        start: u64,
    ) -> unftp_core::storage::Result<u64> {
        // Flat, by file name: shots are filed by date, so the camera's folders don't matter, and
        // libunftp reports a finished upload by the name the camera sent (not its full path).
        let p = self.2.clone();
        let on_stall = move |why: String| (p.events)(FtpEvent::Stalled(p.ip, why));
        self.0.put(u, Stall::new(input, self.1, on_stall), flat(path.as_ref())?, start).await
    }
    async fn del<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        self.0.del(u, path).await
    }
    async fn mkd<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        // Already there is fine: cameras make their folder every time they connect.
        match self.0.mkd(u, path.as_ref()).await {
            Err(_) if self.0.metadata(u, path.as_ref()).await.is_ok_and(|m| unftp_core::storage::Metadata::is_dir(&m)) => Ok(()),
            r => r,
        }
    }
    async fn rename<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        from: P,
        to: P,
    ) -> unftp_core::storage::Result<()> {
        let (from, to) = (flat(from.as_ref())?, flat(to.as_ref())?);
        // Already moved into staging (it was complete): the Renamed event renames it there.
        if self.0.metadata(u, &from).await.is_err() {
            return Ok(());
        }
        self.0.rename(u, from, to).await
    }
    async fn rmd<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        self.0.rmd(u, path).await
    }
    async fn cwd<P: AsRef<Path> + Send + std::fmt::Debug>(
        &self,
        u: &unftp_core::auth::DefaultUser,
        path: P,
    ) -> unftp_core::storage::Result<()> {
        let mut acc = PathBuf::new();
        for c in path.as_ref().components() {
            acc.push(c);
            if matches!(c, std::path::Component::Normal(_)) {
                let _ = self.mkd(u, acc.clone()).await;
            }
        }
        self.0.cwd(u, path).await
    }
}

/// An uploaded file's place in `.incoming`: its name alone, at the top (refused if it has none).
fn flat(path: &Path) -> unftp_core::storage::Result<PathBuf> {
    file_name(&path.to_string_lossy())
        .map(|n| PathBuf::from("/").join(n))
        .ok_or_else(|| unftp_core::storage::ErrorKind::FileNameNotAllowedError.into())
}

/// Where uploads are written while they arrive (inside staging; hidden, never scanned).
pub const INCOMING: &str = ".incoming";
/// How long a user and address stay locked out after too many wrong passwords.
const LOCKOUT: Duration = Duration::from_secs(300);

/// Wrong passwords so far, and when a lockout ends.
type Failures = (u32, Option<std::time::Instant>);

/// The camera's login: the user name and password in [`Control`] (read at every login, so a change
/// in Settings applies to the running receiver), and only while switched on.
struct Auth {
    control: Control,
    /// Refusals and lockouts, for the status.
    events: Events,
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Auth").field("control", &self.control).finish_non_exhaustive()
    }
}

impl Auth {
    /// The login check, lockout included: after [`MAX_LOGIN_TRIES`] wrong passwords that user is
    /// refused from that address (even with the right password) until the lockout ends.
    fn check(
        &self,
        username: &str,
        password: Option<&str>,
        ip: std::net::IpAddr,
    ) -> std::result::Result<(), unftp_core::auth::AuthenticationError> {
        use unftp_core::auth::AuthenticationError as E;
        let c = &self.control.0;
        if !c.on.load(Ordering::Relaxed) {
            return Err(E::IpDisallowed);
        }
        let key = (username.to_string(), ip);
        let mut f = c.failures.lock().unwrap_or_else(|p| p.into_inner());
        let now = std::time::Instant::now();
        if let Some((_, Some(until))) = f.get(&key) {
            if now < *until {
                (self.events)(FtpEvent::Locked(ip, *until - now));
                return Err(E::IpDisallowed);
            }
            f.remove(&key);
        }
        let (user_ok, ok) = {
            let l = c.login.read().unwrap_or_else(|p| p.into_inner());
            let user_ok = same(username, &l.0);
            // No password set: nobody gets in.
            (user_ok, user_ok && !l.1.is_empty() && password.is_some_and(|p| same(p, &l.1)))
        };
        if ok {
            f.remove(&key);
            return Ok(());
        }
        let e = f.entry(key).or_insert((0, None));
        e.0 += 1;
        if e.0 >= MAX_LOGIN_TRIES {
            *e = (0, Some(now + c.lockout));
            (self.events)(FtpEvent::Locked(ip, c.lockout));
        } else {
            let why = if user_ok { Refusal::WrongPassword } else { Refusal::UnknownUser(username.chars().take(64).collect()) };
            (self.events)(FtpEvent::Refused(ip, why));
        }
        Err(if user_ok { E::BadPassword } else { E::BadUser })
    }
}

/// [`Auth`] for one connection: also notes that its camera tried to log in (a connection that
/// closes without trying is a camera that gave up first, see [`FtpEvent::Closed`]).
#[derive(Debug)]
struct ConnAuth(Arc<Auth>, Arc<Presence>);

#[async_trait::async_trait]
impl unftp_core::auth::Authenticator for ConnAuth {
    async fn authenticate(
        &self,
        username: &str,
        creds: &unftp_core::auth::Credentials,
    ) -> std::result::Result<unftp_core::auth::Principal, unftp_core::auth::AuthenticationError> {
        self.1.tried.store(true, Ordering::SeqCst);
        self.0
            .check(username, creds.password.as_deref(), creds.source_ip)
            .map(|()| unftp_core::auth::Principal { username: username.to_string() })
    }
}

/// One camera connection, for the status: libunftp's presence events say when it logged in and out
/// (QUIT, closed, timed out); the connection's end is the backstop.
struct Presence {
    ip: std::net::IpAddr,
    logged_in: AtomicBool,
    /// Logged in at some point.
    ever: AtomicBool,
    /// Sent a user name and password (right or wrong).
    tried: AtomicBool,
    events: Events,
}

impl Presence {
    fn left(&self) {
        if self.logged_in.swap(false, Ordering::SeqCst) {
            (self.events)(FtpEvent::LoggedOut(self.ip));
        }
    }
    /// The connection ended.
    fn closed(&self) {
        self.left();
        if !self.ever.load(Ordering::SeqCst) {
            (self.events)(FtpEvent::Closed { camera: self.ip, tried: self.tried.load(Ordering::SeqCst) });
        }
    }
}

impl std::fmt::Debug for Presence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presence").field("ip", &self.ip).finish_non_exhaustive()
    }
}

/// libunftp's [`libunftp::notification::PresenceListener`] for one connection.
#[derive(Debug)]
struct PresenceRef(Arc<Presence>);

#[async_trait::async_trait]
impl libunftp::notification::PresenceListener for PresenceRef {
    async fn receive_presence_event(&self, e: libunftp::notification::PresenceEvent, _m: libunftp::notification::EventMeta) {
        use libunftp::notification::PresenceEvent;
        match e {
            PresenceEvent::LoggedIn => {
                self.0.ever.store(true, Ordering::SeqCst);
                if !self.0.logged_in.swap(true, Ordering::SeqCst) {
                    (self.0.events)(FtpEvent::LoggedIn(self.0.ip));
                }
            }
            PresenceEvent::LoggedOut => self.0.left(),
        }
    }
}

/// Moves each completed upload from `.incoming` into staging and hands it to the importer.
struct Arrivals {
    incoming: PathBuf,
    staging: PathBuf,
    on_upload: Arc<dyn Fn(PathBuf) + Send + Sync>,
    /// Uploaded path → where it went in staging (a client that uploads under a temporary name and
    /// renames afterwards renames the staged file).
    moved: Mutex<HashMap<String, PathBuf>>,
}

impl std::fmt::Debug for Arrivals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arrivals").field("staging", &self.staging).finish()
    }
}

/// [`Arrivals`] shared by every connection's server.
#[derive(Debug)]
struct ArrivalsRef(Arc<Arrivals>);

#[async_trait::async_trait]
impl libunftp::notification::DataListener for ArrivalsRef {
    async fn receive_data_event(&self, e: libunftp::notification::DataEvent, m: libunftp::notification::EventMeta) {
        self.0.receive_data_event(e, m).await
    }
}

#[async_trait::async_trait]
impl libunftp::notification::DataListener for Arrivals {
    async fn receive_data_event(&self, e: libunftp::notification::DataEvent, _m: libunftp::notification::EventMeta) {
        use libunftp::notification::DataEvent;
        match e {
            DataEvent::Put { path, .. } => {
                let Some(name) = file_name(&path) else { return };
                let from = self.incoming.join(&name);
                let to = free_name(&self.staging, &name);
                if std::fs::rename(&from, &to).is_ok() {
                    self.moved.lock().unwrap_or_else(|p| p.into_inner()).insert(name, to.clone());
                    (self.on_upload)(to);
                }
            }
            DataEvent::Renamed { from, to } => {
                let staged = file_name(&from).and_then(|f| self.moved.lock().unwrap_or_else(|p| p.into_inner()).remove(&f));
                if let (Some(staged), Some(name)) = (staged, file_name(&to))
                    && staged.exists()
                {
                    let dest = free_name(&self.staging, &name);
                    if std::fs::rename(&staged, &dest).is_ok() {
                        (self.on_upload)(dest);
                    }
                }
            }
            _ => {}
        }
    }
}

/// An upload stream that fails with `TimedOut` when no bytes arrive for `limit` (the camera went
/// silent mid-shot), so the camera is told the shot failed and the partial file is never filed.
struct Stall<R> {
    inner: R,
    limit: Duration,
    quiet: std::pin::Pin<Box<tokio::time::Sleep>>,
    /// Told why, once, when the upload is failed.
    on_stall: Option<Box<dyn FnOnce(String) + Send + Sync>>,
}

impl<R> Stall<R> {
    fn new(inner: R, limit: Duration, on_stall: impl FnOnce(String) + Send + Sync + 'static) -> Self {
        Stall { inner, limit, quiet: Box::pin(tokio::time::sleep(limit)), on_stall: Some(Box::new(on_stall)) }
    }
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for Stall<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::task::Poll;
        let before = buf.filled().len();
        match std::pin::Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(r) => {
                if buf.filled().len() > before {
                    let next = tokio::time::Instant::now() + self.limit;
                    self.quiet.as_mut().reset(next);
                }
                Poll::Ready(r)
            }
            Poll::Pending => match self.quiet.as_mut().poll(cx) {
                Poll::Ready(()) => {
                    let why = format!("the camera sent nothing for {} s", self.limit.as_secs());
                    if let Some(f) = self.on_stall.take() {
                        f(why.clone());
                    }
                    Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, why)))
                }
                Poll::Pending => Poll::Pending,
            },
        }
    }
}

/// Constant-time comparison for the password.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Just the file name of an FTP path; refuses anything that could leave staging or hide itself.
fn file_name(arg: &str) -> Option<String> {
    let n = arg.trim().rsplit(['/', '\\']).next()?.trim();
    let ok = !n.is_empty() && !n.starts_with('.') && !n.contains(':') && !n.chars().any(|c| c.is_control());
    ok.then(|| n.to_string())
}

/// `name`, or `stem_1.ext`… if a different file with that name is still waiting in `dir`.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = name.rsplit_once('.').map(|(s, e)| (s.to_string(), format!(".{e}"))).unwrap_or((name.to_string(), String::new()));
    let mut i = 1u64;
    loop {
        let p = dir.join(format!("{stem}_{i}{ext}"));
        if !p.exists() {
            return p;
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests;
