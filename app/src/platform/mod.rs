//! Per-platform integration. Each OS has its own file; this module holds what they share.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! platform_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            platform::open_privacy_settings,
            platform::display_headroom,
        ] $($rest)*)
    };
}
pub(crate) use platform_commands;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
pub(crate) use linux::*;
#[cfg(target_os = "macos")]
pub(crate) use macos::*;
#[cfg(windows)]
pub(crate) use windows::*;

/// The install's folder for the command line (`<install>\bin\shotseer.exe` on Windows; xtask's
/// `WIN_CLI_DIR`). Only it goes on PATH: the install folder itself holds `Shotseer.exe`, which
/// Windows would run for `shotseer` (J14-01).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const CLI_DIR: &str = "bin";

/// The user's PATH with the CLI folder of the app in `app_dir` added (or removed), and the app
/// folder itself never on it (an older install put it there). Entries compare without case, as
/// Windows does; everything else stays as it was, in order.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn path_with_cli(cur: &str, app_dir: &str, add: bool) -> String {
    let app = app_dir.trim_end_matches(['\\', '/']);
    let cli = format!("{app}\\{CLI_DIR}");
    let same = |p: &str, q: &str| p.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(q);
    let mut parts: Vec<&str> = cur.split(';').filter(|p| !p.is_empty() && !same(p, app) && !same(p, &cli)).collect();
    if add {
        parts.push(&cli);
    }
    parts.join(";")
}

/// Set while ejecting, so the card watcher doesn't mistake the vanishing card for a removal.
pub(crate) static EJECTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Keep the process's working directory off removable cards: Windows refuses to eject a
/// volume that a process is "standing in" (file dialogs and Explorer launches can put us there).
pub(crate) fn leave_cards() {
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let _ = std::env::set_current_dir(d);
    }
}

/// The card being ejected right now: thumbnails and the media server leave it alone meanwhile,
/// so Shotseer itself never holds a file open on it.
static EJECTING_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Is `p` on the card that's being ejected?
pub(crate) fn being_ejected(p: &Path) -> bool {
    EJECTING.load(Ordering::SeqCst)
        && EJECTING_ROOT.lock().unwrap_or_else(|p| p.into_inner()).as_deref().is_some_and(|r| crate::paths::is_under(p, r))
}

/// Why a card didn't eject: the app holding it, when the system names it (macOS).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EjectRefused {
    pub(crate) holder: Option<String>,
}

/// Safely eject a card. Ok once the volume is gone.
///
/// Windows: card readers that report as removable get the shell's Eject verb; readers that
/// report as fixed disks (e.g. ProGrade CFexpress/SD) have no Eject verb, so eject.ps1 asks Plug
/// and Play to eject the reader's USB device instead, as "Safely Remove Hardware" does.
pub(crate) fn eject(root: &Path) -> Result<(), EjectRefused> {
    /// Clears the ejecting state however eject ends (even by a panic).
    struct Ejecting;
    impl Drop for Ejecting {
        fn drop(&mut self) {
            *EJECTING_ROOT.lock().unwrap_or_else(|p| p.into_inner()) = None;
            EJECTING.store(false, Ordering::SeqCst);
        }
    }
    *EJECTING_ROOT.lock().unwrap_or_else(|p| p.into_inner()) = Some(root.to_path_buf());
    EJECTING.store(true, Ordering::SeqCst);
    let _guard = Ejecting;
    leave_cards();
    crate::media::stop_live_under(root);
    // A thumbnail or storyboard that was mid-read when the eject began holds the card for a
    // moment longer: one retry a second later.
    eject_volume(root).or_else(|_| {
        std::thread::sleep(Duration::from_secs(1));
        crate::media::stop_live_under(root);
        eject_volume(root)
    })
}

// ---------- stream MAC: what macOS does natively, the other systems' equivalents ----------

#[cfg(not(target_os = "macos"))]
pub(crate) fn window_shown(_app: &AppHandle) {}
#[cfg(not(target_os = "macos"))]
pub(crate) fn window_hidden(_app: &AppHandle) {}
/// Windows/Linux start hidden only with `--hidden` (the Run key passes it).
#[cfg(not(target_os = "macos"))]
pub(crate) fn hidden_start() -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn may_read_cards() -> bool {
    true
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn check_card_access(_app: &AppHandle) {}
#[cfg(not(target_os = "macos"))]
pub(crate) fn wait_for_cards(_seen: &mut u64, limit: Duration) {
    std::thread::sleep(limit);
}
/// Opens System Settings › Privacy & Security › Files & Folders on a Mac; elsewhere nothing asks for
/// permission to read cards. (Same words on every OS: they go into bindings.ts.)
#[cfg(not(target_os = "macos"))]
#[tauri::command]
#[specta::specta]
pub(crate) fn open_privacy_settings() -> Res<()> {
    Ok(())
}
/// The screen's HDR headroom (ADR 0029): how far above SDR white it can show, as a factor (1: SDR), or
/// None where it can't be read. Only macOS reports it; elsewhere the preview stays SDR. (Same words on
/// every OS: they go into bindings.ts.)
#[cfg(not(target_os = "macos"))]
#[tauri::command]
#[specta::specta]
pub(crate) fn display_headroom() -> Option<f32> {
    None
}
/// "Start with Windows": the autostart plugin's Run key.
#[cfg(not(target_os = "macos"))]
pub(crate) fn login_item_enabled(app: &AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn login_item_status_note(_app: &AppHandle) -> Option<String> {
    None
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn set_login_item(app: &AppHandle, on: bool) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let al = app.autolaunch();
    if on { al.enable() } else { al.disable() }.map_err(|e| err(e).to_string())?;
    al.is_enabled().map_err(|e| err(e).to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_cli_folder_goes_on_path_and_the_app_folder_comes_off() {
        let app = r"C:\Users\a\AppData\Local\ShotseerApp\current";
        let cur = r"C:\Windows;C:\USERS\A\APPDATA\LOCAL\SHOTSEERAPP\CURRENT\;%USERPROFILE%\bin";
        let added = super::path_with_cli(cur, app, true);
        assert_eq!(added, r"C:\Windows;%USERPROFILE%\bin;C:\Users\a\AppData\Local\ShotseerApp\current\bin");
        assert_eq!(super::path_with_cli(&added, app, true), added, "idempotent");
        assert_eq!(super::path_with_cli(&added, app, false), r"C:\Windows;%USERPROFILE%\bin");
    }
}
