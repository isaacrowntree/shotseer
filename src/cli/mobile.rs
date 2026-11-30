//! `siftshot mobile status|on|off|pair|qr|revoke`: the phone library (ADR 0024) from a script or
//! an agent. The app serves it; these read and change its settings and paired phones (shared files,
//! so the running app follows within half a minute).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::mobile::{self, devices::Device};

#[derive(Serialize, JsonSchema)]
pub struct SwitchOut {
    pub on: bool,
    pub url: String,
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
                "Phone library: {} at {}",
                if st.on { "on" } else { "off" },
                st.url.as_deref().unwrap_or("(no address until first switched on)")
            );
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
        crate::MobileCmd::On { dry_run } | crate::MobileCmd::Off { dry_run } => {
            let on = matches!(cmd, crate::MobileCmd::On { .. });
            let host = mobile::host_name(&mobile::install_id(&config)?);
            let mut s = Settings::load();
            let url = mobile::origin(&host, s.mobile.port);
            if dry_run {
                say!("Would switch the phone library {} ({url}). Nothing changed.", if on { "on" } else { "off" });
            } else {
                s.mobile.on = on;
                s.save()?;
                say!("Phone library {} ({url}); the app follows within half a minute.", if on { "on" } else { "off" });
            }
            if out::json() {
                out::emit(if on { "mobile on" } else { "mobile off" }, &SwitchOut { on, url, dry_run })?;
            }
            Ok(())
        }
        crate::MobileCmd::Pair { dry_run } => {
            let p = if dry_run {
                say!("Would show a new pairing code (any code shown before stops working). Nothing changed.");
                None
            } else {
                let p = mobile::open_pairing(&config)?;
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

fn fmt_ms(ms: f64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "?".into())
}
