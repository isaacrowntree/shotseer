//! Settings, the first-run defaults, and small file/OS helpers the UI calls.

use crate::prelude::*;

// ---------- commands: app / settings ----------

pub(crate) fn defaults() -> Settings {
    let mut s = Settings::default();
    // SIFTSHOT_DEFAULT_PHOTOS / _VIDEOS override the first-run defaults (used by the UI tests).
    // macOS keeps the Photos library inside ~/Pictures: give siftshot its own folders there.
    let sub = |d: Option<PathBuf>| if cfg!(target_os = "macos") { d.map(|d| d.join("Siftshot")) } else { d };
    s.photos.dest = std::env::var_os("SIFTSHOT_DEFAULT_PHOTOS").map(PathBuf::from).or_else(|| sub(dirs::picture_dir()));
    s.videos.dest = std::env::var_os("SIFTSHOT_DEFAULT_VIDEOS").map(PathBuf::from).or_else(|| sub(dirs::video_dir()));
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
        eprintln!("siftshot: couldn't save the library's new place: {e:#}");
    }
    notes
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn app_info(app: AppHandle) -> Res<AppInfo> {
    // Reads settings, looks at the cards and for ffmpeg: disk work, never on the main thread.
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let first_run = !Settings::path().exists();
        let cards: Vec<PathBuf> = state.cards.lock().unwrap_or_else(|p| p.into_inner()).clone();
        // A library folder that's gone: follow the library if it's now elsewhere (same id).
        let mut settings = if first_run { defaults() } else { Settings::load() };
        let notes = if first_run { vec![] } else { follow_moved_libraries(&mut settings) };
        AppInfo {
            settings,
            notes,
            first_run,
            defaults: defaults(),
            cards: cards.iter().map(|c| card_info(c)).collect(),
            importing: state.progress.lock().unwrap_or_else(|p| p.into_inner()).is_some(),
            // stream MAC: Login Items (SMAppService) on macOS, the Run key elsewhere.
            autostart: crate::platform::login_item_enabled(&app),
            autostart_note: crate::platform::login_item_status_note(&app),
            settings_path: Settings::path().display().to_string(),
            version: env!("CARGO_PKG_VERSION").into(),
            needs_components: siftshot::video::ffmpeg().is_none() || !siftshot::ml::available(),
        }
    })
    .await
    .map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn save_settings(app: AppHandle, mut settings: Settings) -> Res<()> {
    // The UI never edits the camera password; keep the one already made (the camera has it).
    if settings.tether.password.is_empty() {
        settings.tether.password = Settings::load().tether.password;
    }
    settings.save().map_err(err)?;
    crate::thumbs::apply_settings(&settings);
    crate::tether::apply_tether(&app);
    crate::people::spawn_people(app); // stream PEOPLE: starts finding faces once switched on
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub(crate) fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    crate::platform::set_login_item(&app, on) // stream MAC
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
