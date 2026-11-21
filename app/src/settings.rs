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

#[tauri::command]
pub(crate) fn app_info(app: AppHandle, state: State<AppState>) -> AppInfo {
    let first_run = !Settings::path().exists();
    AppInfo {
        settings: if first_run { defaults() } else { Settings::load() },
        first_run,
        defaults: defaults(),
        cards: state.cards.lock().unwrap_or_else(|p| p.into_inner()).iter().map(|c| card_info(c)).collect(),
        importing: state.progress.lock().unwrap_or_else(|p| p.into_inner()).is_some(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        settings_path: Settings::path().display().to_string(),
        version: env!("CARGO_PKG_VERSION").into(),
        needs_components: siftshot::video::ffmpeg().is_none() || !siftshot::ml::available(),
    }
}

#[tauri::command]
pub(crate) fn save_settings(settings: Settings) -> Res<()> {
    settings.save().map_err(err)
}

#[tauri::command]
pub(crate) fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    let al = app.autolaunch();
    if on { al.enable() } else { al.disable() }.map_err(err)?;
    al.is_enabled().map_err(err)
}

#[tauri::command]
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
pub(crate) async fn free_space(path: String) -> Option<u64> {
    // A sleeping or network drive can take seconds to answer: never on the UI thread.
    tauri::async_runtime::spawn_blocking(move || Path::new(&path).ancestors().find(|p| p.exists()).and_then(fs4_free)).await.ok().flatten()
}

pub(crate) fn fs4_free(p: &Path) -> Option<u64> {
    // Re-use the core crate's dependency through the plan summary helper.
    siftshot::plan::free_space(p)
}

#[tauri::command]
pub(crate) fn reveal(app: AppHandle, path: String) -> Res<()> {
    app.opener().reveal_item_in_dir(&path).map_err(err)
}

#[tauri::command]
pub(crate) fn open_path(app: AppHandle, path: String) -> Res<()> {
    app.opener().open_path(path, None::<&str>).map_err(err)
}

#[tauri::command]
pub(crate) async fn exif(path: String) -> Option<siftshot::media::Meta> {
    tauri::async_runtime::spawn_blocking(move || siftshot::media::read_meta(Path::new(&path))).await.ok().flatten()
}
