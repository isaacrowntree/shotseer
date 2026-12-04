//! Settings, the first-run defaults, and small file/OS helpers the UI calls.

use crate::prelude::*;
use siftshot::develop::export::Watermark;
use siftshot::develop::export::watermark::{self, SavedWatermark};

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! settings_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            settings::app_info,
            settings::first_close_answer,
            settings::inspect_library,
            settings::lightroom_libraries,
            settings::export_settings,
            settings::import_settings,
            settings::save_settings,
            settings::set_autostart,
            settings::pick_folder,
            settings::free_space,
            settings::reveal,
            settings::open_path,
            settings::exif,
            settings::watermark_preview,
            settings::watermark_save,
        ] $($rest)*)
    };
}
pub(crate) use settings_commands;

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

/// The photo or video library moved (another drive letter or mount point): point the settings at
/// it and say so. Only looks when a library folder is gone.
fn follow_moved_libraries(s: &mut Settings) -> Vec<String> {
    let gone = [&s.photos.dest, &s.videos.dest].iter().any(|d| d.as_ref().is_some_and(|d| !d.exists()));
    if !gone {
        return vec![];
    }
    let notes = siftshot::library::follow_moved(s, &siftshot::catalog::default_dir(), &siftshot::library::mounted_volumes());
    if !notes.is_empty()
        && let Err(e) = s.save()
    {
        tracing::warn!("siftshot: couldn't save the library's new place: {e:#}");
    }
    notes
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn app_info(app: AppHandle) -> Res<AppInfo> {
    // Reads settings, looks at the cards and for ffmpeg: disk work, never on the main thread.
    tauri::async_runtime::spawn_blocking(move || -> Res<AppInfo> {
        // UI test hook: while this file exists, starting fails (the "couldn't start" screen, J12-05).
        if std::env::var_os("SIFTSHOT_TEST_FAIL_BOOT").is_some_and(|f| Path::new(&f).exists()) {
            return Err(Problem::said("test: the settings folder can't be read (SIFTSHOT_TEST_FAIL_BOOT)"));
        }
        let state = app.state::<AppState>();
        let first_run = !Settings::path().exists();
        let needs_components = siftshot::video::ffmpeg().is_none() || !siftshot::ml::available();
        let cards: Vec<PathBuf> = state.cards.lock().unwrap_or_else(|p| p.into_inner()).clone();
        // A library folder that's gone: follow the library if it's now elsewhere (same id).
        let mut settings = if first_run { defaults() } else { Settings::load() };
        let notes = if first_run { vec![] } else { follow_moved_libraries(&mut settings) };
        Ok(AppInfo {
            settings,
            notes,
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
pub(crate) fn save_settings(app: AppHandle, mut settings: Settings) -> Res<Settings> {
    // An empty camera password keeps the one already made (the camera has it); a typed one replaces it.
    if settings.tether.password.is_empty() {
        settings.tether.password = Settings::load().tether.password;
    }
    // The phone library's switch and install id change only through its own commands (Settings ›
    // Phone, the tray, the CLI): a sheet opened before them never turns it back.
    settings.mobile = Settings::load().mobile;
    // A newly chosen watermark picture becomes Siftshot's own copy (the original may be deleted).
    settings.watermarks = std::mem::take(&mut settings.watermarks)
        .into_iter()
        .enumerate()
        .map(|(i, w)| keep_watermark(w).map_err(|e| Problem::said(format!("Watermark {}: {e}", i + 1))))
        .collect::<Res<_>>()?;
    settings.save().map_err(err)?;
    crate::thumbs::apply_settings(&settings);
    crate::tether::apply_tether(&app);
    crate::mobile::apply();
    crate::people::spawn_people(app); // stream PEOPLE: starts finding faces once switched on
    Ok(settings)
}

/// A watermark as it's saved: its picture copied into Siftshot's watermarks folder, checked.
fn keep_watermark(mut w: SavedWatermark) -> Res<SavedWatermark> {
    if w.text.as_deref().is_none_or(|t| t.trim().is_empty()) && !w.image.trim().is_empty() {
        let src = PathBuf::from(&w.image);
        let kept = watermark::store_picture(&src, &watermark::watermarks_dir()).map_err(err)?;
        if kept != src && w.name.trim().is_empty() {
            w.name = src.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
        w.image = kept.display().to_string();
    }
    w.checked().map_err(err)
}

/// Watermarks on a sample photo, all together, as a `data:` JPEG: Settings › Watermarks' live preview.
#[tauri::command]
#[specta::specta]
pub(crate) async fn watermark_preview(watermarks: Vec<Watermark>, width: u32) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        use base64::Engine as _;
        let jpg = watermark::sample(&watermarks, width).map_err(err)?;
        Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpg)))
    })
    .await
    .map_err(err)?
}

/// "Save as my watermark" (the Export sheet): add this one to your watermarks (on), its picture
/// copied; one of the same name is replaced. Returns every watermark as saved.
#[tauri::command]
#[specta::specta]
pub(crate) fn watermark_save(watermark: SavedWatermark) -> Res<Vec<SavedWatermark>> {
    let w = keep_watermark(watermark)?;
    let mut s = Settings::load();
    match s.watermarks.iter_mut().find(|o| o.name.eq_ignore_ascii_case(&w.name)) {
        Some(o) => *o = w,
        None => s.watermarks.push(w),
    }
    s.save().map_err(err)?;
    Ok(s.watermarks)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    if let Some(f) = test_autostart_file() {
        if on {
            std::fs::write(&f, "on").map_err(err)?
        } else {
            let _ = std::fs::remove_file(&f);
        }
        return Ok(on);
    }
    crate::platform::set_login_item(&app, on).map_err(Problem::said) // stream MAC
}

// ---------- the first close (stream ONBOARD, J1-07) ----------

/// Marks that the user has been told closing the window leaves Siftshot running (beside the settings,
/// so a test instance's scratch settings folder holds it too).
fn closed_once_file() -> PathBuf {
    Settings::path().with_file_name("closed-once")
}

/// Explain the close? Only after setup (a settings file) and never once answered.
fn explain_close(settings: &Path) -> bool {
    settings.exists() && !settings.with_file_name("closed-once").exists()
}

/// The window is closing: the first time ever, keep it open and say what closing does (the icon keeps
/// watching for cards; how to quit) instead of vanishing silently. True when the UI was asked.
pub(crate) fn first_close(app: &AppHandle) -> bool {
    if !explain_close(&Settings::path()) {
        return false;
    }
    FirstCloseEvent(tray_hint().into()).emit(app).is_ok()
}

/// The answer to the first close: hide the window (Siftshot keeps running) or quit. Not asked again.
#[tauri::command]
#[specta::specta]
pub(crate) fn first_close_answer(app: AppHandle, quit: bool) {
    let _ = std::fs::write(closed_once_file(), chrono::Local::now().to_rfc3339());
    if quit {
        app.exit(0); // an import still running finishes its file first (on_exit_requested)
    } else if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
        crate::platform::window_hidden(&app);
    }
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
    let Some(p) = app
        .dialog()
        .file()
        .set_title("Save Siftshot's settings")
        .set_file_name("Siftshot settings.json")
        .add_filter("Settings", &["json"])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    leave_cards();
    let p = p.into_path().map_err(err)?;
    portable(Settings::load()).save_to(&p).map_err(err)?;
    Ok(Some(p.display().to_string()))
}

/// Use settings saved on another computer (an open dialog asks for the file). Returns them for the
/// first-run steps to show; they're saved when the user finishes there.
#[tauri::command]
#[specta::specta]
pub(crate) async fn import_settings(app: AppHandle) -> Res<Option<Settings>> {
    let Some(p) =
        app.dialog().file().set_title("Use settings from another computer").add_filter("Settings", &["json"]).blocking_pick_file()
    else {
        return Ok(None);
    };
    leave_cards();
    let p = p.into_path().map_err(err)?;
    let text = std::fs::read_to_string(&p).map_err(|e| format!("Siftshot can't read {}. {e}", p.display()))?;
    let theirs: Settings = serde_json::from_str(&text).map_err(|e| format!("{} isn't a Siftshot settings file. ({e})", p.display()))?;
    Ok(Some(adopt_settings(theirs, &Settings::load())))
}

#[cfg(test)]
mod onboard_tests {
    use super::*;

    /// J1-07: the first close (after setup) explains that Siftshot keeps running; once answered, never again.
    #[test]
    fn the_first_close_is_explained_once() {
        let d = tempfile::tempdir().unwrap();
        let settings = d.path().join("settings.json");
        assert!(!explain_close(&settings), "during first-run setup the window just closes");
        std::fs::write(&settings, "{}").unwrap();
        assert!(explain_close(&settings));
        std::fs::write(d.path().join("closed-once"), "").unwrap();
        assert!(!explain_close(&settings), "answered once: not asked again");
    }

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
            return Err("Siftshot only opens folders, photos and clips.".into());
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
