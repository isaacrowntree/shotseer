//! Keeping Siftshot and its components current (see docs/adr/0001 and 0002).
//!
//! * The app updates itself through Velopack: delta downloads from the release feed, applied
//!   on restart. The feed is GitHub Releases (not public yet, so checks quietly find nothing),
//!   or `SIFTSHOT_UPDATE_URL` (a URL or a local folder of `vpk pack` output, for testing).
//! * Components (ffmpeg, AI runtime, AI model) come from `siftshot::components`.
//!
//! Once a day, in the background, both are checked; anything newer is *offered*
//! (an "updates available" event the UI turns into a prompt). Nothing installs unasked.

use siftshot::api::{AppUpdate, Available};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, sources::AutoSource};

/// Where releases will be published. Until the repository is public this finds nothing.
pub const FEED: &str = "https://github.com/isaacrowntree/siftshot";

fn feed() -> String {
    std::env::var("SIFTSHOT_UPDATE_URL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| FEED.to_string())
}

/// Installed by the Siftshot installer (not a dev build run from target/).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn installed() -> bool {
    // macOS: an app run from the DMG or from a quarantine copy (App Translocation) isn't installed.
    #[cfg(target_os = "macos")]
    if !std::env::current_exe()
        .is_ok_and(|e| e.starts_with("/Applications") || e.starts_with(dirs::home_dir().unwrap_or_default().join("Applications")))
    {
        return false;
    }
    manager().is_some()
}

/// None when this copy wasn't installed by Velopack (a dev build run from target/): it can't self-update.
fn manager() -> Option<UpdateManager> {
    UpdateManager::new(AutoSource::new(&feed()), None, None).ok()
}

pub fn check_app() -> (AppUpdate, Option<UpdateInfo>) {
    let mut out = AppUpdate { current: env!("CARGO_PKG_VERSION").to_string(), ..Default::default() };
    let Some(um) = manager() else { return (out, None) };
    out.installed = true;
    out.current = um.get_current_version_as_string();
    out.pending = um.get_update_pending_restart().map(|a| a.Version);
    match um.check_for_updates() {
        Ok(UpdateCheck::UpdateAvailable(info)) => {
            out.available = Some(info.TargetFullRelease.Version.clone());
            (out, Some(*info))
        }
        Ok(_) => (out, None),
        Err(e) => {
            out.error = Some(e.to_string());
            (out, None)
        }
    }
}

/// Download the newest release (deltas when possible), then restart into it.
pub fn install_app(app: &AppHandle) -> Result<(), String> {
    let um = manager().ok_or("This copy of Siftshot wasn't installed by its installer, so it can't update itself.")?;
    let info = match um.check_for_updates().map_err(|e| e.to_string())? {
        UpdateCheck::UpdateAvailable(i) => i,
        _ => return Err("Siftshot is already up to date.".into()),
    };
    let (tx, rx) = std::sync::mpsc::channel::<i16>();
    let app2 = app.clone();
    let ticker = std::thread::spawn(move || {
        for p in rx {
            let _ = app2.emit("app-update-progress", p);
        }
    });
    um.download_updates(&info, Some(tx)).map_err(|e| e.to_string())?;
    let _ = ticker.join();
    let _ = app.emit("app-update-progress", 100i16);
    um.apply_updates_and_restart(&*info).map_err(|e| e.to_string())?;
    // Velopack's updater takes over once we're gone.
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
                let (a, _) = check_app();
                let rows = siftshot::components::check();
                // Stamp only a check that reached everything; offline, try again next hour.
                let offline = a.error.is_some() || rows.iter().any(|s| s.note.as_deref().is_some_and(|n| n.starts_with("Couldn't check")));
                if !offline {
                    stamp();
                }
                let comps: Vec<String> =
                    rows.into_iter().filter(|s| matches!(s.action, "install" | "update")).map(|s| s.title.to_string()).collect();
                if a.available.is_some() || !comps.is_empty() {
                    let _ = app.emit("updates-available", Available { app: a.available, components: comps });
                }
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
}

const DAY: Duration = Duration::from_secs(24 * 3600);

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

/// Velopack's install/update/uninstall hooks. Must run first thing in main().
pub fn velopack_hooks(unregister: fn(), cli_on_path: fn(bool)) {
    #[allow(unused_mut)]
    let mut app = velopack::VelopackApp::build();
    // Windows has an uninstaller; on macOS the app is dragged to the Bin, so there's no hook.
    #[cfg(windows)]
    {
        app = app.on_after_install_fast_callback(move |_| cli_on_path(true));
        app = app.on_before_uninstall_fast_callback(move |_| {
            unregister();
            cli_on_path(false);
            // Downloaded components go with the app; the library, settings and AI index stay.
            let _ = std::fs::remove_dir_all(siftshot::components::root());
            let run = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", winreg::enums::KEY_SET_VALUE);
            if let Ok(k) = run {
                let _ = k.delete_value("Siftshot");
            }
        });
    }
    #[cfg(not(windows))]
    let _ = (unregister, cli_on_path);
    app.run();
}

/// `Siftshot.exe --update-now`: update without the UI (scripts, and testing the feed).
/// Applies silently and restarts hidden in the tray. Exits the process either way.
pub fn update_now_and_exit() -> ! {
    let code = (|| -> Result<(), String> {
        let um = manager().ok_or("not installed by the Siftshot installer")?;
        match um.check_for_updates().map_err(|e| e.to_string())? {
            UpdateCheck::UpdateAvailable(info) => {
                um.download_updates(&info, None).map_err(|e| e.to_string())?;
                um.apply_updates_and_restart_with_args(&*info, ["--hidden"]).map_err(|e| e.to_string())
            }
            _ => Ok(()),
        }
    })()
    .map_or(1, |_| 0);
    std::process::exit(code)
}
