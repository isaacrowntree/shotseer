//! `siftshot mobile status|on [--mode auto|tunnel|lan]|off|pair|qr|revoke`: the phone library (ADR 0025) from a script or
//! an agent. The app serves it; these read and change its settings and paired phones (shared files,
//! so the running app follows within half a minute).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::mobile::{self, devices::Device};

#[derive(Serialize, JsonSchema)]
pub struct SwitchOut {
    pub on: bool,
    /// `auto`, `tunnel` or `lan`.
    pub mode: mobile::Reach,
    /// What phones are given (the tunnel's address in tunnel and automatic modes).
    pub url: String,
    /// This network's address, when it's served.
    pub lan_url: Option<String>,
    /// The tunnel's address, when it runs.
    pub tunnel_url: Option<String>,
    pub dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct PairOut {
    /// The address in the QR code (`https://<name>/pair#code=…`); null with --dry-run.
    pub url: Option<String>,
    /// The code to type if the camera can't scan ("7KQ2M-X9D4R").
    pub code: Option<String>,
    pub until_ms: Option<f64>,
    pub dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct QrOut {
    /// What the QR code holds: the pairing address while a code is shown, else the library's address.
    pub url: String,
    pub pairing: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct RevokeOut {
    pub revoked: Vec<Device>,
    pub dry_run: bool,
}

pub fn run(cmd: crate::MobileCmd) -> Result<()> {
    let config = Settings::path();
    match cmd {
        crate::MobileCmd::Status => {
            let st = mobile::status(&config, None);
            say!(
                "Phone library: {} ({}) at {}",
                if st.on { "on" } else { "off" },
                mode_words(st.reach),
                st.url.as_deref().unwrap_or("(no address until first switched on)")
            );
            if let Some(t) = st.runtime.as_ref().and_then(|r| r.tunnel.as_ref()) {
                say!("  Tunnel: {}", t.message);
            }
            match &st.runtime {
                Some(r) => say!("  {}", r.message),
                None if st.on => say!("  The app isn't serving it now (it serves while Siftshot is open)."),
                None => {}
            }
            if let Some(c) = &st.cert {
                say!("  Certificate from {} until {}", c.issuer, fmt_ms(c.until_ms));
            }
            if st.devices.is_empty() {
                say!("  No phone paired: `siftshot mobile pair` shows a code.");
            }
            for d in &st.devices {
                say!(
                    "  {}  (last {}, {})  id {}",
                    d.name,
                    d.last_ms.map(fmt_ms).unwrap_or_else(|| "never".into()),
                    d.address.as_deref().unwrap_or("?"),
                    d.id
                );
            }
            if out::json() {
                out::emit("mobile status", &st)?;
            }
            Ok(())
        }
        crate::MobileCmd::On { dry_run, .. } | crate::MobileCmd::Off { dry_run } => {
            let (on, mode) = match &cmd {
                crate::MobileCmd::On { mode, .. } => (true, mode.as_deref().and_then(mobile::Reach::parse)),
                _ => (false, None),
            };
            let id = mobile::install_id(&config)?;
            let mut s = Settings::load();
            let reach = mode.unwrap_or(s.mobile.reach);
            let lan_url = reach.lan().then(|| mobile::origin(&mobile::host_name(&id), s.mobile.port));
            let tunnel_url = reach.tunnel().then(|| mobile::tunnel::origin(&id));
            let url = tunnel_url.clone().or(lan_url.clone()).unwrap_or_default();
            let what = if on { format!("on, {}", mode_words(reach)) } else { "off".into() };
            if dry_run {
                say!("Would switch the phone library {what} ({url}). Nothing changed.");
            } else {
                s.mobile.on = on;
                s.mobile.reach = reach;
                s.save()?;
                say!("Phone library {what} ({url}); the app follows within half a minute.");
            }
            if on && reach.tunnel() && !dry_run {
                say!("The first time, the app downloads cloudflared (Cloudflare's tunnel connector, about 20 MB).");
            }
            if out::json() {
                out::emit(if on { "mobile on" } else { "mobile off" }, &SwitchOut { on, mode: reach, url, lan_url, tunnel_url, dry_run })?;
            }
            Ok(())
        }
        crate::MobileCmd::Pair { dry_run } => {
            let p = if dry_run {
                say!("Would show a new pairing code (any code shown before stops working). Nothing changed.");
                None
            } else {
                let p = mobile::open_pairing(&config, None)?;
                if !out::json()
                    && std::io::IsTerminal::is_terminal(&std::io::stdout())
                    && let Ok(q) = mobile::qr_text(&p.url)
                {
                    println!("{q}");
                }
                say!("Scan with the phone's camera, or open {} and type {}", p.url.split('#').next().unwrap_or(""), p.code);
                say!("It works once, for 10 minutes.");
                Some(p)
            };
            if !Settings::load().mobile.on {
                say!("Note: the phone library is off: `siftshot mobile on`, or Siftshot ▸ Settings ▸ Phone.");
            }
            if out::json() {
                out::emit(
                    "mobile pair",
                    &PairOut {
                        url: p.as_ref().map(|p| p.url.clone()),
                        code: p.as_ref().map(|p| p.code.clone()),
                        until_ms: p.map(|p| p.until_ms),
                        dry_run,
                    },
                )?;
            }
            Ok(())
        }
        crate::MobileCmd::Qr => {
            let st = mobile::status(&config, None);
            let (url, pairing) = match (&st.pairing, &st.url) {
                (Some(p), _) => (p.url.clone(), true),
                (None, Some(u)) => (u.clone(), false),
                (None, None) => {
                    return Err(fail_hint(
                        Code::NotFound,
                        "The phone library has no address yet.",
                        "`siftshot mobile on` or `siftshot mobile pair` makes one.",
                    ));
                }
            };
            if !out::json() {
                println!("{}", mobile::qr_text(&url)?);
            }
            say!("{url}");
            if out::json() {
                out::emit("mobile qr", &QrOut { url, pairing })?;
            }
            Ok(())
        }
        crate::MobileCmd::Revoke { device, all, dry_run, yes } => {
            if all == device.is_some() {
                return Err(fail(Code::Usage, "name one phone, or --all"));
            }
            let devs = mobile::devices::Devices::beside(&config);
            let chosen: Vec<Device> =
                devs.list().into_iter().filter(|d| device.as_deref().is_none_or(|w| d.id == w || d.name == w)).collect();
            if chosen.is_empty() && device.is_some() {
                return Err(fail_hint(
                    Code::NotFound,
                    format!("No paired phone is called {:?}.", device.unwrap_or_default()),
                    "`siftshot mobile status` lists them.",
                ));
            }
            let names = chosen.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", ");
            let revoked = if dry_run {
                say!("Would revoke {}. Nothing changed.", if names.is_empty() { "no phone" } else { &names });
                chosen
            } else if chosen.is_empty() {
                say!("No phone is paired.");
                vec![]
            } else {
                out::confirm(&format!("Revoke {names}? It can't open the library until it pairs again."), yes)?;
                let gone = devs.revoke(device.as_deref())?;
                say!("Revoked {}.", gone.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join(", "));
                gone
            };
            if out::json() {
                out::emit("mobile revoke", &RevokeOut { revoked, dry_run })?;
            }
            Ok(())
        }
    }
}

fn mode_words(r: mobile::Reach) -> &'static str {
    match r {
        mobile::Reach::Auto => "automatic: anywhere through Cloudflare, this network as a fallback",
        mobile::Reach::Tunnel => "anywhere, through Cloudflare",
        mobile::Reach::Lan => "on this network",
    }
}

fn fmt_ms(ms: f64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "?".into())
}
