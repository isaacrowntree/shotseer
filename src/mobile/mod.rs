//! The phone library (ADR 0025): the library on a phone on the same network, as a web app
//! installed to the home screen, to browse and to share pictures and clips through the phone's own
//! share sheet (Instagram Stories, Feed and Reels, WhatsApp, AirDrop, Save to Photos).
//!
//! - **Off until switched on** (Settings › Phone, the tray, `siftshot mobile on`).
//! - **A public name, a private address.** The computer is `<install-id>.siftshot.<zone>`, the
//!   zone fixed per build ([`ZONE`], `k3j9x2qa.siftshot.zackdesign.biz`). Its DNS record points at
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
//! - [`Reach::Lan`] is the only way in today; a Cloudflare Tunnel mode (`cloudflared`, for use
//!   away from home) would be another [`Reach`]: its own name and certificate at Cloudflare's edge,
//!   the same API and pairing behind it.

pub mod acme;
pub mod api;
pub mod broker;
pub mod devices;
pub mod http;
pub mod server;

use crate::config::Settings;
use crate::publish::SecretStore;
use anyhow::Result;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The zone every library's name is under (fixed per build: `SIFTSHOT_PHONE_ZONE` at build time;
/// `nexxara.media` is the likely alternative for a released product).
pub const ZONE: &str = match option_env!("SIFTSHOT_PHONE_ZONE") {
    Some(z) => z,
    None => "zackdesign.biz",
};
/// The DNS broker for [`ZONE`] (`services/dns-broker`; `SIFTSHOT_PHONE_BROKER` at build time).
pub const BROKER: &str = match option_env!("SIFTSHOT_PHONE_BROKER") {
    Some(b) => b,
    None => "https://siftshot-dns.zackdesign.biz",
};
/// The port phones connect to (in the address and the QR code).
pub const DEFAULT_PORT: u16 = 47822;
/// The Bonjour service type (`_siftshot._tcp` is sync's: its browser would take this for a library).
pub const SERVICE: &str = "_siftshot-phone._tcp.local.";
/// How often the runner looks again (addresses, certificate, settings), at most.
const TICK: Duration = Duration::from_secs(30);
/// The DNS record is written again this often even when nothing changed (it may have been edited).
const REPOINT: Duration = Duration::from_secs(6 * 3600);
/// After a failed certificate request, wait this long (Let's Encrypt limits failed checks).
const ISSUE_BACKOFF: Duration = Duration::from_secs(30 * 60);
/// Install id letters (lowercase base32 without l, o: a DNS label people can read).
const ID_LETTERS: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// How phones reach the library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Reach {
    /// On the same network: the name points at this computer's LAN address.
    #[default]
    Lan,
}

/// Settings › Phone.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(default)]
pub struct MobileSettings {
    /// Serve the library to paired phones. Off by default.
    pub on: bool,
    /// This library's id in its name `<install_id>.siftshot.<zone>`: made once, kept with the
    /// settings. The DNS broker binds it to this computer's install key the first time.
    pub install_id: String,
    /// The port (in every address).
    pub port: u16,
    /// Let's Encrypt or its staging server (trying out; phones don't trust staging certificates).
    pub acme: acme::AcmeServer,
    pub reach: Reach,
}

impl Default for MobileSettings {
    fn default() -> Self {
        MobileSettings { on: false, install_id: String::new(), port: DEFAULT_PORT, acme: acme::AcmeServer::Production, reach: Reach::Lan }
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

/// This library's name: `<install-id>.siftshot.<ZONE>`.
pub fn host_name(install_id: &str) -> String {
    format!("{install_id}.siftshot.{ZONE}")
}

/// What phones open (`https://<host>:<port>`, no port when it's 443).
pub fn origin(host: &str, port: u16) -> String {
    if port == 443 { format!("https://{host}") } else { format!("https://{host}:{port}") }
}

/// The pairing address in the QR code. The code is in the fragment, which a browser never sends
/// to a server or in a Referer: only the app's own page reads it.
pub fn pair_url(host: &str, port: u16, code: &str) -> String {
    format!("{}/pair#code={code}", origin(host, port))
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
    /// When this was written (ms since 1970).
    pub at_ms: f64,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime { step: Step::Off, message: "Off".into(), addresses: vec![], dns_ok: None, at_ms: devices::now_ms() }
    }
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

/// Settings › Phone and `siftshot mobile status`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename = "MobileStatus")]
pub struct Status {
    pub on: bool,
    /// `<install-id>.siftshot.<zone>` (None until the install id is made, when first switched on or paired).
    pub host: Option<String>,
    /// What phones open.
    pub url: Option<String>,
    pub port: u16,
    /// The certificate on disk.
    pub cert: Option<acme::CertInfo>,
    pub staging: bool,
    pub devices: Vec<devices::Device>,
    pub pairing: Option<PairingShown>,
    /// The app's own state (None: the app isn't running it, CLI only).
    pub runtime: Option<Runtime>,
}

fn runtime_file(config: &Path) -> PathBuf {
    config.with_file_name("mobile-status.json")
}

/// The running app's last word, when it's recent.
pub fn last_runtime(config: &Path) -> Option<Runtime> {
    let r: Runtime = serde_json::from_slice(&std::fs::read(runtime_file(config)).ok()?).ok()?;
    (devices::now_ms() - r.at_ms < 3.0 * TICK.as_millis() as f64).then_some(r)
}

/// The status as it stands; `runtime` from the running server (None: read the app's file).
/// Reads only: it never makes the install id (that's a settings change).
pub fn status(config: &Path, runtime: Option<Runtime>) -> Status {
    let s = Settings::load_from(config).mobile;
    let host = valid_label(&s.install_id).then(|| host_name(&s.install_id));
    let devs = devices::Devices::beside(config);
    let pairing = host.as_ref().and_then(|h| shown(h, s.port, devs.pairing()?));
    let cert = acme::Store::new(&state_dir(config))
        .load()
        .map(|(_, i)| i)
        .filter(|i| host.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&i.host)));
    Status {
        on: s.on,
        url: host.as_ref().map(|h| origin(h, s.port)),
        host,
        port: s.port,
        cert,
        staging: s.acme == acme::AcmeServer::Staging,
        devices: devs.list(),
        pairing,
        runtime: runtime.or_else(|| last_runtime(config)),
    }
}

fn shown(host: &str, port: u16, p: devices::Pairing) -> Option<PairingShown> {
    let url = pair_url(host, port, &p.code);
    Some(PairingShown { code: devices::spaced(&p.code), qr_svg: qr_svg(&url).ok()?, url, until_ms: p.until_ms })
}

/// Open a pairing window (a new code, the old one stops working) and show it.
pub fn open_pairing(config: &Path) -> Result<PairingShown> {
    let host = host_name(&install_id(config)?);
    let s = Settings::load_from(config).mobile;
    let p = devices::Devices::beside(config).open_pairing()?;
    shown(&host, s.port, p).ok_or_else(|| anyhow::anyhow!("couldn't draw the QR code"))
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
    let host = format!("siftshot-{install_id}.local.");
    let info = mdns_sd::ServiceInfo::new(SERVICE, name, &host, "", port, &[("url", url), ("version", "1")][..]).ok()?.enable_addr_auto();
    let fullname = info.get_fullname().to_string();
    daemon.register(info).ok()?;
    Some(Advert { daemon, fullname })
}

/// Keeps the phone library going while it's on: the name's DNS record, the certificate, the
/// listeners and Bonjour, checked every [`TICK`] and whenever [`Runner::wake`] is called.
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
}

/// What the runner keeps between ticks.
#[derive(Default)]
struct Live {
    host: String,
    port: u16,
    pointed: Option<(Vec<IpAddr>, Instant)>,
    issue_failed: Option<Instant>,
    certs: Arc<server::Certs>,
    listeners: BTreeMap<IpAddr, server::Stop>,
    advert: Option<Advert>,
}

impl Live {
    fn stop(&mut self) {
        for (_, s) in std::mem::take(&mut self.listeners) {
            s.stop();
        }
        self.advert = None;
        self.pointed = None;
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
        let inner = Arc::new(Inner {
            config,
            secrets,
            thumbs,
            shell,
            name,
            on_change: Box::new(on_change),
            state: Mutex::new(Runtime::default()),
            wake: (Mutex::new(false), Condvar::new()),
        });
        let i = inner.clone();
        let _ = std::thread::Builder::new().name("phone-library".into()).spawn(move || {
            let mut live = Live::default();
            loop {
                let rt = i.tick(&mut live);
                let changed = {
                    let mut st = i.state.lock().unwrap_or_else(|p| p.into_inner());
                    let changed = (st.step, &st.message, &st.addresses, st.dns_ok) != (rt.step, &rt.message, &rt.addresses, rt.dns_ok);
                    *st = rt.clone();
                    changed
                };
                let _ = std::fs::write(runtime_file(&i.config), serde_json::to_vec(&rt).unwrap_or_default());
                if changed {
                    (i.on_change)(&rt);
                }
                let (m, cv) = &i.wake;
                let g = m.lock().unwrap_or_else(|p| p.into_inner());
                let (mut g, _) = cv.wait_timeout_while(g, TICK, |w| !*w).unwrap_or_else(|p| p.into_inner());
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
}

fn rt(step: Step, message: impl Into<String>) -> Runtime {
    Runtime { step, message: message.into(), ..Runtime::default() }
}

impl Inner {
    fn tick(&self, live: &mut Live) -> Runtime {
        let s = Settings::load_from(&self.config).mobile;
        if !s.on {
            live.stop();
            return rt(Step::Off, "Off");
        }
        let id = match install_id(&self.config) {
            Ok(id) => id,
            Err(e) => return rt(Step::Problem, format!("Couldn't save the settings: {e:#}")),
        };
        let host = host_name(&id);
        let ips = lan_ips();
        if ips.is_empty() {
            live.stop();
            return rt(Step::NoNetwork, "Not on a network: join Wi-Fi or plug in Ethernet");
        }
        if live.host != host || live.port != s.port {
            live.stop();
            live.host = host.clone();
            live.port = s.port;
        }
        let broker = match broker::Broker::url()
            .and_then(|u| Ok((u, broker::install_key(&*self.secrets)?)))
            .and_then(|(u, k)| broker::Broker::new(&u, &id, &k))
        {
            Ok(b) => b,
            Err(e) => return rt(Step::Problem, format!("{e:#}")),
        };
        // 1. The name is ours and points here.
        let stale = live.pointed.as_ref().is_none_or(|(p, t)| *p != ips || t.elapsed() > REPOINT);
        if stale {
            if let Err(e) = broker.register(None) {
                live.stop();
                let m = format!("{e:#}");
                let step = if m.contains("another key") { Step::NameTaken } else { Step::Problem };
                return rt(step, format!("Couldn't register {host}: {m}"));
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
            match acme::ensure(&store, &host, &le, &broker, devices::now_ms()) {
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
                            tracing::warn!("siftshot: phone library: {e:#}");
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
                advertise(&crate::tether::phone::instance_name(&Settings::load_from(&self.config).sync.device_name), &id, &url, s.port);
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
        Runtime { step: Step::Ready, message, addresses, dns_ok, at_ms: devices::now_ms() }
    }

    fn publish(&self, r: Runtime) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = r.clone();
        (self.on_change)(&r);
    }
}

#[cfg(test)]
mod tests;
