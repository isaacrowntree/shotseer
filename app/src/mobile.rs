//! The phone library (ADR 0025, `siftshot::mobile`): the runner that serves it while it's on (on
//! this network, through the Cloudflare Tunnel, or both), the web app's files (embedded from
//! app/dist-phone by build.rs), and Settings › Phone's commands.

use crate::prelude::*;
use siftshot::mobile::{self, PairingShown, Reach, Runner, Runtime, Status, Step, api::Shell};
use std::borrow::Cow;
use std::sync::OnceLock;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! mobile_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            mobile::mobile_status,
            mobile::mobile_set_on,
            mobile::mobile_set_reach,
            mobile::mobile_pair,
            mobile::mobile_stop_pairing,
            mobile::mobile_revoke,
            mobile::mobile_reach,
            mobile::mobile_forget,
        ] $($rest)*)
    };
}
pub(crate) use mobile_commands;

mod assets {
    include!(concat!(env!("OUT_DIR"), "/phone_assets.rs"));
}

/// The web app's files, exactly as built: nothing is read from disk at run time.
struct Embedded;
impl Shell for Embedded {
    fn get(&self, path: &str) -> Option<(Cow<'static, [u8]>, &'static str)> {
        let want = if path == "/" { "/index.html" } else { path };
        assets::PHONE_ASSETS
            .iter()
            .find(|(p, _, _)| *p == want)
            .map(|(_, b, ct)| (Cow::Borrowed(*b), *ct))
            .or_else(|| siftshot::mobile::api::NoShell.get(want))
    }
}

static RUNNER: OnceLock<Runner> = OnceLock::new();

/// Start the runner (it serves only while Settings › Phone is on).
pub(crate) fn start(app: &AppHandle) {
    let thumbs: Arc<siftshot::mobile::api::Thumbnails> = Arc::new(|p: &Path, w: u32, e: Option<&str>| match e {
        Some(e) => crate::thumbs::cache().get_edited(p, w, e).map(|(b, _, _)| b),
        None => crate::thumbs::cache().get(p, w).map(|(b, _)| b),
    });
    let secrets: Arc<dyn siftshot::publish::SecretStore> = Arc::from(crate::publish::store());
    let name = siftshot::tether::phone::instance_name(&Settings::load().sync.device_name);
    let handle = app.clone();
    let r = Runner::start(Settings::path(), secrets, thumbs, Arc::new(Embedded), name, move |rt| {
        let st = mobile::status(&Settings::path(), Some(rt.clone()));
        let _ = PhoneReachEvent(reach_of(&st)).emit(&handle);
        let _ = MobileStatusEvent(st).emit(&handle);
        crate::tray::refresh_tray(&handle);
    });
    let _ = RUNNER.set(r);
}

/// Settings changed: look again now.
pub(crate) fn apply() {
    if let Some(r) = RUNNER.get() {
        r.wake();
    }
}

/// Siftshot is quitting: stop cloudflared (it would otherwise outlive the app).
pub(crate) fn stop_for_exit() {
    if let Some(r) = RUNNER.get() {
        r.stop_for_exit();
    }
}

pub(crate) fn is_on() -> bool {
    Settings::load().mobile.on
}

fn now(rt: bool) -> Status {
    mobile::status(&Settings::path(), if rt { RUNNER.get().map(Runner::runtime) } else { None })
}

/// Settings › Phone: on or off, the address, the certificate, the paired phones, the code shown.
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_status() -> Status {
    now(true)
}

/// Switch the phone library on or off (the tray's item does the same).
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_set_on(app: AppHandle, on: bool) -> Res<Status> {
    set_on(&app, on)?;
    Ok(now(true))
}

pub(crate) fn set_on(app: &AppHandle, on: bool) -> Res<()> {
    mobile::install_id(&Settings::path()).map_err(err)?;
    let mut s = Settings::load();
    s.mobile.on = on;
    s.save().map_err(err)?;
    apply();
    // Said at once (off, or starting); the runner's own report follows when it has looked.
    let _ = PhoneReachEvent(reach_now()).emit(app);
    crate::tray::refresh_tray(app);
    Ok(())
}

/// How phones reach the library: on this network, anywhere (Cloudflare Tunnel), or Automatic.
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_set_reach(app: AppHandle, reach: Reach) -> Res<Status> {
    let mut s = Settings::load();
    s.mobile.reach = reach;
    s.save().map_err(err)?;
    apply();
    let _ = PhoneReachEvent(reach_now()).emit(&app);
    crate::tray::refresh_tray(&app);
    Ok(now(true))
}

/// Show a pairing QR code (a new one-time code for 10 minutes) at the address phones are given.
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_pair() -> Res<PairingShown> {
    mobile::open_pairing(&Settings::path(), RUNNER.get().map(Runner::runtime)).map_err(err)
}

/// Stop showing the code.
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_stop_pairing() -> Res<()> {
    mobile::devices::Devices::beside_settings().close_pairing().map_err(err)
}

/// Revoke a paired phone: it can't open the library (or any picture it had) until paired again.
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_revoke(id: String) -> Res<Status> {
    mobile::devices::Devices::beside_settings().revoke(Some(&id)).map_err(err)?;
    Ok(now(true))
}

// ---------- reachable from where: the window's badge and the tray (stream DESKUI) ----------

/// Whether phones can reach the library now, and from where: from what the runner reports (serving,
/// the tunnel's connections), never from the switch alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Reachable {
    /// Switched off: nothing is served.
    Off,
    /// Switched on, not serving yet (the runner hasn't looked, a certificate, the tunnel connecting).
    Starting,
    /// Served on this network only.
    Lan,
    /// Through the Cloudflare Tunnel: a phone anywhere on the internet can open it.
    Online,
    /// On, but something's wrong: the tunnel down or its connector restarting, the DNS broker
    /// unreachable, no network, the router hiding the name.
    Problem,
}

/// The phone library as the badge in the window and the tray menu show it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub(crate) struct PhoneReach {
    pub state: Reachable,
    /// The switch (Settings › Phone, the tray, the badge's popover).
    pub on: bool,
    pub reach: Reach,
    /// A few words for the badge and the tray ("Online", "On this network").
    pub label: String,
    /// What the runner says ("Serving at …", why it stopped).
    pub message: String,
    /// The address phones are given.
    pub url: Option<String>,
    /// Phones paired (they stay paired while it's off).
    pub phones: u32,
}

/// The one rule for the badge and the tray, from a status (`mobile::status`).
pub(crate) fn reach_of(s: &Status) -> PhoneReach {
    let (state, label) = if !s.on {
        (Reachable::Off, "Off")
    } else {
        match s.runtime.as_ref() {
            None => (Reachable::Starting, "Starting"),
            Some(r) => classify(s.reach, r),
        }
    };
    let message = match (state, s.runtime.as_ref()) {
        (Reachable::Off, _) => "Off: nothing is served; paired phones stay paired".to_string(),
        (_, Some(r)) if r.step != Step::Off => r.message.clone(),
        _ => "Starting…".to_string(),
    };
    PhoneReach {
        state,
        on: s.on,
        reach: s.reach,
        label: label.into(),
        message,
        url: if matches!(state, Reachable::Off) { None } else { s.url.clone() },
        phones: s.devices.len() as u32,
    }
}

fn classify(reach: Reach, r: &Runtime) -> (Reachable, &'static str) {
    let tunnel = r.tunnel.as_ref();
    if tunnel.is_some_and(|t| t.up) {
        return (Reachable::Online, "Online");
    }
    let lan_ready = r.step == Step::Ready && !r.addresses.is_empty() && r.dns_ok != Some(false);
    match (reach, r.step) {
        // On, but the runner hasn't looked since.
        (_, Step::Off) => (Reachable::Starting, "Starting"),
        (Reach::Lan, Step::Ready) if lan_ready => (Reachable::Lan, "On this network"),
        (Reach::Lan | Reach::Tunnel, Step::Working) => (Reachable::Starting, "Starting"),
        (Reach::Lan | Reach::Tunnel, _) => (Reachable::Problem, "Problem"),
        (Reach::Auto, _) => match tunnel {
            // Connecting (or the connector's first retries): this network meanwhile, if it serves.
            Some(t) if t.working => {
                if lan_ready {
                    (Reachable::Lan, "On this network")
                } else {
                    (Reachable::Starting, "Starting")
                }
            }
            // This install isn't given a tunnel: Automatic is this network.
            Some(t) if t.unavailable && lan_ready => (Reachable::Lan, "On this network"),
            _ if r.step == Step::Working => (Reachable::Starting, "Starting"),
            _ => (Reachable::Problem, "Problem"),
        },
    }
}

/// The badge's state now.
pub(crate) fn reach_now() -> PhoneReach {
    reach_of(&now(true))
}

/// The window's badge: whether phones can reach the library, and from where.
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_reach() -> PhoneReach {
    reach_now()
}

#[cfg(test)]
mod tests {
    use super::*;
    use siftshot::mobile::TunnelRuntime;

    fn status(on: bool, reach: Reach, rt: Option<Runtime>) -> Status {
        Status {
            on,
            reach,
            host: None,
            url: Some("https://x".into()),
            lan_url: None,
            tunnel_url: None,
            port: 0,
            cert: None,
            staging: false,
            devices: vec![],
            pairing: None,
            runtime: rt,
            forget_pending: vec![],
        }
    }
    fn rt(step: Step, addresses: &[&str], tunnel: Option<(bool, bool, bool)>) -> Runtime {
        Runtime {
            step,
            message: "m".into(),
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            dns_ok: None,
            tunnel: tunnel.map(|(up, unavailable, working)| TunnelRuntime {
                url: "https://t".into(),
                up,
                unavailable,
                working,
                message: "t".into(),
            }),
            at_ms: 0.0,
        }
    }
    fn state(on: bool, reach: Reach, r: Option<Runtime>) -> Reachable {
        reach_of(&status(on, reach, r)).state
    }

    /// Off is off whatever the runner last said; on is what the runner reports, not the switch.
    #[test]
    fn the_badge_follows_what_is_served() {
        use Reachable::*;
        let up = Some((true, false, false));
        assert_eq!(state(false, Reach::Auto, Some(rt(Step::Ready, &["10.0.0.2"], up))), Off);
        assert_eq!(reach_of(&status(false, Reach::Auto, None)).url, None, "no address shown while off");
        assert_eq!(state(true, Reach::Auto, None), Starting);
        assert_eq!(state(true, Reach::Auto, Some(rt(Step::Off, &[], None))), Starting, "switched on, not looked yet");
        // Online only with the tunnel's connections up.
        assert_eq!(state(true, Reach::Tunnel, Some(rt(Step::Ready, &[], up))), Online);
        assert_eq!(state(true, Reach::Auto, Some(rt(Step::Ready, &["10.0.0.2"], up))), Online);
        assert_eq!(state(true, Reach::Tunnel, Some(rt(Step::Working, &[], Some((false, false, true))))), Starting);
        // The connector restarting again and again, or the broker unreachable: a problem.
        assert_eq!(state(true, Reach::Tunnel, Some(rt(Step::Problem, &[], Some((false, false, false))))), Problem);
        assert_eq!(state(true, Reach::Auto, Some(rt(Step::Ready, &["10.0.0.2"], Some((false, false, false))))), Problem);
        assert_eq!(state(true, Reach::Lan, Some(rt(Step::Problem, &[], None))), Problem);
        // Automatic while the tunnel connects, or where this install has none: this network.
        assert_eq!(state(true, Reach::Auto, Some(rt(Step::Ready, &["10.0.0.2"], Some((false, false, true))))), Lan);
        assert_eq!(state(true, Reach::Auto, Some(rt(Step::Ready, &["10.0.0.2"], Some((false, true, false))))), Lan);
        assert_eq!(state(true, Reach::Lan, Some(rt(Step::Ready, &["10.0.0.2"], None))), Lan);
        // Served, but this network's DNS hides the name (router rebinding protection).
        let mut hidden = rt(Step::Ready, &["10.0.0.2"], None);
        hidden.dns_ok = Some(false);
        assert_eq!(state(true, Reach::Lan, Some(hidden)), Problem);
    }
}

/// Forget this computer (Settings › Phone, after a confirm): off, its tunnel and names removed at
/// Cloudflare (or pending, retried by the runner), every phone revoked, the keychain entries,
/// certificate and ACME accounts deleted, a new install id. What was done.
#[tauri::command]
#[specta::specta]
pub(crate) async fn mobile_forget(app: AppHandle) -> Res<mobile::forget::Forgotten> {
    let f = tauri::async_runtime::spawn_blocking(|| {
        let secrets = crate::publish::store();
        let cf = mobile::forget::ViaBroker::new().ok();
        mobile::forget::forget(&Settings::path(), &*secrets, cf.as_ref().map(|c| c as &dyn mobile::forget::Cloudflare), &mut || {
            if let Some(r) = RUNNER.get() {
                r.stop_now();
            }
        })
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    crate::tray::refresh_tray(&app);
    let _ = MobileStatusEvent(now(true)).emit(&app);
    Ok(f)
}
