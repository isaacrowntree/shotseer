//! The phone library (ADR 0025): the library on a phone on the same network, as a web app
//! installed to the home screen, to browse and to share pictures and clips through the phone's own
//! share sheet (Instagram Stories, Feed and Reels, WhatsApp, AirDrop, Save to Photos).
//!
//! - **Off until switched on** (Settings › Phone, the tray, `shotseer mobile on`).
//! - **A public name, a private address.** The computer is `<install-id>.shotseer.<zone>`, the
//!   zone fixed per build ([`ZONE`], `k3j9x2qa.shotseer.zackdesign.biz`). Its DNS record points at
//!   this computer's LAN address, kept so through the DNS broker ([`broker`], a Cloudflare Worker
//!   that alone holds the zone's token, `services/dns-broker`); the certificate is Let's Encrypt's
//!   for exactly that name, proven by DNS-01 with the challenge record placed by the same broker
//!   ([`acme`]: the key and certificate are made and kept here). The phone sees an ordinary trusted
//!   HTTPS site (needed for `navigator.share` with files, the service worker and installing), with
//!   nothing to install; the pictures travel only on the LAN. A router that hides private
//!   addresses behind public names (DNS-rebinding protection) breaks it: [`Runtime::dns_ok`]
//!   notices from this computer's side and Settings says what to do.
//! - **Paired phones only** ([`devices`]): a one-time code from a QR code, a token per phone,
//!   Revoke. The name being public makes nothing else public.
//! - **Served** by [`server`] (rustls, only on LAN addresses, only to LAN peers) with [`api`].
//! - **Three ways in** ([`Reach`], ADR 0025 addendum): on this network ([`Reach::Lan`]: the
//!   above), anywhere through the install's own Cloudflare Tunnel ([`Reach::Tunnel`], [`tunnel`]:
//!   `shotseer-<install-id>.<zone>`, Cloudflare's certificate at its edge, `cloudflared` carrying
//!   requests to a loopback listener; works with WARP on and on Wi-Fi that keeps clients apart),
//!   or both ([`Reach::Auto`], the default: phones are given the tunnel's address, this network's
//!   while the tunnel isn't up). The same API, pairing and tokens behind every one.
//! - **Kept while in use, released when not.** While it's on, the broker hears from this install at
//!   least daily ([`Heartbeat`], every [`HEARTBEAT`]); an install it hasn't heard from for
//!   [`STALE_DAYS`] is released and its records and tunnel removed. Switching off leaves everything
//!   at Cloudflare as it is (switching on again resumes at once, at the same address);
//!   **Forget this computer** ([`forget`]) removes it all now.

pub mod acme;
pub mod api;
pub mod broker;
pub mod devices;
pub mod forget;
pub mod http;
pub mod server;
pub mod timeline;
pub mod tunnel;

use crate::config::Settings;
use crate::publish::SecretStore;
use anyhow::Result;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The zone every library's name is under (fixed per build: `SHOTSEER_PHONE_ZONE` at build time;
/// `nexxara.media` is the likely alternative for a released product).
pub const ZONE: &str = match option_env!("SHOTSEER_PHONE_ZONE") {
    Some(z) => z,
    None => "zackdesign.biz",
};
/// The DNS broker for [`ZONE`] (`services/dns-broker`; `SHOTSEER_PHONE_BROKER` at build time).
pub const BROKER: &str = match option_env!("SHOTSEER_PHONE_BROKER") {
    Some(b) => b,
    None => "https://shotseer-dns.zackdesign.biz",
};
/// The port phones connect to (in the address and the QR code).
pub const DEFAULT_PORT: u16 = 47822;
/// The Bonjour service type (`_shotseer._tcp` is sync's: its browser would take this for a library).
pub const SERVICE: &str = "_shotseer-phone._tcp.local.";
/// How often the runner looks again (addresses, certificate, settings), at most.
const TICK: Duration = Duration::from_secs(30);
/// The DNS record is written again this often even when nothing changed (it may have been edited).
const REPOINT: Duration = Duration::from_secs(6 * 3600);
/// The broker releases an install it hasn't heard from for this many days (`services/dns-broker`
/// `STALE_DAYS`): the library off, the computer gone or wiped.
pub const STALE_DAYS: u64 = 30;
/// While the phone library is on, the broker hears from this install at least this often (wall
/// clock: a Mac asleep counts too), so an install in use is never released.
pub const HEARTBEAT: Duration = Duration::from_secs(12 * 3600);
/// After a heartbeat failed, try again this much later.
const HEARTBEAT_RETRY: Duration = Duration::from_secs(10 * 60);
/// After the Cloudflare part of a forget failed, try again this much later.
const FORGET_RETRY: Duration = Duration::from_secs(10 * 60);
/// After a failed certificate request, wait this long (Let's Encrypt limits failed checks).
const ISSUE_BACKOFF: Duration = Duration::from_secs(30 * 60);
/// Install id letters (lowercase base32 without l, o: a DNS label people can read).
const ID_LETTERS: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// How phones reach the library (Settings › Phone, `shotseer mobile on --mode`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Reach {
    /// On the same network: the name points at this computer's LAN address.
    Lan,
    /// Anywhere, through this install's Cloudflare Tunnel; nothing is served on the LAN.
    Tunnel,
    /// Both. Phones are given the tunnel's address (it works everywhere, WARP on or not), this
    /// network's while the tunnel isn't up.
    #[default]
    Auto,
}

impl Reach {
    /// Serves on the LAN addresses.
    pub fn lan(self) -> bool {
        matches!(self, Reach::Lan | Reach::Auto)
    }
    /// Runs the tunnel.
    pub fn tunnel(self) -> bool {
        matches!(self, Reach::Tunnel | Reach::Auto)
    }
    /// `lan`, `tunnel` or `auto` (the CLI's `--mode`; `anywhere` and `automatic` too).
    pub fn parse(s: &str) -> Option<Reach> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "lan" | "local" | "network" => Reach::Lan,
            "tunnel" | "anywhere" | "cloudflare" => Reach::Tunnel,
            "auto" | "automatic" => Reach::Auto,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Reach::Lan => "lan",
            Reach::Tunnel => "tunnel",
            Reach::Auto => "auto",
        }
    }
}

/// Settings › Phone.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(default)]
pub struct MobileSettings {
    /// Serve the library to paired phones. Off by default.
    pub on: bool,
    /// This library's id in its name `<install_id>.shotseer.<zone>`: made once, kept with the
    /// settings. The DNS broker binds it to this computer's install key the first time.
    pub install_id: String,
    /// The port (in every address).
    pub port: u16,
    /// Let's Encrypt or its staging server (trying out; phones don't trust staging certificates).
    pub acme: acme::AcmeServer,
    /// On this network, anywhere (Cloudflare Tunnel), or both (Automatic, the default).
    pub reach: Reach,
    /// The loopback port cloudflared brings the tunnel's requests to (only 127.0.0.1 listens).
    pub tunnel_port: u16,
}

impl Default for MobileSettings {
    fn default() -> Self {
        MobileSettings {
            on: false,
            install_id: String::new(),
            port: DEFAULT_PORT,
            acme: acme::AcmeServer::Production,
            reach: Reach::Auto,
            tunnel_port: tunnel::DEFAULT_PORT,
        }
    }
}

/// A new install id: 8 characters (40 random bits).
pub fn new_install_id() -> String {
    let r = devices::random32();
    r[..8].iter().map(|b| ID_LETTERS[(*b as usize) % ID_LETTERS.len()] as char).collect()
}

/// The settings' install id, made and saved now if there's none.
pub fn install_id(config: &Path) -> Result<String> {
    let mut s = Settings::load_from(config);
    if valid_label(&s.mobile.install_id) {
        return Ok(s.mobile.install_id);
    }
    s.mobile.install_id = new_install_id();
    s.save_to(config)?;
    Ok(s.mobile.install_id)
}

fn valid_label(l: &str) -> bool {
    !l.is_empty()
        && l.len() <= 63
        && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !l.starts_with('-')
        && !l.ends_with('-')
}

/// This library's name: `<install-id>.shotseer.<ZONE>`.
pub fn host_name(install_id: &str) -> String {
    format!("{install_id}.shotseer.{ZONE}")
}

/// What phones open (`https://<host>:<port>`, no port when it's 443).
pub fn origin(host: &str, port: u16) -> String {
    if port == 443 { format!("https://{host}") } else { format!("https://{host}:{port}") }
}

/// The pairing address in the QR code. The code is in the fragment, which a browser never sends
/// to a server or in a Referer: only the app's own page reads it.
pub fn pair_url(host: &str, port: u16, code: &str) -> String {
    pair_url_at(&origin(host, port), code)
}

/// The pairing address at `origin` (this network's or the tunnel's).
pub fn pair_url_at(origin: &str, code: &str) -> String {
    format!("{origin}/pair#code={code}")
}

/// A QR code as SVG (Settings) for `text`.
pub fn qr_svg(text: &str) -> Result<String> {
    let c = qrcode::QrCode::new(text.as_bytes())?;
    Ok(c.render::<qrcode::render::svg::Color<'_>>().min_dimensions(240, 240).quiet_zone(true).build())
}

/// A QR code in block characters (the CLI).
pub fn qr_text(text: &str) -> Result<String> {
    let c = qrcode::QrCode::new(text.as_bytes())?;
    Ok(c.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build())
}

/// This computer's LAN addresses: private IPv4 on real adapters (Wi-Fi, Ethernet; never a VPN,
/// a virtual machine's or a self-assigned one), and unique-local IPv6 on the same. Loopback alone
/// where the local network may not be used (tests).
pub fn lan_ips() -> Vec<IpAddr> {
    if !crate::tether::phone::may_use_local_network("phone library") {
        return vec![IpAddr::from([127, 0, 0, 1])];
    }
    let mut v: Vec<IpAddr> = crate::tether::host_addresses()
        .into_iter()
        .filter(|a| a.kind == crate::tether::AddressKind::Network)
        .filter_map(|a| a.ip.parse::<std::net::Ipv4Addr>().ok())
        .filter(|ip| ip.is_private())
        .map(IpAddr::V4)
        .collect();
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let IpAddr::V6(v6) = i.addr.ip()
            && (v6.segments()[0] & 0xfe00) == 0xfc00
            && !crate::tether::virtual_adapter(&i.name)
        {
            v.push(IpAddr::V6(v6));
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Where the phone library keeps its certificate and ACME account (beside the settings).
pub fn state_dir(config: &Path) -> PathBuf {
    config.with_file_name("mobile")
}

// ======================= status =======================

/// Where setting up stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", rename = "MobileStep")]
pub enum Step {
    /// Switched off.
    Off,
    /// No LAN address (not on a network).
    NoNetwork,
    /// The DNS broker refused this install's name (bound to another key).
    NameTaken,
    /// Writing the DNS record or getting the certificate.
    Working,
    /// Serving.
    Ready,
    /// Stopped by a problem (`message` says which).
    Problem,
}

/// What the running app knows (written beside the settings for the CLI, `mobile-status.json`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileRuntime")]
pub struct Runtime {
    pub step: Step,
    /// What to tell the owner.
    pub message: String,
    /// Served on these addresses.
    pub addresses: Vec<String>,
    /// Does this computer's own DNS find the name at one of those addresses? None: not checked yet.
    /// False for a while after it's been set means the router hides it (DNS-rebinding protection).
    pub dns_ok: Option<bool>,
    /// The tunnel, in a tunnel mode (None on this network only).
    pub tunnel: Option<TunnelRuntime>,
    /// When this was written (ms since 1970).
    pub at_ms: f64,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime { step: Step::Off, message: "Off".into(), addresses: vec![], dns_ok: None, tunnel: None, at_ms: devices::now_ms() }
    }
}

/// The tunnel as the running app sees it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileTunnel")]
pub struct TunnelRuntime {
    /// `https://shotseer-<install-id>.<zone>`.
    pub url: String,
    /// Connected to Cloudflare: a phone anywhere can open `url`.
    pub up: bool,
    /// The DNS broker won't give this install a tunnel (not enabled for it, or not set up).
    pub unavailable: bool,
    /// Still coming up (downloading cloudflared, connecting).
    pub working: bool,
    /// What to tell the owner.
    pub message: String,
}

/// The pairing code being shown, with its address and QR code.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobilePairingShown")]
pub struct PairingShown {
    /// "7KQ2M-X9D4R": to type on the phone if the camera can't scan.
    pub code: String,
    pub url: String,
    pub until_ms: f64,
    /// The QR code as SVG.
    pub qr_svg: String,
}

/// Settings › Phone and `shotseer mobile status`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileStatus")]
pub struct Status {
    pub on: bool,
    /// On this network, anywhere, or both.
    pub reach: Reach,
    /// The host of `url` (None until the install id is made, when first switched on or paired).
    pub host: Option<String>,
    /// What phones are given (the QR code): the tunnel's address in tunnel mode, and in Automatic
    /// unless only this network's is serving.
    pub url: Option<String>,
    /// This network's address `https://<install-id>.shotseer.<zone>:<port>`.
    pub lan_url: Option<String>,
    /// The tunnel's address `https://shotseer-<install-id>.<zone>`.
    pub tunnel_url: Option<String>,
    pub port: u16,
    /// The certificate on disk.
    pub cert: Option<acme::CertInfo>,
    pub staging: bool,
    pub devices: Vec<devices::Device>,
    pub pairing: Option<PairingShown>,
    /// The app's own state (None: the app isn't running it, CLI only).
    pub runtime: Option<Runtime>,
    /// Computers forgotten here whose Cloudflare cleanup (tunnel, names) hasn't gone through yet:
    /// retried when the app starts and every 10 minutes while it runs. Empty almost always.
    pub forget_pending: Vec<forget::Pending>,
}

fn runtime_file(config: &Path) -> PathBuf {
    config.with_file_name("mobile-status.json")
}

/// The running app's last word, when it's recent.
pub fn last_runtime(config: &Path) -> Option<Runtime> {
    let r: Runtime = serde_json::from_slice(&std::fs::read(runtime_file(config)).ok()?).ok()?;
    (devices::now_ms() - r.at_ms < 3.0 * TICK.as_millis() as f64).then_some(r)
}

/// What phones are given in `reach`: in Automatic the tunnel's address unless only this
/// network's is serving (the tunnel not up, the LAN ready).
pub fn primary(reach: Reach, lan: Option<String>, tunnel: Option<String>, rt: Option<&Runtime>) -> Option<String> {
    match reach {
        Reach::Lan => lan,
        Reach::Tunnel => tunnel,
        Reach::Auto => {
            let up = rt.and_then(|r| r.tunnel.as_ref()).is_some_and(|t| t.up);
            let lan_ready = rt.is_some_and(|r| r.step == Step::Ready && !r.addresses.is_empty());
            if up || !lan_ready { tunnel } else { lan }
        }
    }
}

/// The status as it stands; `runtime` from the running server (None: read the app's file).
/// Reads only: it never makes the install id (that's a settings change).
pub fn status(config: &Path, runtime: Option<Runtime>) -> Status {
    let s = Settings::load_from(config).mobile;
    let id = valid_label(&s.install_id).then_some(s.install_id.as_str());
    let lan_host = id.map(host_name);
    let lan_url = lan_host.as_ref().map(|h| origin(h, s.port));
    let tunnel_url = id.map(tunnel::origin);
    let runtime = runtime.or_else(|| last_runtime(config));
    let url = primary(s.reach, lan_url.clone(), tunnel_url.clone(), runtime.as_ref());
    let host = url.as_deref().map(|u| u.trim_start_matches("https://").split(':').next().unwrap_or("").to_string());
    let devs = devices::Devices::beside(config);
    let pairing = url.as_ref().and_then(|u| shown(u, devs.pairing()?));
    let cert = acme::Store::new(&state_dir(config))
        .load()
        .map(|(_, i)| i)
        .filter(|i| lan_host.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&i.host)));
    Status {
        on: s.on,
        reach: s.reach,
        url,
        lan_url,
        tunnel_url,
        host,
        port: s.port,
        cert,
        staging: s.acme == acme::AcmeServer::Staging,
        devices: devs.list(),
        pairing,
        runtime,
        forget_pending: forget::pending(config),
    }
}

fn shown(origin: &str, p: devices::Pairing) -> Option<PairingShown> {
    let url = pair_url_at(origin, &p.code);
    Some(PairingShown { code: devices::spaced(&p.code), qr_svg: qr_svg(&url).ok()?, url, until_ms: p.until_ms })
}

/// Open a pairing window (a new code, the old one stops working) and show it, at the address
/// phones are given now (`runtime`: the running server's, None: the app's last word).
pub fn open_pairing(config: &Path, runtime: Option<Runtime>) -> Result<PairingShown> {
    install_id(config)?;
    let url = status(config, runtime).url.ok_or_else(|| anyhow::anyhow!("the phone library has no address yet"))?;
    let p = devices::Devices::beside(config).open_pairing()?;
    shown(&url, p).ok_or_else(|| anyhow::anyhow!("couldn't draw the QR code"))
}

// ======================= the runner =======================

/// A Bonjour advertisement of the phone library; withdrawn when dropped.
struct Advert {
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

fn advertise(name: &str, install_id: &str, url: &str, port: u16) -> Option<Advert> {
    if !crate::tether::phone::may_use_local_network("Bonjour advertisement (phone library)") {
        return None;
    }
    let daemon = mdns_sd::ServiceDaemon::new().ok()?;
    let host = format!("shotseer-{install_id}.local.");
    let info = mdns_sd::ServiceInfo::new(SERVICE, name, &host, "", port, &[("url", url), ("version", "1")][..]).ok()?.enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon.register(info).ok()?;
    Some(Advert { daemon, fullname })
}

/// Keeps the phone library going while it's on: the name's DNS record, the certificate, the
/// listeners and Bonjour on this network; the tunnel's listener, token and connector anywhere;
/// checked every [`TICK`] (every few seconds while the tunnel connects) and whenever
/// [`Runner::wake`] is called.
pub struct Runner {
    inner: Arc<Inner>,
}

struct Inner {
    config: PathBuf,
    secrets: Arc<dyn SecretStore>,
    thumbs: Arc<api::Thumbnails>,
    shell: Arc<dyn api::Shell>,
    /// What phones list this computer as.
    name: String,
    on_change: Box<dyn Fn(&Runtime) + Send + Sync>,
    state: Mutex<Runtime>,
    wake: (Mutex<bool>, Condvar),
    /// cloudflared, while a tunnel mode is on (here, not in the runner's own state, so quitting
    /// can stop it from another thread at once).
    connector: Mutex<Option<tunnel::Supervisor>>,
    quitting: std::sync::atomic::AtomicBool,
    /// Held through each tick: [`Runner::stop_now`] waits on it, so no tick that read "on" is
    /// still talking to the broker when a forget starts.
    ticking: Mutex<()>,
}

/// After the broker said no to a tunnel, or failed, ask again this much later.
const TUNNEL_RETRY: Duration = Duration::from_secs(10 * 60);
/// After cloudflared couldn't be downloaded, try again this much later.
const FETCH_BACKOFF: Duration = Duration::from_secs(30 * 60);
/// How often to look while the tunnel is connecting.
const TICK_CONNECTING: Duration = Duration::from_secs(3);

/// What the runner keeps between ticks.
#[derive(Default)]
struct Live {
    host: String,
    port: u16,
    reach: Reach,
    tunnel_port: u16,
    registered: Option<Instant>,
    pointed: Option<(Vec<IpAddr>, Instant)>,
    issue_failed: Option<Instant>,
    certs: Arc<server::Certs>,
    listeners: BTreeMap<IpAddr, server::Stop>,
    advert: Option<Advert>,
    tunnel_listener: Option<server::Stop>,
    tunnel_asked: Option<Instant>,
    /// The broker's last refusal or failure: (words, the install can't have a tunnel at all).
    tunnel_error: Option<(String, bool)>,
    fetching: Option<std::thread::JoinHandle<std::result::Result<PathBuf, String>>>,
    fetch_failed: Option<(Instant, String)>,
    beat: Heartbeat,
    /// When a pending forget's Cloudflare part was last tried (None: not since the app started).
    forget_tried: Option<SystemTime>,
}

impl Live {
    fn stop_lan(&mut self) {
        for (_, s) in std::mem::take(&mut self.listeners) {
            s.stop();
        }
        self.advert = None;
        self.pointed = None;
    }
    fn stop_tunnel(&mut self) {
        if let Some(s) = self.tunnel_listener.take() {
            s.stop();
        }
        self.tunnel_asked = None;
        self.tunnel_error = None;
    }
    fn stop(&mut self) {
        self.stop_lan();
        self.stop_tunnel();
        self.registered = None;
        self.beat = Heartbeat::default();
    }
}

/// What a heartbeat goes through: the broker, or a fake in tests.
pub trait Pulse {
    /// `POST /v1/heartbeat`.
    fn heartbeat(&self) -> Result<()>;
    /// `POST /v1/register`: binds the name again after a release, and counts as a heartbeat.
    fn register(&self) -> Result<()>;
}

impl Pulse for broker::Broker {
    fn heartbeat(&self) -> Result<()> {
        broker::Broker::heartbeat(self)
    }
    fn register(&self) -> Result<()> {
        broker::Broker::register(self, None).map(drop)
    }
}

/// What [`Heartbeat::beat`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Beat {
    NotDue,
    Sent,
    /// The broker had released the name (it hadn't heard from this computer for [`STALE_DAYS`]):
    /// registered again, so the records and tunnel must be put back now.
    Reregistered,
    Failed(String),
}

/// "Still in use", told to the broker at least every [`HEARTBEAT`] while the phone library is on,
/// on the wall clock (a Mac's `Instant` stands still while it sleeps). Anything else signed that
/// the broker refreshes on (register, address, tunnel) counts too: [`Heartbeat::sent`].
#[derive(Debug, Default, Clone)]
pub struct Heartbeat {
    ok: Option<SystemTime>,
    failed: Option<SystemTime>,
}

impl Heartbeat {
    fn since(t: SystemTime, now: SystemTime) -> Duration {
        // A clock set back reads as "long ago": better one heartbeat too many.
        now.duration_since(t).unwrap_or(Duration::MAX)
    }
    pub fn due(&self, now: SystemTime) -> bool {
        self.ok.is_none_or(|t| Self::since(t, now) >= HEARTBEAT) && self.failed.is_none_or(|t| Self::since(t, now) >= HEARTBEAT_RETRY)
    }
    /// The broker just refreshed the install some other way.
    pub fn sent(&mut self, now: SystemTime) {
        self.ok = Some(now);
        self.failed = None;
    }
    /// Send one if it's due.
    pub fn beat(&mut self, p: &dyn Pulse, now: SystemTime) -> Beat {
        if !self.due(now) {
            return Beat::NotDue;
        }
        let r = match p.heartbeat() {
            Ok(()) => Ok(Beat::Sent),
            // A broker from before heartbeats: registering refreshes the same way.
            Err(e) if broker::no_such_route(&e) => p.register().map(|_| Beat::Sent),
            Err(e) if broker::unknown_install(&e) => p.register().map(|_| Beat::Reregistered),
            Err(e) => Err(e),
        };
        match r {
            Ok(b) => {
                self.sent(now);
                b
            }
            Err(e) => {
                self.failed = Some(now);
                Beat::Failed(format!("{e:#}"))
            }
        }
    }
}

impl Runner {
    /// Start the runner thread (it does nothing until the phone library is switched on).
    pub fn start(
        config: PathBuf,
        secrets: Arc<dyn SecretStore>,
        thumbs: Arc<api::Thumbnails>,
        shell: Arc<dyn api::Shell>,
        name: String,
        on_change: impl Fn(&Runtime) + Send + Sync + 'static,
    ) -> Runner {
        // A connector left running by a Shotseer that crashed.
        tunnel::reap(&tunnel::pidfile(&config));
        let inner = Arc::new(Inner {
            config,
            secrets,
            thumbs,
            shell,
            name,
            on_change: Box::new(on_change),
            state: Mutex::new(Runtime::default()),
            wake: (Mutex::new(false), Condvar::new()),
            connector: Mutex::new(None),
            quitting: Default::default(),
            ticking: Mutex::new(()),
        });
        let i = inner.clone();
        let _ = std::thread::Builder::new().name("phone-library".into()).spawn(move || {
            let mut live = Live::default();
            loop {
                if i.quitting.load(std::sync::atomic::Ordering::SeqCst) {
                    live.stop();
                    i.stop_connector();
                    return;
                }
                let (rt, forgot) = {
                    let _t = i.ticking.lock().unwrap_or_else(|p| p.into_inner());
                    (i.tick(&mut live), i.finish_forgets(&mut live))
                };
                let changed = forgot || {
                    let mut st = i.state.lock().unwrap_or_else(|p| p.into_inner());
                    let changed = (st.step, &st.message, &st.addresses, st.dns_ok, &st.tunnel)
                        != (rt.step, &rt.message, &rt.addresses, rt.dns_ok, &rt.tunnel);
                    *st = rt.clone();
                    changed
                };
                let _ = std::fs::write(runtime_file(&i.config), serde_json::to_vec(&rt).unwrap_or_default());
                if changed {
                    (i.on_change)(&rt);
                }
                let connecting = rt.tunnel.as_ref().is_some_and(|t| t.working);
                let (m, cv) = &i.wake;
                let g = m.lock().unwrap_or_else(|p| p.into_inner());
                let (mut g, _) =
                    cv.wait_timeout_while(g, if connecting { TICK_CONNECTING } else { TICK }, |w| !*w).unwrap_or_else(|p| p.into_inner());
                *g = false;
            }
        });
        Runner { inner }
    }

    /// Look again now (settings saved).
    pub fn wake(&self) {
        *self.inner.wake.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.inner.wake.1.notify_all();
    }

    pub fn runtime(&self) -> Runtime {
        self.inner.state.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Stop serving now, for a forget: the settings already say off. Waits for a tick in progress
    /// (one that read "on" may still be asking the broker for something), stops cloudflared, then
    /// waits (a few seconds at most) for the listeners to close.
    pub fn stop_now(&self) {
        drop(self.inner.ticking.lock().unwrap_or_else(|p| p.into_inner()));
        self.inner.stop_connector();
        self.wake();
        let until = Instant::now() + Duration::from_secs(5);
        while self.runtime().step != Step::Off && Instant::now() < until {
            self.wake();
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Shotseer is quitting: stop cloudflared now (the listeners end with the process).
    pub fn stop_for_exit(&self) {
        self.inner.quitting.store(true, std::sync::atomic::Ordering::SeqCst);
        self.inner.stop_connector();
        self.wake();
    }
}

fn rt(step: Step, message: impl Into<String>) -> Runtime {
    Runtime { step, message: message.into(), ..Runtime::default() }
}

impl Inner {
    fn stop_connector(&self) {
        // Dropping the supervisor stops cloudflared and waits for it.
        let old = self.connector.lock().unwrap_or_else(|p| p.into_inner()).take();
        drop(old);
    }

    fn tick(&self, live: &mut Live) -> Runtime {
        let s = Settings::load_from(&self.config).mobile;
        if !s.on {
            live.stop();
            self.stop_connector();
            return rt(Step::Off, "Off");
        }
        let id = match install_id(&self.config) {
            Ok(id) => id,
            Err(e) => return rt(Step::Problem, format!("Couldn't save the settings: {e:#}")),
        };
        let host = host_name(&id);
        if live.host != host || live.port != s.port || live.reach != s.reach || live.tunnel_port != s.tunnel_port {
            live.stop();
            self.stop_connector();
            (live.host, live.port, live.reach, live.tunnel_port) = (host.clone(), s.port, s.reach, s.tunnel_port);
        }
        let broker = match broker::Broker::url()
            .and_then(|u| Ok((u, broker::install_key(&*self.secrets)?)))
            .and_then(|(u, k)| broker::Broker::new(&u, &id, &k))
        {
            Ok(b) => b,
            Err(e) => return rt(Step::Problem, format!("{e:#}")),
        };
        // The tunnel first: in Automatic it's the address phones are given.
        let tunnel = if s.reach.tunnel() {
            Some(self.tunnel(&s, live, &broker, &id))
        } else {
            live.stop_tunnel();
            self.stop_connector();
            None
        };
        let lan = if s.reach.lan() {
            Some(self.lan(&s, live, &broker, &id, &host))
        } else {
            live.stop_lan();
            None
        };
        // 3. Still in use: the broker hears so at least daily (usually the refreshes above count).
        match live.beat.beat(&broker, SystemTime::now()) {
            Beat::Reregistered => {
                // Released while away, and its records with it: put them back at the next look.
                live.registered = Some(Instant::now());
                live.pointed = None;
                live.tunnel_asked = None;
                self.wake_soon();
            }
            Beat::Failed(m) => tracing::warn!("shotseer: phone library: heartbeat: {m}"),
            Beat::NotDue | Beat::Sent => {}
        }
        combine(lan, tunnel)
    }

    fn wake_soon(&self) {
        *self.wake.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
    }

    /// Finish forgets whose Cloudflare part failed (the broker couldn't be reached): when the app
    /// starts, then every [`FORGET_RETRY`]. True when one finished.
    fn finish_forgets(&self, live: &mut Live) -> bool {
        let now = SystemTime::now();
        if live.forget_tried.is_some_and(|t| now.duration_since(t).is_ok_and(|d| d < FORGET_RETRY)) {
            return false;
        }
        let before = forget::pending(&self.config);
        if before.is_empty() {
            return false;
        }
        live.forget_tried = Some(now);
        let Ok(cf) = forget::ViaBroker::new() else { return false };
        let left = forget::finish_pending(&self.config, &*self.secrets, &cf);
        left.len() < before.len()
    }

    /// The name is bound to this install's key (checked again every [`REPOINT`]).
    fn register(&self, live: &mut Live, broker: &broker::Broker, host: &str) -> std::result::Result<(), Runtime> {
        if live.registered.is_some_and(|t| t.elapsed() < REPOINT) {
            return Ok(());
        }
        match broker.register(None) {
            Ok(_) => {
                live.registered = Some(Instant::now());
                live.beat.sent(SystemTime::now());
                Ok(())
            }
            Err(e) => {
                let m = format!("{e:#}");
                let step = if m.contains("another key") { Step::NameTaken } else { Step::Problem };
                Err(rt(step, format!("Couldn't register {host}: {m}")))
            }
        }
    }

    /// On this network: the name points here, the certificate, a listener per LAN address,
    /// Bonjour, and whether this network's DNS finds the name.
    fn lan(&self, s: &MobileSettings, live: &mut Live, broker: &broker::Broker, id: &str, host: &str) -> Runtime {
        let host = host.to_string();
        let ips = lan_ips();
        if ips.is_empty() {
            live.stop_lan();
            return rt(Step::NoNetwork, "Not on a network: join Wi-Fi or plug in Ethernet");
        }
        // 1. The name is ours and points here.
        let stale = live.pointed.as_ref().is_none_or(|(p, t)| *p != ips || t.elapsed() > REPOINT);
        if stale {
            if let Err(r) = self.register(live, broker, &host) {
                live.stop_lan();
                return r;
            }
            match broker.set_address(&ips) {
                Ok(()) => live.pointed = Some((ips.clone(), Instant::now())),
                Err(e) => return rt(Step::Problem, format!("Couldn't point {host} at this computer: {e:#}")),
            }
        }
        // 2. The certificate.
        let store = acme::Store::new(&state_dir(&self.config));
        let have = store.load().filter(|(_, i)| i.host.eq_ignore_ascii_case(&host));
        let due = acme::needs_issue(have.as_ref().map(|h| &h.1), &host, devices::now_ms());
        if due && live.issue_failed.is_none_or(|t| t.elapsed() > ISSUE_BACKOFF) {
            let le = acme::LetsEncrypt { server: s.acme, store: store.clone(), settle: Duration::from_secs(15) };
            if have.is_none() {
                self.publish(rt(Step::Working, "Getting a certificate from Let's Encrypt (about a minute)…"));
            }
            match acme::ensure(&store, &host, &le, broker, devices::now_ms()) {
                Ok(_) => live.issue_failed = None,
                Err(e) => {
                    live.issue_failed = Some(Instant::now());
                    if have.is_none() {
                        return rt(Step::Problem, format!("Let's Encrypt didn't issue a certificate: {e:#} (trying again in 30 minutes)"));
                    }
                }
            }
        }
        let Some((pem, _)) = store.load().filter(|(_, i)| i.host.eq_ignore_ascii_case(&host)) else {
            return rt(Step::Problem, "No certificate yet (trying again in 30 minutes)");
        };
        match server::certified(&pem) {
            Ok(c) => live.certs.set(c),
            Err(e) => return rt(Step::Problem, format!("The certificate can't be used: {e:#}")),
        }
        // 3. Listen on each LAN address.
        let hosts = if s.port == 443 { vec![host.clone()] } else { vec![host.clone(), format!("{host}:{}", s.port)] };
        let gone: Vec<IpAddr> = live.listeners.keys().filter(|ip| !ips.contains(ip)).copied().collect();
        for ip in gone {
            if let Some(st) = live.listeners.remove(&ip) {
                st.stop();
            }
        }
        let mut problems = vec![];
        for ip in &ips {
            if live.listeners.contains_key(ip) {
                continue;
            }
            let api = Arc::new(api::Api::new(
                devices::Devices::beside(&self.config),
                self.config.clone(),
                self.name.clone(),
                hosts.clone(),
                self.thumbs.clone(),
                self.shell.clone(),
            ));
            let tls = match server::tls_config(live.certs.clone()) {
                Ok(t) => t,
                Err(e) => return rt(Step::Problem, format!("{e:#}")),
            };
            match server::bind(SocketAddr::new(*ip, s.port)) {
                Ok(l) => {
                    let stop = server::Stop::default();
                    let st = stop.clone();
                    let _ = std::thread::Builder::new().name("phone-library-listen".into()).spawn(move || {
                        if let Err(e) = server::serve(l, tls, api, st) {
                            tracing::warn!("shotseer: phone library: {e:#}");
                        }
                    });
                    live.listeners.insert(*ip, stop);
                }
                Err(e) => problems.push(format!("{ip}: {e:#}")),
            }
        }
        if live.listeners.is_empty() {
            return rt(Step::Problem, format!("Couldn't listen: {}", problems.join("; ")));
        }
        let url = origin(&host, s.port);
        if live.advert.is_none() {
            live.advert =
                advertise(&crate::tether::phone::instance_name(&Settings::load_from(&self.config).sync.device_name), id, &url, s.port);
        }
        // 4. Can this network find the name? (A router's DNS-rebinding protection drops answers
        // that are private addresses.) Asked through the system's resolver, as the phone will.
        let dns_ok = {
            use std::net::ToSocketAddrs;
            let found: Vec<IpAddr> = (host.as_str(), s.port).to_socket_addrs().map(|a| a.map(|a| a.ip()).collect()).unwrap_or_default();
            let ok = found.iter().any(|f| ips.contains(f));
            let settled = live.pointed.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(3 * 60));
            if ok {
                Some(true)
            } else if settled {
                Some(false)
            } else {
                None
            }
        };
        let addresses: Vec<String> = live.listeners.keys().map(IpAddr::to_string).collect();
        let message = match dns_ok {
            Some(false) => format!(
                "Serving at {url}, but this network's DNS doesn't find the name: the router may block private addresses in public names (DNS-rebinding protection). Allow {ZONE} in the router's rebinding protection, or set the phone's DNS to 1.1.1.1"
            ),
            _ => format!("Serving at {url}"),
        };
        Runtime { step: Step::Ready, message, addresses, dns_ok, tunnel: None, at_ms: devices::now_ms() }
    }

    /// Anywhere: the loopback listener, the tunnel's token from the broker (kept in the keychain),
    /// cloudflared (downloaded the first time), and the connector running. The step says whether
    /// it's still coming (Working) or stuck (Problem).
    fn tunnel(&self, s: &MobileSettings, live: &mut Live, broker: &broker::Broker, id: &str) -> (TunnelRuntime, Step) {
        let url = tunnel::origin(id);
        let out = |up: bool, unavailable: bool, step: Step, message: String| {
            (TunnelRuntime { url: url.clone(), up, unavailable, working: step == Step::Working, message }, step)
        };
        // 1. The listener cloudflared brings requests to: loopback only, the tunnel's name only.
        if live.tunnel_listener.is_none() {
            let api = api::Api::new(
                devices::Devices::beside(&self.config),
                self.config.clone(),
                self.name.clone(),
                vec![tunnel::host(id)],
                self.thumbs.clone(),
                self.shell.clone(),
            )
            .behind_tunnel();
            match server::bind(SocketAddr::from(([127, 0, 0, 1], s.tunnel_port))) {
                Ok(l) => {
                    let stop = server::Stop::default();
                    let st = stop.clone();
                    let api = Arc::new(api);
                    let _ = std::thread::Builder::new().name("phone-library-tunnel".into()).spawn(move || {
                        if let Err(e) = server::serve_plain(l, api, st) {
                            tracing::warn!("shotseer: phone library (tunnel): {e:#}");
                        }
                    });
                    live.tunnel_listener = Some(stop);
                }
                Err(e) => {
                    return out(
                        false,
                        false,
                        Step::Problem,
                        format!("Couldn't listen on 127.0.0.1:{} for the tunnel: {e:#}", s.tunnel_port),
                    );
                }
            }
        }
        // 2. The tunnel and its token, from the broker.
        let again = if live.tunnel_error.is_some() { TUNNEL_RETRY } else { REPOINT };
        if live.tunnel_asked.is_none_or(|t| t.elapsed() > again) {
            live.tunnel_asked = Some(Instant::now());
            let host = host_name(id);
            let got = self.register(live, broker, &host).map_err(|r| anyhow::anyhow!(r.message)).and_then(|_| broker.tunnel(s.tunnel_port));
            match got {
                Ok(g) => {
                    live.tunnel_error = None;
                    if let Err(e) = tunnel::keep_token(&*self.secrets, &g.token) {
                        return out(false, false, Step::Problem, format!("Couldn't keep the tunnel's token in the keychain: {e:#}"));
                    }
                }
                Err(e) => {
                    let unavailable = tunnel::unavailable(&e);
                    if unavailable {
                        // Taken away (or never given): the connector stops and the old token goes.
                        self.stop_connector();
                        let _ = self.secrets.delete(tunnel::TOKEN_NAME);
                    }
                    live.tunnel_error = Some((format!("{e:#}"), unavailable));
                }
            }
        }
        let token = match self.secrets.get(tunnel::TOKEN_NAME) {
            Ok(Some(t)) if !t.trim().is_empty() => t,
            _ => {
                return match live.tunnel_error.clone() {
                    Some((m, true)) => out(false, true, Step::Problem, format!("Anywhere isn't available for this install: {m}")),
                    Some((m, false)) => {
                        out(false, false, Step::Problem, format!("Couldn't set up the tunnel: {m} (trying again in 10 minutes)"))
                    }
                    None => out(false, false, Step::Working, "Setting up the tunnel…".into()),
                };
            }
        };
        // 3. cloudflared: Shotseer's own copy (downloaded now, in the background) or one on PATH.
        if let Some(h) = live.fetching.take_if(|h| h.is_finished()) {
            match h.join() {
                Ok(Ok(_)) => live.fetch_failed = None,
                Ok(Err(e)) => live.fetch_failed = Some((Instant::now(), e)),
                Err(_) => live.fetch_failed = Some((Instant::now(), "the download stopped unexpectedly".into())),
            }
        }
        let Some(exe) = crate::components::cloudflared_path() else {
            if live.fetching.is_some() {
                return out(false, false, Step::Working, "Downloading cloudflared, Cloudflare's tunnel connector…".into());
            }
            if let Some((t, e)) = &live.fetch_failed
                && t.elapsed() < FETCH_BACKOFF
            {
                return out(false, false, Step::Problem, format!("Couldn't download cloudflared: {e} (trying again in 30 minutes)"));
            }
            live.fetching = std::thread::Builder::new()
                .name("cloudflared-download".into())
                .spawn(|| {
                    crate::components::ensure_cloudflared(&crate::components::Ctl::default(), &mut |_, _, _, _| {})
                        .map_err(|e| format!("{e:#}"))
                })
                .ok();
            return out(false, false, Step::Working, "Downloading cloudflared, Cloudflare's tunnel connector…".into());
        };
        // 4. The connector, restarted when the program or the token changes.
        let mut c = self.connector.lock().unwrap_or_else(|p| p.into_inner());
        if !c.as_ref().is_some_and(|x| x.runs(&exe, &token)) {
            drop(c.take());
            let _ = std::fs::create_dir_all(state_dir(&self.config));
            *c = Some(tunnel::Supervisor::start(exe, token, Some(tunnel::pidfile(&self.config)), tunnel::Backoff::default()));
        }
        let st = c.as_ref().map(tunnel::Supervisor::state).unwrap_or_default();
        drop(c);
        if st.connections > 0 {
            let note = match &live.tunnel_error {
                Some((m, _)) => format!(" (the DNS broker couldn't be asked just now: {m})"),
                None => String::new(),
            };
            out(true, false, Step::Ready, format!("Open from anywhere at {url}{note}"))
        } else if let Some(e) = st.last_error {
            out(false, false, if st.restarts > 2 { Step::Problem } else { Step::Working }, format!("Connecting to Cloudflare… ({e})"))
        } else {
            out(false, false, Step::Working, "Connecting to Cloudflare…".into())
        }
    }

    fn publish(&self, r: Runtime) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = r.clone();
        (self.on_change)(&r);
    }
}

/// One runtime from this network's part and the tunnel's.
fn combine(lan: Option<Runtime>, tunnel: Option<(TunnelRuntime, Step)>) -> Runtime {
    match (lan, tunnel) {
        (Some(l), None) => l,
        (None, Some((t, step))) => {
            let message = if t.up { format!("Serving at {} (from anywhere)", t.url) } else { t.message.clone() };
            Runtime { step, message, tunnel: Some(t), ..Runtime::default() }
        }
        (Some(mut l), Some((t, _))) => {
            if t.up {
                l.message = if l.step == Step::Ready {
                    format!("Serving at {} (from anywhere) and {} on this network", t.url, l.message.trim_start_matches("Serving at "))
                } else {
                    format!("Serving at {} (from anywhere). On this network: {}", t.url, l.message)
                };
                l.step = Step::Ready;
            } else if l.step == Step::Ready {
                l.message = format!("{} (this network only for now. Anywhere: {})", l.message, t.message);
            }
            l.tunnel = Some(t);
            l
        }
        (None, None) => rt(Step::Off, "Off"),
    }
}

#[cfg(test)]
mod tests;
