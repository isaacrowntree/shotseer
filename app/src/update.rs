//! Keeping Siftshot and its components current (see docs/adr/0001 and 0002).
//!
//! * The app updates itself through Velopack: delta downloads from the release feed, applied
//!   on restart. The feed is GitHub Releases (not public yet, so checks quietly find nothing),
//!   or `SIFTSHOT_UPDATE_URL` (a URL or a local folder of `vpk pack` output, for testing).
//! * Components (ffmpeg, AI runtime, AI model) come from `siftshot::components`.
//!
//! Once a day, in the background, both are checked; anything newer is *offered*
//! (an "updates available" event the UI turns into a prompt). Nothing installs unasked.

use crate::events::{AppUpdateProgressEvent, UpdatesAvailableEvent};
use siftshot::api::{AppUpdate, Available};
use std::time::Duration;
use tauri::AppHandle;
use tauri_specta::Event as _;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, sources::AutoSource};

/// Where releases will be published. Until the repository is public this finds nothing.
pub const FEED: &str = "https://github.com/isaacrowntree/siftshot";

/// Built from source on this Mac by `./build-mac.sh` (`cargo xtask mac-install` sets `SIFTSHOT_SELF_BUILT`
/// at compile time). The feed's official build would replace it, so this copy never checks the feed or
/// updates itself; it says how to rebuild instead. Components still come at their latest (ADR 0003).
pub const SELF_BUILT: bool = option_env!("SIFTSHOT_SELF_BUILT").is_some();

/// What a self-built copy says instead of offering updates.
pub const SELF_BUILT_NOTE: &str = "Built from source: update with `git pull && ./build-mac.sh`.";

fn feed() -> String {
    std::env::var("SIFTSHOT_UPDATE_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| FEED.to_string())
}

/// Installed by the Siftshot installer (not a dev build run from target/), or a self-built copy in
/// Applications: either may register itself with the OS (login item, CLI link, Finder service).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn installed() -> bool {
    // macOS: an app run from the DMG or from a quarantine copy (App Translocation) isn't installed.
    #[cfg(target_os = "macos")]
    if !std::env::current_exe()
        .is_ok_and(|e| e.starts_with("/Applications") || e.starts_with(dirs::home_dir().unwrap_or_default().join("Applications")))
    {
        return false;
    }
    SELF_BUILT || manager().is_some()
}

/// None when this copy wasn't installed by Velopack (a dev build run from target/): it can't self-update.
fn manager() -> Option<UpdateManager> {
    UpdateManager::new(AutoSource::new(&feed()), None, None).ok()
}

pub fn check_app() -> (AppUpdate, Option<UpdateInfo>) {
    let (mut a, info, _) = check_app_reach();
    describe(&mut a);
    (a, info)
}

/// What the Siftshot row says (stream ONBOARD, J12-12/13): a failed check is never "Up to date", and
/// each state that needs the user names what to do.
pub fn describe(a: &mut AppUpdate) {
    let (status, note): (&str, Option<String>) = if a.self_built {
        ("self-built", Some(SELF_BUILT_NOTE.into()))
    } else if let Some(v) = &a.pending {
        ("pending", Some(format!("Siftshot {v} is downloaded. Restart Siftshot to finish updating.")))
    } else if let Some(v) = &a.available {
        ("available", Some(format!("Siftshot {v} is ready to download.")))
    } else if a.error.is_some() {
        (
            "check-failed",
            Some("Couldn't check for a new version of Siftshot: you may be offline. This version keeps working; Try again later.".into()),
        )
    } else if a.installed {
        ("up-to-date", None)
    } else if cfg!(target_os = "macos") && !cfg!(debug_assertions) {
        ("not-installed", Some("Move Siftshot to Applications to get updates and open at login.".into()))
    } else if cfg!(debug_assertions) {
        ("dev", Some("A development build: it doesn't update itself.".into()))
    } else {
        ("not-installed", Some("This copy wasn't installed by the Siftshot installer, so it can't update itself. Install it from the Siftshot website to get updates.".into()))
    };
    a.status = status.into();
    a.note = note;
}

/// Whether a check got an answer from the feed.
#[derive(PartialEq)]
enum Reach {
    /// Not installed by the installer: nothing to check.
    NotTried,
    /// The feed answered (including "no such feed": 404 until the repository is public).
    Answered,
    /// Couldn't get through (offline, DNS, timeout).
    Offline,
}

fn check_app_reach() -> (AppUpdate, Option<UpdateInfo>, Reach) {
    if SELF_BUILT {
        return (self_built_status(), None, Reach::NotTried);
    }
    let mut out = AppUpdate { current: env!("CARGO_PKG_VERSION").to_string(), ..Default::default() };
    let Some(um) = manager() else { return (out, None, Reach::NotTried) };
    out.installed = true;
    out.current = um.get_current_version_as_string();
    out.pending = um.get_update_pending_restart().map(|a| a.Version);
    match um.check_for_updates() {
        Ok(UpdateCheck::UpdateAvailable(info)) => {
            out.available = Some(info.TargetFullRelease.Version.clone());
            (out, Some(*info), Reach::Answered)
        }
        Ok(_) => (out, None, Reach::Answered),
        // No feed published (yet): not an error worth showing, and nothing to offer.
        Err(e) if http_status(&e).is_some_and(|c| c == 404 || c == 403 || c == 410) => (out, None, Reach::Answered),
        Err(e) => {
            let reach =
                if http_status(&e).is_some() || !matches!(e, velopack::Error::Network(_)) { Reach::Answered } else { Reach::Offline };
            out.error = Some(e.to_string());
            (out, None, reach)
        }
    }
}

/// A self-built copy: its own version, nothing offered, no feed contacted.
fn self_built_status() -> AppUpdate {
    let mut a =
        AppUpdate { current: env!("CARGO_PKG_VERSION").to_string(), installed: installed(), self_built: true, ..Default::default() };
    describe(&mut a);
    a
}

/// The HTTP status a feed request was refused with, if that's what went wrong.
fn http_status(e: &velopack::Error) -> Option<u16> {
    let velopack::Error::Network(n) = e else { return None };
    let velopack::NetworkError::Http(h) = &**n else { return None };
    // ureq: "http status: 404" (the app doesn't depend on ureq to match the variant).
    h.to_string().strip_prefix("http status: ")?.trim().parse().ok()
}

/// Download the newest release (deltas when possible), then restart into it.
pub fn install_app(app: &AppHandle) -> Result<(), String> {
    if SELF_BUILT {
        return Err(SELF_BUILT_NOTE.into());
    }
    let um = manager().ok_or("This copy of Siftshot wasn't installed by its installer, so it can't update itself.")?;
    let failed =
        |e: velopack::Error| format!("The update didn't download. Siftshot is unchanged: check your connection, then Try again.\n\n{e}");
    let info = match um.check_for_updates().map_err(failed)? {
        UpdateCheck::UpdateAvailable(i) => i,
        _ => return Err("Siftshot is already up to date.".into()),
    };
    let (tx, rx) = std::sync::mpsc::channel::<i16>();
    let app2 = app.clone();
    let ticker = std::thread::spawn(move || {
        for p in rx {
            let _ = AppUpdateProgressEvent(p).emit(&app2);
        }
    });
    um.download_updates(&info, Some(tx)).map_err(failed)?;
    let _ = ticker.join();
    let _ = AppUpdateProgressEvent(100i16).emit(app);
    // The updater waits for this process to exit, then applies and restarts. (Velopack's
    // apply_updates_and_restart calls exit() itself, which would skip Tauri's teardown and leave a
    // dead tray icon behind; app.exit runs it.)
    um.wait_exit_then_apply_updates(&*info, false, true, Vec::<String>::new()).map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

/// Check once a day. The time of the last check is kept on disk, so restarts and reboots
/// don't add checks: a minute after start (if a day has passed), then hourly looks at the clock.
pub fn spawn_checker(app: AppHandle) {
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() {
        return; // UI tests: never touch the network
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop {
            if due() {
                let (a, _, reach) = check_app_reach();
                let rows = siftshot::components::check();
                // Stamp once the internet answered (a missing feed or one source down still counts);
                // fully offline, try again next hour.
                let comps_reached = rows.iter().any(|s| s.latest.is_some());
                if reach == Reach::Answered || comps_reached {
                    stamp();
                }
                let comps: Vec<(String, String)> = rows
                    .into_iter()
                    .filter(|s| matches!(s.action, "install" | "update"))
                    .map(|s| (s.title.to_string(), s.latest.unwrap_or_default()))
                    .collect();
                let what = Available { app: a.available, components: comps.iter().map(|c| c.0.clone()).collect() };
                // Kept until the next check (or an install) says otherwise: the window, the tray and
                // the sidebar show it for as long as it's true, not just as a toast (J12-02).
                record_pending(&what);
                crate::tray::refresh_tray(&app);
                // Once per day at most, and never the same offer twice.
                let key = format!("{:?} {comps:?}", what.app);
                if (what.app.is_some() || !what.components.is_empty()) && should_announce(&key) {
                    let _ = UpdatesAvailableEvent(what).emit(&app);
                    announced(&key);
                }
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

const DAY: Duration = Duration::from_secs(24 * 3600);

// ---------- what's waiting to be installed, kept between checks (stream ONBOARD, J12-02) ----------

fn pending_file() -> std::path::PathBuf {
    siftshot::components::root().with_file_name("updates-available.json")
}

/// Remember what the last check found (an empty one clears it).
pub fn record_pending(a: &Available) {
    record_pending_in(&pending_file(), a)
}

fn record_pending_in(f: &std::path::Path, a: &Available) {
    if a.app.is_none() && a.components.is_empty() {
        let _ = std::fs::remove_file(f);
        return;
    }
    let _ = std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(f, serde_json::to_vec(a).unwrap_or_default());
}

/// What's waiting: the app (only while newer than this one; never for a self-built copy) and components.
pub fn pending() -> Available {
    pending_in(&pending_file())
}

fn pending_in(f: &std::path::Path) -> Available {
    let mut a: Available = std::fs::read(f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let newer = |v: &String| {
        let n = |s: &str| s.split(['.', '-']).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
        n(v) > n(env!("CARGO_PKG_VERSION"))
    };
    a.app = a.app.filter(|v| !SELF_BUILT && newer(v));
    a
}

/// Record a check's rows and app state as the pending list (a manual check counts as much as the daily one).
pub fn record_check(app: &AppUpdate, rows: &[siftshot::components::Status]) {
    // A failed check knows nothing new: keep what the last good one found.
    if app.error.is_some() && rows.iter().all(|r| r.latest.is_none()) {
        return;
    }
    let components = rows.iter().filter(|s| s.action == "update").map(|s| s.title.to_string()).collect();
    record_pending(&Available { app: app.available.clone(), components });
}

fn stamp_file() -> std::path::PathBuf {
    siftshot::components::root().with_file_name("last-update-check")
}

fn due() -> bool {
    std::fs::metadata(stamp_file()).and_then(|m| m.modified()).map_or(true, |t| t.elapsed().map_or(true, |e| e >= DAY))
}

fn stamp() {
    let f = stamp_file();
    let _ = std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(f, chrono::Local::now().to_rfc3339());
}

/// What the last "updates available" offer was (the versions), beside the check stamp; its
/// modification time is when it was made.
fn announced_file() -> std::path::PathBuf {
    siftshot::components::root().with_file_name("last-update-offer")
}

fn should_announce(key: &str) -> bool {
    let f = announced_file();
    let same = std::fs::read_to_string(&f).is_ok_and(|k| k == key);
    let recent = std::fs::metadata(&f).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < DAY));
    !same && !recent
}

fn announced(key: &str) {
    let f = announced_file();
    let _ = std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new(".")));
    let _ = std::fs::write(f, key);
}

/// Velopack's install/update/uninstall hooks. Must run first thing in main().
pub fn velopack_hooks(unregister: fn(), cli_on_path: fn(bool)) {
    #[allow(unused_mut)]
    let mut app = velopack::VelopackApp::build();
    // Windows has an uninstaller; on macOS the app is dragged to the Bin, so there's no hook.
    #[cfg(windows)]
    {
        app = app.on_after_install_fast_callback(move |_| cli_on_path(true));
        // Velopack kills this hook after ~30 s: the quick registry work first, the (multi-GB)
        // components last.
        app = app.on_before_uninstall_fast_callback(move |_| {
            let run = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", winreg::enums::KEY_SET_VALUE);
            if let Ok(k) = run {
                let _ = k.delete_value("Siftshot");
            }
            unregister();
            cli_on_path(false);
            // Downloaded components go with the app; the library, settings and AI index stay.
            // Always the default folder: SIFTSHOT_COMPONENTS could point anywhere.
            let _ = std::fs::remove_dir_all(siftshot::components::default_root());
        });
    }
    #[cfg(not(windows))]
    let _ = (unregister, cli_on_path);
    app.run();
    // A normal start: swap in components that were downloaded while their old copy was in use
    // (and undo interrupted installs) before anything loads them.
    siftshot::components::recover_all();
}

/// `Siftshot.exe --update-now`: update without the UI (scripts, and testing the feed).
/// Applies silently and restarts hidden in the tray. Exits the process either way.
pub fn update_now_and_exit() -> ! {
    let code = (|| -> Result<(), String> {
        if SELF_BUILT {
            return Err(SELF_BUILT_NOTE.into());
        }
        let um = manager().ok_or("not installed by the Siftshot installer")?;
        match um.check_for_updates().map_err(|e| e.to_string())? {
            UpdateCheck::UpdateAvailable(info) => {
                um.download_updates(&info, None).map_err(|e| e.to_string())?;
                um.apply_updates_and_restart_with_args(&*info, ["--hidden"]).map_err(|e| e.to_string())
            }
            _ => Ok(()),
        }
    })()
    .map_or_else(
        |e| {
            eprintln!("Siftshot: {e}");
            1
        },
        |_| 0,
    );
    std::process::exit(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// J12-12: offline, the row says the check failed and what to do, never "Up to date".
    #[test]
    fn a_failed_check_never_reads_up_to_date() {
        let mut a = AppUpdate { current: "0.1.5".into(), installed: true, error: Some("dns error".into()), ..Default::default() };
        describe(&mut a);
        assert_eq!(a.status, "check-failed");
        assert!(a.note.as_deref().is_some_and(|n| n.contains("offline") && n.contains("keeps working")), "{:?}", a.note);
        let mut ok = AppUpdate { current: "0.1.5".into(), installed: true, ..Default::default() };
        describe(&mut ok);
        assert_eq!((ok.status.as_str(), ok.note), ("up-to-date", None));
        let mut waiting = AppUpdate { installed: true, pending: Some("0.1.6".into()), ..Default::default() };
        describe(&mut waiting);
        assert_eq!(waiting.status, "pending");
        let mut sb = AppUpdate { self_built: true, available: Some("9.9.9".into()), ..Default::default() };
        describe(&mut sb);
        assert_eq!(sb.status, "self-built", "a self-built copy keeps its Built from source wording");
    }

    /// J12-02: what a check found stays until a later check (or an install) clears it; an app version
    /// that isn't newer than this one is never offered.
    #[test]
    fn pending_updates_persist_until_cleared() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("updates-available.json");
        assert_eq!(pending_in(&f), Available::default());
        record_pending_in(&f, &Available { app: Some("999.0.0".into()), components: vec!["ffmpeg".into()] });
        let p = pending_in(&f);
        assert_eq!(p.components, vec!["ffmpeg".to_string()]);
        assert_eq!(p.app.is_some(), !SELF_BUILT);
        record_pending_in(&f, &Available { app: Some(env!("CARGO_PKG_VERSION").into()), components: vec![] });
        assert_eq!(pending_in(&f).app, None, "this version is not an update to itself");
        record_pending_in(&f, &Available::default());
        assert!(!f.exists());
    }

    /// A self-built copy never contacts the feed and offers nothing; an ordinary build has no such flag.
    #[test]
    fn self_built_never_checks_the_feed() {
        let s = self_built_status();
        assert!(s.self_built && s.available.is_none() && s.error.is_none() && s.pending.is_none());
        assert_eq!(s.current, env!("CARGO_PKG_VERSION"));
        assert!(SELF_BUILT_NOTE.contains("git pull && ./build-mac.sh"));
        let (a, info, reach) = check_app_reach();
        assert_eq!(a.self_built, SELF_BUILT);
        if SELF_BUILT {
            assert!(info.is_none() && reach == Reach::NotTried && a.available.is_none());
        }
    }
}
