//! The phone library (ADR 0025, `siftshot::mobile`): the runner that serves it while it's on (on
//! this network, through the Cloudflare Tunnel, or both), the web app's files (embedded from
//! app/dist-phone by build.rs), and Settings › Phone's commands.

use crate::prelude::*;
use siftshot::mobile::{self, PairingShown, Reach, Runner, Status, api::Shell};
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
        let _ = MobileStatusEvent(mobile::status(&Settings::path(), Some(rt.clone()))).emit(&handle);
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
    crate::tray::refresh_tray(app);
    Ok(())
}

/// How phones reach the library: on this network, anywhere (Cloudflare Tunnel), or Automatic.
#[tauri::command]
#[specta::specta]
pub(crate) fn mobile_set_reach(reach: Reach) -> Res<Status> {
    let mut s = Settings::load();
    s.mobile.reach = reach;
    s.save().map_err(err)?;
    apply();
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
