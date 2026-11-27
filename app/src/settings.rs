//! Settings, the first-run defaults, and small file/OS helpers the UI calls.

use crate::prelude::*;

// ---------- commands: app / settings ----------

/// The library's default folder inside Pictures or Videos: a `Siftshot` folder of its own on every OS,
/// never the whole folder (Windows' Pictures holds Screenshots, Camera Roll and Saved Pictures, which
/// would fill the library home and the AI index: J1-01; macOS keeps the Photos library there).
pub(crate) fn default_library(base: Option<PathBuf>) -> Option<PathBuf> {
    base.map(|d| d.join("Siftshot"))
}

pub(crate) fn defaults() -> Settings {
    let mut s = Settings::default();
    // SIFTSHOT_DEFAULT_PHOTOS / _VIDEOS override the first-run defaults (used by the UI tests).
    s.photos.dest = std::env::var_os("SIFTSHOT_DEFAULT_PHOTOS").map(PathBuf::from).or_else(|| default_library(dirs::picture_dir()));
    s.videos.dest = std::env::var_os("SIFTSHOT_DEFAULT_VIDEOS").map(PathBuf::from).or_else(|| default_library(dirs::video_dir()));
    s.photos.backup = std::env::var_os("SIFTSHOT_DEFAULT_PHOTOS_BACKUP").map(PathBuf::from);
    s
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn app_info(app: AppHandle) -> Res<AppInfo> {
    // Reads settings, looks at the cards and for ffmpeg: disk work, never on the main thread.
    tauri::async_runtime::spawn_blocking(move || -> Res<AppInfo> {
        // UI test hook: while this file exists, starting fails (the "couldn't start" screen, J12-05).
        if std::env::var_os("SIFTSHOT_TEST_FAIL_BOOT").is_some_and(|f| Path::new(&f).exists()) {
            return Err("test: the settings folder can't be read (SIFTSHOT_TEST_FAIL_BOOT)".to_string());
        }
        let state = app.state::<AppState>();
        let first_run = !Settings::path().exists();
        let needs_components = siftshot::video::ffmpeg().is_none() || !siftshot::ml::available();
        let cards: Vec<PathBuf> = state.cards.lock().unwrap_or_else(|p| p.into_inner()).clone();
        Ok(AppInfo {
            settings: if first_run { defaults() } else { Settings::load() },
            first_run,
            defaults: defaults(),
            cards: cards.iter().map(|c| card_info(c)).collect(),
            importing: state.progress.lock().unwrap_or_else(|p| p.into_inner()).is_some(),
            // stream MAC: Login Items (SMAppService) on macOS, the Run key elsewhere.
            autostart: autostart_enabled(&app),
            autostart_note: crate::platform::login_item_status_note(&app),
            settings_path: Settings::path().display().to_string(),
            version: env!("CARGO_PKG_VERSION").into(),
            needs_components,
            offer_components: crate::updates::offer_components(needs_components),
            autostart_possible: autostart_possible(),
            tray_hint: tray_hint().into(),
            log_path: crate::logging::log_file().map(|p| p.display().to_string()),
            last_crash: crate::logging::unseen_crash().map(|p| p.display().to_string()),
            os: crate::logging::os_description(),
        })
    })
    .await
    .map_err(err)?
}

/// Where the tray / menu bar icon is, honestly, per OS (J1-07).
pub(crate) fn tray_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "Siftshot's icon sits in the menu bar at the top right of your screen. Closing the window leaves it there, watching for cards; quit from that icon."
    } else if cfg!(windows) {
        "Siftshot's icon sits by the clock. Windows may tuck new icons under the ^ arrow: drag it onto the taskbar to keep it in view. Closing the window leaves it there, watching for cards; quit from that icon."
    } else {
        "Siftshot's icon sits in the system tray, if your desktop has one. Closing the window leaves it running, watching for cards."
    }
}

/// Can this copy open at login? Only an installed one (never a test instance: it must not touch the OS).
fn autostart_possible() -> bool {
    update::installed() && std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_none() || test_autostart_file().is_some()
}

/// Under test the login item is a file beside the scratch settings, so the OS is never touched.
fn test_autostart_file() -> Option<PathBuf> {
    std::env::var_os("SIFTSHOT_TEST_INSTANCE").map(|_| Settings::path().with_file_name("test-autostart"))
}

fn autostart_enabled(app: &AppHandle) -> bool {
    match test_autostart_file() {
        Some(f) => f.exists(),
        None => crate::platform::login_item_enabled(app),
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) fn save_settings(app: AppHandle, mut settings: Settings) -> Res<()> {
    // The UI never edits the camera password; keep the one already made (the camera has it).
    if settings.tether.password.is_empty() {
        settings.tether.password = Settings::load().tether.password;
    }
    settings.save().map_err(err)?;
    crate::tether::apply_tether(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub(crate) fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    if let Some(f) = test_autostart_file() {
        if on { std::fs::write(&f, "on").map_err(err)? } else { let _ = std::fs::remove_file(&f); }
        return Ok(on);
    }
    crate::platform::set_login_item(&app, on) // stream MAC
}

// ---------- first run: adopting a folder, Lightroom's folders (stream ONBOARD, J1-02) ----------

/// What's in a folder someone picked as their library (photos, clips, years, layout, camera folders).
#[tauri::command]
#[specta::specta]
pub(crate) async fn inspect_library(path: String) -> Res<siftshot::adopt::Found> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        std::fs::read_dir(&p).map_err(|e| format!("Siftshot can't read {}. {e}", p.display()))?;
        Ok(siftshot::adopt::scan(&p))
    })
    .await
    .map_err(err)?
}

/// Lightroom Classic catalogs on this computer and the photo folders they point at.
#[tauri::command]
#[specta::specta]
pub(crate) async fn lightroom_libraries() -> Vec<siftshot::adopt::LightroomLibrary> {
    tauri::async_runtime::spawn_blocking(siftshot::adopt::lightroom_libraries).await.unwrap_or_default()
}

// ---------- moving to a new computer (J12-15) ----------

/// Settings to carry to another computer: everything but this computer's identity (its sync role and
/// pairings: the new computer pairs afresh instead of impersonating this one).
pub(crate) fn portable(mut s: Settings) -> Settings {
    s.sync = siftshot::config::SyncSettings::default();
    s.tether.segment = None;
    s.tether.segment_day = None;
    s
}

/// Settings brought from another computer, keeping this computer's own identity.
pub(crate) fn adopt_settings(theirs: Settings, here: &Settings) -> Settings {
    let mut s = theirs;
    s.sync = here.sync.clone();
    s
}

/// Save this computer's settings to a file (a save dialog asks where).
#[tauri::command]
#[specta::specta]
pub(crate) async fn export_settings(app: AppHandle) -> Res<Option<String>> {
    let Some(p) = app.dialog().file().set_title("Save Siftshot's settings").set_file_name("Siftshot settings.json").add_filter("Settings", &["json"]).blocking_save_file() else {
        return Ok(None);
    };
    leave_cards();
    let p = p.into_path().map_err(err)?;
    portable(Settings::load()).save_to(&p).map_err(err)?;
    Ok(Some(p.display().to_string()))
}

/// Use settings saved on another computer (an open dialog asks for the file). Returns them, saved.
#[tauri::command]
#[specta::specta]
pub(crate) async fn import_settings(app: AppHandle) -> Res<Option<Settings>> {
    let Some(p) = app.dialog().file().set_title("Use settings from another computer").add_filter("Settings", &["json"]).blocking_pick_file() else {
        return Ok(None);
    };
    leave_cards();
    let p = p.into_path().map_err(err)?;
    let text = std::fs::read_to_string(&p).map_err(|e| format!("Siftshot can't read {}. {e}", p.display()))?;
    let theirs: Settings = serde_json::from_str(&text).map_err(|e| format!("{} isn't a Siftshot settings file. ({e})", p.display()))?;
    let s = adopt_settings(theirs, &Settings::load());
    s.save().map_err(err)?;
    crate::tether::apply_tether(&app);
    Ok(Some(s))
}

#[cfg(test)]
mod onboard_tests {
    use super::*;

    /// J1-01: the default library is a Siftshot folder inside Pictures / Videos on every OS.
    #[test]
    fn the_default_library_is_its_own_folder() {
        let pics = PathBuf::from("C:/Users/ana/Pictures");
        assert_eq!(default_library(Some(pics.clone())), Some(pics.join("Siftshot")));
        if std::env::var_os("SIFTSHOT_DEFAULT_PHOTOS").is_none() && dirs::picture_dir().is_some() {
            let d = defaults();
            assert!(d.photos.dest.as_deref().is_some_and(|p| p.ends_with("Siftshot")), "{:?}", d.photos.dest);
        }
    }

    /// J12-15: what moves to a new computer keeps everything but this one's sync identity.
    #[test]
    fn moving_settings_leaves_the_identity_behind() {
        let mut old = Settings::default();
        old.photos.dest = Some("/Volumes/Photos".into());
        old.sync.role = siftshot::config::Role::Main;
        old.sync.peers.push(siftshot::config::Peer { id: "p".into(), name: "Laptop".into(), token: "secret".into(), addr: None });
        let carried = portable(old.clone());
        assert_eq!(carried.photos.dest, old.photos.dest);
        assert!(carried.sync.peers.is_empty() && carried.sync.role == siftshot::config::Role::Standalone);
        let mut here = Settings::default();
        here.sync.device_name = "New Mac".into();
        let used = adopt_settings(old, &here);
        assert_eq!(used.photos.dest.as_deref(), Some(Path::new("/Volumes/Photos")));
        assert_eq!(used.sync.device_name, "New Mac");
        assert!(used.sync.peers.is_empty());
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn pick_folder(app: AppHandle, title: String, start: Option<String>) -> Option<String> {
    let mut d = app.dialog().file().set_title(title);
    if let Some(s) = start.filter(|s| Path::new(s).exists()) {
        d = d.set_directory(s);
    }
    let r = d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string());
    leave_cards(); // the dialog may have changed our working directory
    r
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn free_space(path: String) -> Option<u64> {
    // A sleeping or network drive can take seconds to answer: never on the UI thread.
    tauri::async_runtime::spawn_blocking(move || Path::new(&path).ancestors().find(|p| p.exists()).and_then(fs4_free)).await.ok().flatten()
}

pub(crate) fn fs4_free(p: &Path) -> Option<u64> {
    // Re-use the core crate's dependency through the plan summary helper.
    siftshot::plan::free_space(p)
}

/// Show a local file or folder in Explorer / Finder.
#[tauri::command]
#[specta::specta]
pub(crate) async fn reveal(app: AppHandle, path: String) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path).filter(|p| p.exists()).ok_or("Not a local file or folder.")?;
        app.opener().reveal_item_in_dir(&p).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Open a local folder, photo or clip with its default app. Nothing else: the webview must never
/// be able to run a program (`open_path("…/x.exe")`) or open a document of some other kind.
#[tauri::command]
#[specta::specta]
pub(crate) async fn open_path(app: AppHandle, path: String) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path).ok_or("Not a local file or folder.")?;
        let media = matches!(siftshot::media::classify(&p), Some(Kind::Raw | Kind::Jpeg | Kind::Video | Kind::Rendered)) && p.is_file();
        if !(p.is_dir() || media) {
            return Err("Siftshot only opens folders, photos and clips.".to_string());
        }
        app.opener().open_path(p.display().to_string(), None::<&str>).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn exif(path: String) -> Option<siftshot::media::Meta> {
    tauri::async_runtime::spawn_blocking(move || local_path(&path).and_then(|p| siftshot::media::read_meta(&p))).await.ok().flatten()
}
