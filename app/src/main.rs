// Siftshot desktop app: tray + one window (import view, library browser, settings).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod thumbs;
mod update;

use serde::Serialize;
use siftshot::card;
use siftshot::config::Settings;
use siftshot::media::{Item, Kind};
use siftshot::plan::{self, Mode, Plan, PlanOptions, Progress, Skip, Stream};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::Menu;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

#[derive(Default)]
struct AppState {
    cards: Mutex<Vec<PathBuf>>,
    scans: Mutex<HashMap<PathBuf, Vec<Item>>>,
    progress: Mutex<Option<Arc<Progress>>>,
    merge_plan: Mutex<Option<(siftshot::merge::MergePlan, siftshot::merge::MergeOptions, Option<PathBuf>)>>,
    /// A file/folder asked to be opened (Explorer menu, siftshot:// link) before the UI was ready.
    pending_open: Mutex<Option<String>>,
    cull_cache: Mutex<Option<siftshot::cull::Cache>>,
    /// Main library: the pairing code window and the Bonjour advertisement (kept alive while main).
    pair: Arc<Mutex<siftshot::sync::PairWindow>>,
    mdns: Mutex<Option<mdns_sd_handle::Handle>>,
    /// Travel machine: the last sync's report (what the main library verifiably has).
    last_sync: Mutex<Option<siftshot::sync::Report>>,
    sync_cancel: Arc<std::sync::atomic::AtomicBool>,
}

/// Holds the Bonjour advertisement; dropping it stops advertising.
mod mdns_sd_handle {
    pub struct Handle(pub mdns_sd::ServiceDaemon);
    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = self.0.shutdown();
        }
    }
}

// ---------- open from Explorer / siftshot:// links ----------

/// `D:\x\DSC1.ARW`, `"D:\x"`, or `siftshot://open?path=D%3A%5Cx%5CDSC1.ARW` → a path that exists.
fn resolve_open(arg: &str) -> Option<PathBuf> {
    let arg = arg.trim().trim_matches('"');
    if let Some(rest) = arg.strip_prefix("siftshot:") {
        let rest = rest.trim_start_matches('/');
        let raw = rest
            .split_once('?')
            .and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix("path=")))
            .unwrap_or_else(|| rest.strip_prefix("open/").unwrap_or(rest));
        let p = PathBuf::from(percent_encoding::percent_decode_str(&raw.replace('+', " ")).decode_utf8_lossy().into_owned());
        return p.exists().then_some(p);
    }
    let p = PathBuf::from(arg);
    (!arg.starts_with('-') && p.exists()).then_some(p)
}

fn request_open(app: &AppHandle, p: PathBuf) {
    let s = p.display().to_string();
    *app.state::<AppState>().pending_open.lock().unwrap() = Some(s.clone());
    show_main(app);
    let _ = app.emit("open-path", s);
}

#[tauri::command]
fn take_pending_open(state: State<AppState>) -> Option<String> {
    state.pending_open.lock().unwrap().take()
}

/// Per-user Explorer entries: "Open in Siftshot" on photos/clips, "Open folder in Siftshot" on folders.
#[cfg(windows)]
fn register_explorer_menu() {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let add = |base: &str, label: &str, arg: &str| {
        if let Ok((k, _)) = hkcu.create_subkey(format!(r"Software\Classes\{base}\shell\Siftshot")) {
            let _ = k.set_value("", &label.to_string());
            let _ = k.set_value("Icon", &format!("\"{exe}\",0"));
            if let Ok((cmd, _)) = k.create_subkey("command") {
                let _ = cmd.set_value("", &format!("\"{exe}\" \"{arg}\""));
            }
        }
    };
    // Right-click "Open in Siftshot" on photos and clips…
    for ext in [".arw", ".dng", ".jpg", ".jpeg", ".hif", ".heic", ".mp4", ".cr3", ".nef", ".raf"] {
        add(&format!(r"SystemFileAssociations\{ext}"), "Open in Siftshot", "%1");
    }
    // …but only offer to be the "Open with" app for camera originals (JPEGs stay with your viewer).
    let exts = [".arw", ".dng", ".hif", ".cr3", ".nef", ".raf"];
    add("Directory", "Open folder in Siftshot", "%V");
    add(r"Directory\Background", "Open folder in Siftshot", "%V");

    // Be a proper "Open with" app, so Windows lists Siftshot under Open with and Settings › Default apps.
    // (Windows lets only the user make an app the default; this just makes Siftshot a choice.)
    let set = |path: &str, name: &str, val: &str| {
        if let Ok((k, _)) = hkcu.create_subkey(path) {
            let _ = k.set_value(name, &val.to_string());
        }
    };
    let prog = r"Software\Classes\Siftshot.Photo";
    set(prog, "", "Siftshot photo");
    set(prog, "FriendlyTypeName", "Photo (Siftshot)");
    set(&format!(r"{prog}\DefaultIcon"), "", &format!("\"{exe}\",0"));
    set(&format!(r"{prog}\shell\open"), "FriendlyAppName", "Siftshot");
    set(&format!(r"{prog}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""));
    let app_key = r"Software\Classes\Applications\Siftshot.exe";
    set(app_key, "FriendlyAppName", "Siftshot");
    set(&format!(r"{app_key}\shell\open\command"), "", &format!("\"{exe}\" \"%1\""));
    let caps = r"Software\Siftshot\Capabilities";
    set(caps, "ApplicationName", "Siftshot");
    set(caps, "ApplicationDescription", "Import camera cards and browse your photo library");
    for ext in exts {
        set(&format!(r"Software\Classes\{ext}\OpenWithProgids"), "Siftshot.Photo", "");
        set(&format!(r"{app_key}\SupportedTypes"), ext, "");
        set(&format!(r"{caps}\FileAssociations"), ext, "Siftshot.Photo");
    }
    // Older builds offered Siftshot for JPEG/HEIC/MP4: withdraw that.
    for ext in [".jpg", ".jpeg", ".heic", ".mp4"] {
        if let Ok(k) = hkcu.open_subkey_with_flags(format!(r"Software\Classes\{ext}\OpenWithProgids"), winreg::enums::KEY_SET_VALUE) {
            let _ = k.delete_value("Siftshot.Photo");
        }
        for sub in [format!(r"{app_key}\SupportedTypes"), format!(r"{caps}\FileAssociations")] {
            if let Ok(k) = hkcu.open_subkey_with_flags(sub, winreg::enums::KEY_SET_VALUE) {
                let _ = k.delete_value(ext);
            }
        }
    }
    set(r"Software\RegisteredApplications", "Siftshot", caps);
    // Tell Explorer the associations changed.
    unsafe {
        use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
}

/// Undo [`register_explorer_menu`] (the uninstaller calls this).
#[cfg(windows)]
fn unregister_explorer_menu() {
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
    };
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for ext in [".arw", ".dng", ".jpg", ".jpeg", ".hif", ".heic", ".mp4", ".cr3", ".nef", ".raf"] {
        let _ = hkcu.delete_subkey_all(format!(r"Software\Classes\SystemFileAssociations\{ext}\shell\Siftshot"));
        if let Ok(k) = hkcu.open_subkey_with_flags(format!(r"Software\Classes\{ext}\OpenWithProgids"), KEY_SET_VALUE) {
            let _ = k.delete_value("Siftshot.Photo");
        }
    }
    for k in [
        r"Software\Classes\Directory\shell\Siftshot",
        r"Software\Classes\Directory\Background\shell\Siftshot",
        r"Software\Classes\Siftshot.Photo",
        r"Software\Classes\Applications\Siftshot.exe",
        r"Software\Siftshot",
    ] {
        let _ = hkcu.delete_subkey_all(k);
    }
    if let Ok(k) = hkcu.open_subkey_with_flags(r"Software\RegisteredApplications", KEY_SET_VALUE) {
        let _ = k.delete_value("Siftshot");
    }
}
#[cfg(not(windows))]
fn unregister_explorer_menu() {}

type Res<T> = Result<T, String>;
fn err<E: std::fmt::Display>(e: E) -> String {
    format!("{e:#}")
}

// ---------- DTOs ----------

#[derive(Serialize, Clone)]
struct CardInfo {
    root: String,
    label: String,
}

/// Several cards imported together travel as one "root": their paths joined with '|'
/// (a character no Windows or macOS path can contain).
const MULTI: char = '|';

fn roots_of(root: &Path) -> Vec<PathBuf> {
    root.to_string_lossy().split(MULTI).filter(|s| !s.is_empty()).map(PathBuf::from).collect()
}

fn card_info(p: &Path) -> CardInfo {
    let s = p.display().to_string();
    let drive = |r: &Path| r.display().to_string().trim_end_matches(['\\', '/']).to_string();
    let roots = roots_of(p);
    let label = if roots.len() > 1 {
        format!(
            "{} cards: {}",
            roots.len(),
            roots.iter().map(|r| format!("{} {}", card::card_brand(r), drive(r))).collect::<Vec<_>>().join(" + ")
        )
    } else {
        format!("{} card {}", card::card_brand(p), drive(p))
    };
    CardInfo { label, root: s }
}

/// Every file on every card in `root`, using (and filling) the scan cache.
fn scan_roots(state: &AppState, root: &Path, rescan: bool) -> Vec<Item> {
    let mut all = Vec::new();
    for r in roots_of(root) {
        let cached = (!rescan).then(|| state.scans.lock().unwrap().get(&r).cloned()).flatten();
        let items = cached.unwrap_or_else(|| {
            let i = card::scan(&r);
            state.scans.lock().unwrap().insert(r.clone(), i.clone());
            i
        });
        all.extend(items);
    }
    all
}

#[derive(Serialize)]
struct AppInfo {
    settings: Settings,
    first_run: bool,
    defaults: Settings,
    cards: Vec<CardInfo>,
    importing: bool,
    autostart: bool,
    settings_path: String,
    version: &'static str,
    /// ffmpeg or the AI runtime/model isn't installed yet: offer the components setup.
    needs_components: bool,
}

#[derive(Serialize, Clone)]
struct FileDto {
    path: String,
    name: String,
    kind: &'static str,
    size: u64,
}

#[derive(Serialize, Clone)]
struct Shot {
    id: String,
    name: String,
    taken: String,
    /// "raw" | "raw+jpeg" | "jpeg" | "video"
    kind: String,
    stream: &'static str,
    files: Vec<FileDto>,
    /// File to make the thumbnail from (RAW > JPEG > video).
    thumb: String,
    /// File to view full size (JPEG twin if present, else the RAW / video).
    view: String,
    size: u64,
    /// Display aspect ratio guess (refined by the UI once the preview loads).
    aspect: f32,
    /// Import view: "new" | "imported" | "duplicate" | "off"
    status: String,
    /// Import view: where it will land, relative to its library.
    target: Option<String>,
    /// Import view: files / bytes this shot adds (respects RAW-only, sidecars, dedupe).
    new_files: usize,
    new_bytes: u64,
}

#[derive(Serialize)]
struct DayGroup {
    /// YYYY-MM-DD (after the day-start rollover)
    day: String,
    label: String,
    shots: Vec<Shot>,
    /// Photo folder this day lands in (relative), and whether it already exists.
    folder: Option<String>,
    folder_exists: bool,
    /// Video folder this day lands in (relative to the video library), if the day has new clips.
    video_folder: Option<String>,
    video_folder_exists: bool,
}

#[derive(Serialize)]
struct StreamDto {
    found: usize,
    new_files: usize,
    new_bytes: u64,
    skipped: usize,
    dest: Option<String>,
    free_bytes: Option<u64>,
    backup: Option<String>,
    backup_free_bytes: Option<u64>,
    fits: bool,
    days: Vec<String>,
}

#[derive(Serialize)]
struct ImportPreview {
    card: CardInfo,
    days: Vec<DayGroup>,
    photos: StreamDto,
    videos: StreamDto,
    new_shots: usize,
    total_shots: usize,
}

fn kind_str(k: Kind) -> &'static str {
    match k {
        Kind::Raw => "raw",
        Kind::Jpeg => "jpeg",
        Kind::Video => "video",
        Kind::Sidecar => "xml",
        Kind::Xmp => "xmp",
        Kind::Rendered => "image",
    }
}

/// Fold files into shots (RAW + JPEG twins, clip + XML).
fn shots_from(items: &[Item]) -> Vec<(String, Vec<&Item>)> {
    let mut groups: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
    for i in items {
        groups.entry(i.group.clone()).or_default().push(i);
    }
    let mut v: Vec<_> = groups.into_iter().collect();
    v.sort_by(|a, b| a.1[0].taken.cmp(&b.1[0].taken).then(a.0.cmp(&b.0)));
    v
}

fn make_shot(id: &str, files: &[&Item]) -> Shot {
    let has = |k: Kind| files.iter().find(|f| f.kind == k);
    let raw = has(Kind::Raw);
    let jpg = has(Kind::Jpeg);
    let vid = has(Kind::Video);
    let primary = raw.or(vid).or(jpg).copied().unwrap_or(files[0]);
    let kind = match (raw, jpg, vid) {
        (_, _, Some(_)) => "video",
        (Some(_), Some(_), _) => "raw+jpeg",
        (Some(_), None, _) => "raw",
        _ => "jpeg",
    };
    let view = if vid.is_some() { primary } else { jpg.or(raw).copied().unwrap_or(primary) };
    Shot {
        id: id.to_string(),
        name: Path::new(&primary.name).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        taken: primary.taken.format("%Y-%m-%dT%H:%M:%S").to_string(),
        kind: kind.into(),
        stream: if vid.is_some() { "videos" } else { "photos" },
        files: files
            .iter()
            .map(|f| FileDto { path: f.path.display().to_string(), name: f.name.clone(), kind: kind_str(f.kind), size: f.size })
            .collect(),
        thumb: primary.path.display().to_string(),
        view: view.path.display().to_string(),
        size: files.iter().map(|f| f.size).sum(),
        aspect: if vid.is_some() {
            16.0 / 9.0
        } else if (5..=8).contains(&primary.orientation) {
            2.0 / 3.0
        } else {
            3.0 / 2.0
        },
        status: String::new(),
        target: None,
        new_files: 0,
        new_bytes: 0,
    }
}

fn day_label(day: chrono::NaiveDate) -> String {
    day.format("%a %-d %b %Y").to_string()
}

// ---------- commands: app / settings ----------

fn defaults() -> Settings {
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
fn app_info(app: AppHandle, state: State<AppState>) -> AppInfo {
    let first_run = !Settings::path().exists();
    AppInfo {
        settings: if first_run { defaults() } else { Settings::load() },
        first_run,
        defaults: defaults(),
        cards: state.cards.lock().unwrap().iter().map(|c| card_info(c)).collect(),
        importing: state.progress.lock().unwrap().is_some(),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        settings_path: Settings::path().display().to_string(),
        version: env!("CARGO_PKG_VERSION"),
        needs_components: siftshot::video::ffmpeg().is_none() || !siftshot::ml::available(),
    }
}

#[tauri::command]
fn save_settings(settings: Settings) -> Res<()> {
    settings.save().map_err(err)
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) -> Res<bool> {
    let al = app.autolaunch();
    if on { al.enable() } else { al.disable() }.map_err(err)?;
    al.is_enabled().map_err(err)
}

#[tauri::command]
async fn pick_folder(app: AppHandle, title: String, start: Option<String>) -> Option<String> {
    let mut d = app.dialog().file().set_title(title);
    if let Some(s) = start.filter(|s| Path::new(s).exists()) {
        d = d.set_directory(s);
    }
    let r = d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string());
    leave_cards(); // the dialog may have changed our working directory
    r
}

#[tauri::command]
fn free_space(path: String) -> Option<u64> {
    Path::new(&path).ancestors().find(|p| p.exists()).and_then(fs4_free)
}

fn fs4_free(p: &Path) -> Option<u64> {
    // Re-use the core crate's dependency through the plan summary helper.
    siftshot::plan::free_space(p)
}

#[tauri::command]
fn reveal(app: AppHandle, path: String) -> Res<()> {
    app.opener().reveal_item_in_dir(&path).map_err(err)
}

#[tauri::command]
fn open_path(app: AppHandle, path: String) -> Res<()> {
    app.opener().open_path(path, None::<&str>).map_err(err)
}

#[tauri::command]
fn exif(path: String) -> Option<siftshot::media::Meta> {
    siftshot::media::read_meta(Path::new(&path))
}

// ---------- commands: import ----------

#[tauri::command]
async fn preview_import(app: AppHandle, root: String, settings: Settings, rescan: bool) -> Res<ImportPreview> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let root = PathBuf::from(root);
        let items = scan_roots(&state, &root, rescan);
        let opts = PlanOptions::from_settings(&settings);
        let first = roots_of(&root).into_iter().next().unwrap_or(root.clone());
        let plan = plan::build_from_items(&first, items.clone(), &opts).map_err(err)?;
        Ok(preview_from(&root, &items, &plan, &settings))
    })
    .await
    .map_err(err)?
}

fn preview_from(root: &Path, items: &[Item], plan: &Plan, settings: &Settings) -> ImportPreview {
    let mut status: HashMap<&Path, (String, Option<String>)> = HashMap::new();
    let mut folder_exists: HashMap<String, bool> = HashMap::new();
    let roots: HashMap<Stream, PathBuf> = [(Stream::Photos, settings.photos.dest.clone()), (Stream::Videos, settings.videos.dest.clone())]
        .into_iter()
        .filter_map(|(s, d)| d.map(|d| (s, d)))
        .collect();
    for c in &plan.copies {
        let rel = c
            .target
            .parent()
            .and_then(|p| roots.get(&c.stream).and_then(|r| p.strip_prefix(r).ok()))
            .map(|p| p.to_string_lossy().replace('\\', "/"));
        if let Some(r) = &rel {
            folder_exists.entry(r.clone()).or_insert_with(|| c.target.parent().is_some_and(Path::is_dir));
        }
        status.insert(c.item.path.as_path(), ("new".into(), rel));
    }
    for (i, s) in &plan.skipped {
        let st = match s {
            Skip::AlreadyImported => "imported",
            Skip::Duplicate(_) => "duplicate",
            Skip::CompanionOff => "companion",
            Skip::StreamOff | Skip::NotSelected => "off",
        };
        status.insert(i.path.as_path(), (st.into(), None));
    }
    let mut days: BTreeMap<chrono::NaiveDate, Vec<Shot>> = BTreeMap::new();
    let mut new_shots = 0;
    let shots = shots_from(items);
    let total = shots.len();
    for (id, files) in &shots {
        let mut shot = make_shot(id, files);
        // A shot is "new" if any of its files will be copied; otherwise the primary file's reason.
        let mut st = "off".to_string();
        let mut target = None;
        for f in files {
            if let Some((s, _)) = status.get(f.path.as_path())
                && s == "new"
            {
                shot.new_files += 1;
                shot.new_bytes += f.size;
            }
        }
        for f in files {
            if let Some((s, t)) = status.get(f.path.as_path()) {
                if s == "new" {
                    st = "new".into();
                    target = t.clone();
                    break;
                }
                if (st == "off" || s == "imported" || s == "duplicate") && s != "companion" {
                    st = s.clone();
                }
            }
        }
        if st == "new" {
            new_shots += 1;
        }
        shot.status = st;
        shot.target = target;
        let day = (files[0].taken - chrono::Duration::hours(settings.day_starts_at_hour as i64)).date();
        days.entry(day).or_default().push(shot);
    }
    let stream = |s: Stream| {
        let sum = plan.summary.get(&s).cloned().unwrap_or_default();
        StreamDto {
            found: sum.found,
            new_files: sum.new_files,
            new_bytes: sum.new_bytes,
            skipped: sum.skipped,
            dest: sum.dest.as_ref().map(|d| d.display().to_string()),
            free_bytes: sum.free_bytes,
            backup: sum.backup.as_ref().map(|d| d.display().to_string()),
            backup_free_bytes: sum.backup_free_bytes,
            fits: sum.fits(),
            days: sum.days.clone(),
        }
    };
    ImportPreview {
        card: card_info(root),
        days: days
            .into_iter()
            .map(|(d, shots)| {
                let folder = shots.iter().find(|s| s.stream == "photos").and_then(|s| s.target.clone());
                let video_folder = shots.iter().find(|s| s.stream == "videos").and_then(|s| s.target.clone());
                let exists = |f: &Option<String>| f.as_ref().and_then(|f| folder_exists.get(f)).copied().unwrap_or(false);
                let (fe, vfe) = (exists(&folder), exists(&video_folder));
                DayGroup {
                    day: d.format("%Y-%m-%d").to_string(),
                    label: day_label(d),
                    shots,
                    folder,
                    folder_exists: fe,
                    video_folder,
                    video_folder_exists: vfe,
                }
            })
            .collect(),
        photos: stream(Stream::Photos),
        videos: stream(Stream::Videos),
        new_shots,
        total_shots: total,
    }
}

#[derive(Serialize, Clone)]
struct ProgressDto {
    files_done: u64,
    files_total: u64,
    bytes_done: u64,
    bytes_total: u64,
    current: String,
}

#[derive(Serialize, Clone)]
struct DoneDto {
    root: String,
    copied: usize,
    bytes: u64,
    verified: usize,
    backed_up: usize,
    ejected: bool,
    /// Set when an eject was asked for but Windows refused it.
    eject_note: Option<String>,
    cancelled: bool,
    errors: Vec<(String, String)>,
    folders: Vec<String>,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // mirrors the frontend's startImport() call
fn start_import(
    app: AppHandle,
    state: State<AppState>,
    root: String,
    settings: Settings,
    remember: bool,
    selection: Option<Vec<String>>,
    day_names: HashMap<String, String>,
    video_names: Option<HashMap<String, String>>,
) -> Res<()> {
    if state.progress.lock().unwrap().is_some() {
        return Err("An import is already running.".into());
    }
    if remember {
        settings.save().map_err(err)?;
    }
    let root = PathBuf::from(root);
    let items = scan_roots(&state, &root, false);
    let first = roots_of(&root).into_iter().next().unwrap_or(root.clone());
    let mut opts = PlanOptions::from_settings(&settings);
    opts.mode = Mode::Copy;
    opts.only_groups = selection.map(|v| v.into_iter().collect());
    opts.day_names = day_names;
    opts.video_names = video_names.unwrap_or_default();
    let eject_after = settings.eject;
    let progress = Arc::new(Progress::default());
    *state.progress.lock().unwrap() = Some(progress.clone());
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = plan::build_from_items(&first, items, &opts);
        let plan = match result {
            Ok(p) => p,
            Err(e) => {
                *app2.state::<AppState>().progress.lock().unwrap() = None;
                let _ = app2.emit(
                    "import-done",
                    DoneDto {
                        root: root.display().to_string(),
                        copied: 0,
                        bytes: 0,
                        verified: 0,
                        backed_up: 0,
                        ejected: false,
                        eject_note: None,
                        cancelled: false,
                        errors: vec![(root.display().to_string(), err(e))],
                        folders: vec![],
                    },
                );
                return;
            }
        };
        let mut folders: Vec<String> = plan.copies.iter().filter_map(|c| c.target.parent().map(|p| p.display().to_string())).collect();
        folders.dedup();
        // Progress ticker.
        let ticker = {
            let (app, p) = (app2.clone(), progress.clone());
            std::thread::spawn(move || {
                while Arc::strong_count(&p) > 2 {
                    let _ = app.emit(
                        "import-progress",
                        ProgressDto {
                            files_done: p.files_done.load(Ordering::Relaxed),
                            files_total: p.files_total.load(Ordering::Relaxed),
                            bytes_done: p.bytes_done.load(Ordering::Relaxed),
                            bytes_total: p.bytes_total.load(Ordering::Relaxed),
                            current: p.current.lock().unwrap().clone(),
                        },
                    );
                    std::thread::sleep(Duration::from_millis(250));
                }
            })
        };
        let out = plan::execute(plan, &progress);
        *app2.state::<AppState>().progress.lock().unwrap() = None;
        drop(progress);
        let _ = ticker.join();
        if out.copied > 0 {
            spawn_indexer(app2.clone());
        }
        // Eject only after a clean, complete import.
        let try_eject = eject_after && !out.cancelled && out.errors.is_empty();
        // Every card in the batch (several cards in one reader eject together anyway).
        // Try every card, even after one fails (each needs its own attempt).
        let ejected = try_eject && roots_of(&root).iter().map(|r| eject(r)).collect::<Vec<bool>>().into_iter().all(|ok| ok);
        let eject_note = (try_eject && !ejected).then(|| {
            "Windows wouldn't eject a card because another program still has it open. \
             Everything copied and verified, and siftshot only reads cards, so it's safe to pull out."
                .to_string()
        });
        let _ = app2.emit(
            "import-done",
            DoneDto {
                root: root.display().to_string(),
                copied: out.copied,
                bytes: out.bytes,
                verified: out.verified,
                backed_up: out.backed_up,
                ejected,
                eject_note,
                cancelled: out.cancelled,
                errors: out.errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect(),
                folders,
            },
        );
    });
    Ok(())
}

/// Safely eject a card. Returns true once the volume is gone.
///
/// Windows: card readers that report as removable get the shell's Eject verb; readers that
/// report as fixed disks (e.g. ProGrade CFexpress/SD) have no Eject verb, so we ask Plug and
/// Play to eject the reader's USB device instead, as "Safely Remove Hardware" does.
static EJECTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Keep the process's working directory off removable cards: Windows refuses to eject a
/// volume that a process is "standing in" (file dialogs and Explorer launches can put us there).
fn leave_cards() {
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let _ = std::env::set_current_dir(d);
    }
}

fn eject(root: &Path) -> bool {
    EJECTING.store(true, Ordering::SeqCst);
    leave_cards();
    let ok = eject_inner(root);
    EJECTING.store(false, Ordering::SeqCst);
    ok
}

fn eject_inner(root: &Path) -> bool {
    let r = root.display().to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let letter = r.chars().next().unwrap_or('?');
        let script = format!(
            r#"
$L='{letter}'
try {{ (New-Object -ComObject Shell.Application).Namespace(17).ParseName("$L`:").InvokeVerb('Eject') }} catch {{}}
Start-Sleep -Milliseconds 2500
if (-not (Test-Path "$L`:\")) {{ 'ejected'; exit }}
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class Cfg {{
  [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)] public static extern int CM_Locate_DevNodeW(out int d, string id, int f);
  [DllImport("cfgmgr32.dll")] public static extern int CM_Get_Parent(out int p, int d, int f);
  [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)] public static extern int CM_Get_Device_IDW(int d, StringBuilder b, int l, int f);
  [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)] public static extern int CM_Request_Device_EjectW(int d, out int v, StringBuilder n, int l, int f);
}}
"@
$disk = (Get-Partition -DriveLetter $L).DiskNumber
$pnp = (Get-CimInstance Win32_DiskDrive | Where-Object {{ $_.Index -eq $disk }}).PNPDeviceID
$cur = 0; [void][Cfg]::CM_Locate_DevNodeW([ref]$cur, $pnp, 0)
for ($i = 0; $i -lt 4; $i++) {{
  $sb = New-Object System.Text.StringBuilder 512; [void][Cfg]::CM_Get_Device_IDW($cur, $sb, 512, 0)
  if ($sb.ToString() -like 'USB\*') {{ $v = 0; $n = New-Object System.Text.StringBuilder 512; [void][Cfg]::CM_Request_Device_EjectW($cur, [ref]$v, $n, 512, 0); break }}
  $p = 0; if ([Cfg]::CM_Get_Parent([ref]$p, $cur, 0) -ne 0) {{ break }}; $cur = $p
}}
Start-Sleep -Milliseconds 2500
if (Test-Path "$L`:\") {{ 'busy' }} else {{ 'ejected' }}
"#
        );
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("ejected"))
    }
    #[cfg(target_os = "macos")]
    return std::process::Command::new("diskutil").args(["eject", &r]).status().is_ok_and(|s| s.success());
    #[cfg(all(unix, not(target_os = "macos")))]
    return std::process::Command::new("gio").args(["mount", "-e", &r]).status().is_ok_and(|s| s.success());
}

#[tauri::command]
fn cancel_import(state: State<AppState>) {
    if let Some(p) = state.progress.lock().unwrap().as_ref() {
        p.cancel.store(true, Ordering::Relaxed);
    }
}

// ---------- commands: library ----------

#[derive(Serialize)]
struct LibDay {
    /// Folder name, e.g. "2026-11-08 Fiesta del Sol"
    name: String,
    /// Path relative to the library root.
    rel: String,
    path: String,
    year: String,
    shots: usize,
    cover: Option<String>,
}

#[tauri::command]
async fn library_days(root: String) -> Res<Vec<LibDay>> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = PathBuf::from(root);
        if !root.is_dir() {
            return Ok(vec![]);
        }
        let mut out = vec![];
        let walker = walkdir::WalkDir::new(&root).min_depth(1).max_depth(3).into_iter().filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            !n.starts_with('.') && !siftshot::library::skip_dir(e)
        });
        for e in walker.flatten().filter(|e| e.file_type().is_dir()) {
            let Ok(rd) = std::fs::read_dir(e.path()) else { continue };
            let mut stems = std::collections::BTreeSet::new();
            let mut best: Vec<(u8, PathBuf)> = vec![];
            for f in rd.flatten() {
                let p = f.path();
                let Some(k) = siftshot::media::classify(&p) else { continue };
                if matches!(k, Kind::Sidecar | Kind::Xmp) {
                    continue;
                }
                stems.insert(p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase());
                let rank = match k {
                    Kind::Jpeg => 3,
                    Kind::Raw => 2,
                    _ => 1,
                };
                best.push((rank, p));
            }
            if stems.is_empty() {
                continue;
            }
            // Cover: the middle shot of the day (first frames are often tests or black fade-ins).
            let top = best.iter().map(|(r, _)| *r).max().unwrap_or(0);
            let mut pool: Vec<PathBuf> = best.into_iter().filter(|(r, _)| *r == top).map(|(_, p)| p).collect();
            pool.sort();
            let cover = pool.get(pool.len() / 2).cloned();
            let rel = e.path().strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let year =
                rel.split('/').next().filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit())).unwrap_or("Other").to_string();
            out.push(LibDay {
                name: e.file_name().to_string_lossy().into_owned(),
                rel,
                path: e.path().display().to_string(),
                year,
                shots: stems.len(),
                cover: cover.map(|p| p.display().to_string()),
            });
        }
        out.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(out)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn library_day(path: String) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || {
        let items = card::scan_with(Path::new(&path), false);
        Ok(shots_from(&items).iter().map(|(id, files)| make_shot(id, files)).collect())
    })
    .await
    .map_err(err)?
}

// ---------- commands: tidy up old imports ----------

#[derive(Serialize)]
struct OldImports {
    library: Option<String>,
    exports: Option<String>,
    dumps: Vec<String>,
    export_folders: Vec<String>,
    catalogs: Vec<String>,
    lightroom: Option<String>,
}

fn library_and_exports(s: &Settings) -> (Option<PathBuf>, Option<PathBuf>) {
    let lib = s.photos.dest.clone();
    let exp = s.exports.clone().or_else(|| lib.as_ref().map(|l| l.parent().unwrap_or(l).join("Exports")));
    (lib, exp)
}

/// Where old dumps tend to be: beside the library, and `Photos`/`Pictures` at each drive's top.
fn dump_search_roots(lib: Option<&Path>) -> Vec<PathBuf> {
    // SIFTSHOT_DUMP_ROOTS (";"-separated) confines the search (tests).
    if let Ok(v) = std::env::var("SIFTSHOT_DUMP_ROOTS") {
        return v.split(';').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    let mut roots = vec![];
    if let Some(l) = lib {
        roots.push(l.parent().unwrap_or(l).to_path_buf());
    }
    for r in card::candidate_roots() {
        for n in ["Photos", "Pictures", "DCIM"] {
            let p = r.join(n);
            if p.is_dir() && !roots.contains(&p) {
                roots.push(p);
            }
        }
    }
    if let Some(p) = dirs::picture_dir()
        && !roots.contains(&p)
    {
        roots.push(p);
    }
    roots
}

#[tauri::command]
async fn find_old_imports(app: AppHandle) -> Res<OldImports> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let (lib, exp) = library_and_exports(&s);
        let skip: Vec<PathBuf> = lib.iter().chain(exp.iter()).cloned().collect();
        let cards: Vec<PathBuf> = app.state::<AppState>().cards.lock().unwrap().clone();
        let roots = dump_search_roots(lib.as_deref());
        let dumps: Vec<PathBuf> =
            siftshot::merge::find_dumps(&roots, &skip).into_iter().filter(|d| !cards.iter().any(|c| d.starts_with(c))).collect();
        // Export folders sit next to dumps.
        let mut export_folders: Vec<PathBuf> = vec![];
        for d in &dumps {
            if let Some(parent) = d.parent() {
                for n in ["Export", "Exports"] {
                    let e = parent.join(n);
                    if e.is_dir() && !export_folders.contains(&e) && exp.as_ref() != Some(&e) {
                        export_folders.push(e);
                    }
                }
            }
        }
        let catalogs = if std::env::var_os("SIFTSHOT_DUMP_ROOTS").is_some() { vec![] } else { siftshot::config::find_lightroom_catalogs() };
        let lightroom = s.lightroom.clone().or_else(|| (catalogs.len() == 1).then(|| catalogs[0].clone()));
        let st = |p: &PathBuf| p.display().to_string();
        Ok(OldImports {
            library: lib.as_ref().map(st),
            exports: exp.as_ref().map(st),
            dumps: dumps.iter().map(st).collect(),
            export_folders: export_folders.iter().map(st).collect(),
            catalogs: catalogs.iter().map(st).collect(),
            lightroom: lightroom.as_ref().map(st),
        })
    })
    .await
    .map_err(err)?
}

#[derive(Serialize)]
struct DumpSummary {
    path: String,
    originals: usize,
    original_bytes: u64,
    exports: usize,
    duplicates: usize,
    videos_left: usize,
}

#[derive(Serialize)]
struct MergeSummary {
    library: String,
    exports_root: String,
    dumps: Vec<DumpSummary>,
    originals: usize,
    original_bytes: u64,
    days: usize,
    exports: usize,
    export_bytes: u64,
    duplicates: usize,
    duplicate_bytes: u64,
    videos_left: usize,
    cross_drive_bytes: u64,
    library_free: Option<u64>,
    lightroom: Option<String>,
    lightroom_total: usize,
    lightroom_tracked: usize,
    lightroom_open: bool,
    sample: Vec<(String, String)>,
}

#[tauri::command]
async fn plan_old_imports(
    app: AppHandle,
    dumps: Vec<String>,
    named: Vec<String>,
    export_folders: Vec<String>,
    library: String,
    exports: String,
    lightroom: Option<String>,
) -> Res<MergeSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let p = |v: &[String]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        let (dumps, named, export_folders) = (p(&dumps), p(&named), p(&export_folders));
        let o = siftshot::merge::MergeOptions::new(PathBuf::from(&library), PathBuf::from(&exports), &s);
        let plan = siftshot::merge::plan_merge_named(&dumps, &named, &export_folders, &o).map_err(err)?;
        let size = |f: &Path| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
        let drive = |p: &Path| p.components().next().map(|c| c.as_os_str().to_owned());
        let lib_drive = drive(Path::new(&library));
        let mut per: Vec<DumpSummary> = dumps
            .iter()
            .chain(&named)
            .map(|d| DumpSummary {
                path: d.display().to_string(),
                originals: 0,
                original_bytes: 0,
                exports: 0,
                duplicates: 0,
                videos_left: 0,
            })
            .collect();
        let find = |per: &mut Vec<DumpSummary>, f: &Path| -> Option<usize> { per.iter().position(|d| f.starts_with(&d.path)) };
        for c in &plan.originals.copies {
            if let Some(i) = find(&mut per, &c.item.path) {
                per[i].originals += 1;
                per[i].original_bytes += c.item.size;
            }
        }
        for (f, _) in &plan.exports {
            if let Some(i) = find(&mut per, f) {
                per[i].exports += 1;
            }
        }
        for (f, _) in &plan.duplicates {
            if let Some(i) = find(&mut per, f) {
                per[i].duplicates += 1;
            }
        }
        for f in &plan.left {
            if let Some(i) = find(&mut per, f) {
                per[i].videos_left += 1;
            }
        }
        let mut days: Vec<&Path> = plan.originals.copies.iter().filter_map(|c| c.target.parent()).collect();
        days.sort();
        days.dedup();
        let (lr_total, lr_tracked, lr_open) = match &lightroom {
            Some(c) => {
                let cat = siftshot::lightroom::Catalog::open_read_only(Path::new(c)).map_err(err)?;
                let tracked = plan.originals.copies.iter().filter(|x| cat.contains(&x.item.path)).count()
                    + plan.exports.iter().filter(|(f, _)| cat.contains(f)).count();
                (cat.file_count(), tracked, siftshot::lightroom::lock_file(Path::new(c)).exists())
            }
            None => (0, 0, false),
        };
        let summary = MergeSummary {
            library: library.clone(),
            exports_root: exports.clone(),
            originals: plan.originals.copies.len(),
            original_bytes: plan.original_bytes(),
            days: days.len(),
            exports: plan.exports.len(),
            export_bytes: plan.export_bytes(),
            duplicates: plan.duplicates.len(),
            duplicate_bytes: plan.duplicates.iter().map(|(f, _)| size(f)).sum(),
            videos_left: plan.left.len(),
            cross_drive_bytes: plan.originals.copies.iter().filter(|c| drive(&c.item.path) != lib_drive).map(|c| c.item.size).sum(),
            library_free: siftshot::plan::free_space(Path::new(&library)),
            lightroom: lightroom.clone(),
            lightroom_total: lr_total,
            lightroom_tracked: lr_tracked,
            lightroom_open: lr_open,
            sample: plan
                .originals
                .copies
                .iter()
                .step_by((plan.originals.copies.len() / 8).max(1))
                .take(8)
                .map(|c| (c.item.path.display().to_string(), c.target.display().to_string()))
                .collect(),
            dumps: per,
        };
        *app.state::<AppState>().merge_plan.lock().unwrap() = Some((plan, o, lightroom.map(PathBuf::from)));
        Ok(summary)
    })
    .await
    .map_err(err)?
}

#[derive(Serialize, Clone)]
struct MergeDone {
    moved: usize,
    exports_moved: usize,
    errors: Vec<(String, String)>,
    log: Option<String>,
    relinked: Option<usize>,
    backup: Option<String>,
    failed: Option<String>,
}

#[tauri::command]
fn run_merge(app: AppHandle, state: State<AppState>) -> Res<()> {
    let Some((plan, o, lr)) = state.merge_plan.lock().unwrap().take() else {
        return Err("Check the plan again before merging.".into());
    };
    if let Some(c) = &lr
        && siftshot::lightroom::lock_file(c).exists()
    {
        *state.merge_plan.lock().unwrap() = Some((plan, o, lr.clone()));
        return Err("Lightroom is open. Quit Lightroom, then merge.".into());
    }
    let progress = Arc::new(Progress::default());
    *state.progress.lock().unwrap() = Some(progress.clone());
    let app2 = app.clone();
    std::thread::spawn(move || {
        let ticker = {
            let (app, p) = (app2.clone(), progress.clone());
            std::thread::spawn(move || {
                while Arc::strong_count(&p) > 2 {
                    let _ = app.emit(
                        "merge-progress",
                        ProgressDto {
                            files_done: p.files_done.load(Ordering::Relaxed),
                            files_total: p.files_total.load(Ordering::Relaxed),
                            bytes_done: p.bytes_done.load(Ordering::Relaxed),
                            bytes_total: p.bytes_total.load(Ordering::Relaxed),
                            current: p.current.lock().unwrap().clone(),
                        },
                    );
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
        };
        let result = siftshot::merge::execute(plan, &o, lr.as_deref(), &progress);
        *app2.state::<AppState>().progress.lock().unwrap() = None;
        drop(progress);
        let _ = ticker.join();
        let done = match result {
            Ok(out) => MergeDone {
                moved: out.moved,
                exports_moved: out.exports_moved,
                errors: out.errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect(),
                log: Some(out.log.display().to_string()),
                relinked: out.relink.as_ref().map(|r| r.relinked),
                backup: out.relink.as_ref().and_then(|r| r.backup.as_ref()).map(|b| b.display().to_string()),
                failed: None,
            },
            Err(e) => {
                MergeDone { moved: 0, exports_moved: 0, errors: vec![], log: None, relinked: None, backup: None, failed: Some(err(e)) }
            }
        };
        let _ = app2.emit("merge-done", done);
    });
    Ok(())
}

#[tauri::command]
async fn undo_merge(log: String) -> Res<(usize, Vec<(String, String)>)> {
    tauri::async_runtime::spawn_blocking(move || {
        let (n, errs) = siftshot::merge::undo(Path::new(&log)).map_err(err)?;
        Ok((n, errs.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect()))
    })
    .await
    .map_err(err)?
}

// ---------- culling ----------

#[derive(Serialize)]
struct CullDto {
    id: String,
    stack: Option<usize>,
    stack_size: usize,
    best: bool,
    blurry: bool,
    misfire: bool,
    pick: bool,
    reasons: Vec<String>,
    /// Your own flag: "pick" | "reject" (overrides the suggestion).
    flag: Option<String>,
    /// You have exported this shot before.
    exported: bool,
    path: String,
}

#[tauri::command]
async fn cull_day(app: AppHandle, path: String) -> Res<Vec<CullDto>> {
    tauri::async_runtime::spawn_blocking(move || {
        let items = card::scan_with(Path::new(&path), false);
        let shots: Vec<(String, PathBuf)> = shots_from(&items)
            .iter()
            .filter(|(_, f)| !f.iter().any(|i| i.kind.is_video()))
            .filter_map(|(id, f)| siftshot::cull::primary(f).map(|p| (id.clone(), p)))
            .collect();
        let paths: Vec<PathBuf> = shots.iter().map(|(_, p)| p.clone()).collect();
        let state = app.state::<AppState>();
        let signals = {
            let mut guard = state.cull_cache.lock().unwrap();
            let cache = guard.get_or_insert_with(siftshot::cull::Cache::load);
            let s = siftshot::cull::measure_all(&paths, cache);
            cache.save();
            s
        };
        let mut report = siftshot::cull::analyse(&signals, &siftshot::cull::Options::default());
        let root = siftshot::library::root_of(Path::new(&path).join("x").as_path());
        // With a taste model, star only the day's strongest moments (about the share you usually keep).
        if let Some(root) = &root
            && let (Some(taste), Ok(store)) = (siftshot::ml::Taste::load(root), siftshot::ml::Store::open(root))
        {
            let scores: Vec<Option<f32>> = paths.iter().map(|p| store.get(p).map(|e| taste.score(&e))).collect();
            let mut cand: Vec<(usize, f32)> = report
                .verdicts
                .iter()
                .enumerate()
                .filter(|(i, v)| v.pick && scores[*i].is_some())
                .map(|(i, _)| (i, scores[i].unwrap()))
                .collect();
            if !cand.is_empty() {
                cand.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
                let keep = ((paths.len() as f32) * 0.15).ceil().max(1.0) as usize;
                let top: std::collections::HashSet<usize> = cand.iter().take(keep).map(|c| c.0).collect();
                for (i, v) in report.verdicts.iter_mut().enumerate() {
                    if scores[i].is_some() {
                        v.pick = v.pick && top.contains(&i);
                    }
                }
            }
        }
        let exported = root.as_ref().map(|r| siftshot::picks::exported_originals(r)).unwrap_or_default();
        let flags = root.map(|r| (r.clone(), siftshot::library::load_flags(&r)));
        Ok(shots
            .iter()
            .zip(report.verdicts)
            .enumerate()
            .map(|(i, ((id, p), v))| {
                let st = v.stack;
                let flag = flags.as_ref().and_then(|(root, f)| {
                    let rel = p.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
                    f.get(&rel).cloned()
                });
                CullDto {
                    id: id.clone(),
                    stack: st,
                    stack_size: st.map(|k| report.stacks[k].members.len()).unwrap_or(1),
                    best: st.map(|k| report.stacks[k].best == i).unwrap_or(true),
                    blurry: v.blurry,
                    misfire: v.misfire,
                    pick: v.pick,
                    reasons: v.reasons,
                    exported: flags
                        .as_ref()
                        .and_then(|(root, _)| p.strip_prefix(root).ok())
                        .is_some_and(|r| exported.contains(&r.to_string_lossy().replace('\\', "/"))),
                    flag,
                    path: p.display().to_string(),
                }
            })
            .collect())
    })
    .await
    .map_err(err)?
}

// ---------- local AI: tags, search, taste ----------

#[derive(Serialize)]
struct AiStatus {
    available: bool,
    indexed: usize,
    models_dir: String,
    taste: Option<(usize, usize)>,
}

fn photo_library() -> Option<PathBuf> {
    Settings::load().photos.dest.filter(|d| d.is_dir())
}

#[tauri::command]
fn ai_status() -> AiStatus {
    let lib = photo_library();
    AiStatus {
        available: siftshot::ml::available(),
        indexed: lib.as_ref().and_then(|l| siftshot::ml::Store::open(l).ok()).map(|s| s.count()).unwrap_or(0),
        models_dir: siftshot::ml::models_dir().display().to_string(),
        taste: lib.as_ref().and_then(|l| siftshot::ml::Taste::load(l)).map(|t| (t.trained_on, t.picks)),
    }
}

static TAGGER: std::sync::OnceLock<Option<siftshot::ml::Tagger>> = std::sync::OnceLock::new();
fn tagger() -> Option<&'static siftshot::ml::Tagger> {
    TAGGER.get_or_init(|| siftshot::ml::Tagger::load().ok()).as_ref()
}

#[tauri::command]
fn shot_tags(path: String) -> Vec<siftshot::ml::TagScore> {
    let p = PathBuf::from(&path);
    let Some(root) = siftshot::library::root_of(&p) else { return vec![] };
    let (Ok(store), Some(t)) = (siftshot::ml::Store::open(&root), tagger()) else { return vec![] };
    store.get(&p).map(|e| t.describe(&e)).unwrap_or_default()
}

#[derive(Serialize)]
struct SearchResult {
    tag: Option<String>,
    shots: Vec<Shot>,
}

/// Find shots by tag across the whole library ("surfing", "sunset", "salsa").
#[tauri::command]
async fn search_tag(query: String) -> Res<SearchResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let t = tagger().ok_or("Local AI isn't installed")?;
        let q = query.trim().to_lowercase();
        // Search the tags that are shown; "salsa" finds the merged "partner dancing".
        let Some(name) = siftshot::ml::shown_name_for(t, &q) else {
            return Ok(SearchResult { tag: None, shots: vec![] });
        };
        let store = siftshot::ml::Store::open(&lib).map_err(err)?;
        let mut hits: Vec<(f32, PathBuf)> = store
            .all()
            .into_iter()
            .filter_map(|(rel, v)| {
                let p = t.describe(&v).into_iter().find(|s| s.tag == name)?.p;
                Some((p, lib.join(rel)))
            })
            .collect();
        hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        hits.truncate(600);
        let items: Vec<Item> = hits.iter().filter_map(|(_, p)| Item::from_path(p)).collect();
        let mut shots: Vec<Shot> = items.iter().map(|i| make_shot(&i.group, &[i])).collect();
        // Keep relevance order.
        let order: HashMap<String, usize> = hits.iter().enumerate().map(|(k, (_, p))| (p.display().to_string(), k)).collect();
        shots.sort_by_key(|s| order.get(&s.thumb).copied().unwrap_or(usize::MAX));
        Ok(SearchResult { tag: Some(name), shots })
    })
    .await
    .map_err(err)?
}

/// Index new shots in the background (after imports, and at startup).
static INDEXING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set when new shots arrive while an index run is already going, so it runs once more after.
static INDEX_AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn spawn_indexer(app: AppHandle) {
    if INDEXING.swap(true, Ordering::SeqCst) {
        INDEX_AGAIN.store(true, Ordering::SeqCst);
        return;
    }
    std::thread::spawn(move || {
        loop {
            INDEX_AGAIN.store(false, Ordering::SeqCst);
            let Some(lib) = photo_library() else { break };
            if !siftshot::ml::available() {
                break;
            }
            let _ = siftshot::ml::index_library(&lib, None, |d, total| {
                let _ = app.emit("ai-progress", (d, total));
            });
            let _ = app.emit("ai-progress", (0usize, 0usize));
            if !INDEX_AGAIN.load(Ordering::SeqCst) {
                break;
            }
        }
        INDEXING.store(false, Ordering::SeqCst);
    });
}

/// The photo library's import ledger changed (e.g. an import from the command line): index it.
fn ledger_stamp() -> Option<std::time::SystemTime> {
    let lib = photo_library()?;
    std::fs::metadata(lib.join(siftshot::library::STATE_DIR).join("imported.tsv")).ok()?.modified().ok()
}

// ---------- main library ⇄ travel machine ----------

#[derive(Serialize)]
struct SyncStatus {
    role: siftshot::config::Role,
    name: String,
    peers: Vec<(String, Option<String>)>,
    found: Vec<siftshot::sync::Found>,
    keep: siftshot::config::Keep,
    keep_days: u32,
}

#[tauri::command]
async fn sync_status() -> Res<SyncStatus> {
    tauri::async_runtime::spawn_blocking(|| {
        let s = Settings::load();
        let me = siftshot::config::device_id();
        SyncStatus {
            role: s.sync.role,
            name: s.sync.device_name.clone(),
            peers: s.sync.peers.iter().map(|p| (p.name.clone(), p.addr.clone())).collect(),
            found: siftshot::sync::discover(2).into_iter().filter(|f| f.id != me).collect(),
            keep: s.sync.keep,
            keep_days: s.sync.keep_days,
        }
    })
    .await
    .map_err(err)
}

/// Start (or stop) serving as the main library, to match the saved role.
fn apply_role(app: &AppHandle) {
    let s = Settings::load();
    let state = app.state::<AppState>();
    let mut mdns = state.mdns.lock().unwrap();
    if s.sync.role != siftshot::config::Role::Main {
        *mdns = None; // stop advertising; the server refuses requests while not main
        return;
    }
    if mdns.is_some() {
        return;
    }
    static SERVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !SERVING.swap(true, Ordering::SeqCst) {
        let (pair, app2) = (state.pair.clone(), app.clone());
        std::thread::spawn(move || {
            let app3 = app2.clone();
            let events = Arc::new(move |e: siftshot::sync::ServerEvent| {
                if matches!(e, siftshot::sync::ServerEvent::Received { existed: false, .. }) {
                    spawn_indexer(app3.clone());
                }
                let _ = app3.emit("sync-server", e);
            });
            if let Err(e) = siftshot::sync::serve(pair, events) {
                let _ = app2.emit("sync-error", format!("{e:#}"));
                SERVING.store(false, Ordering::SeqCst);
            }
        });
    }
    match siftshot::sync::advertise(&s) {
        Ok(d) => *mdns = Some(mdns_sd_handle::Handle(d)),
        Err(e) => {
            let _ = app.emit("sync-error", format!("Couldn't announce on the network: {e:#}"));
        }
    }
}

#[tauri::command]
fn set_sync(app: AppHandle, role: siftshot::config::Role, name: Option<String>, keep: Option<siftshot::config::Keep>) -> Res<()> {
    let mut s = Settings::load();
    s.sync.role = role;
    if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
        s.sync.device_name = n.trim().to_string();
    }
    if let Some(k) = keep {
        s.sync.keep = k;
    }
    s.save().map_err(err)?;
    apply_role(&app);
    Ok(())
}

/// Main library: show a 6-digit code a travel machine types to pair (valid 10 minutes).
#[tauri::command]
fn pair_code(state: State<AppState>) -> String {
    state.pair.lock().unwrap().open()
}

/// Travel machine: pair with a main library found on the network.
#[tauri::command]
async fn pair_with(addr: String, code: String) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || siftshot::sync::pair(&addr, &code).map(|p| p.name).map_err(err)).await.map_err(err)?
}

#[derive(Serialize, Clone)]
struct SyncProgress {
    files_done: usize,
    files_total: usize,
    bytes_done: u64,
    bytes_total: u64,
    current: String,
}

#[derive(Serialize, Clone)]
struct SyncDone {
    main: String,
    files: usize,
    sent: usize,
    bytes_sent: u64,
    freeable: u64,
    failed: Vec<(String, String)>,
    error: Option<String>,
}

/// Travel machine: send everything new to the main library (progress events, then sync-done).
#[tauri::command]
fn sync_push(app: AppHandle, state: State<AppState>) -> Res<()> {
    state.sync_cancel.store(false, Ordering::SeqCst);
    let cancel = state.sync_cancel.clone();
    std::thread::spawn(move || {
        let s = Settings::load();
        let done = |d: SyncDone| {
            let _ = app.emit("sync-done", d);
        };
        let blank =
            |main: String, e: String| SyncDone { main, files: 0, sent: 0, bytes_sent: 0, freeable: 0, failed: vec![], error: Some(e) };
        let Some(peer) = s.sync.peers.first().cloned() else {
            return done(blank(String::new(), "Not paired with a main library yet.".into()));
        };
        let Some(addr) = siftshot::sync::locate(&peer) else {
            return done(blank(peer.name.clone(), format!("{} isn't on this network right now.", peer.name)));
        };
        let mut last = std::time::Instant::now();
        let r = siftshot::sync::push(
            &addr,
            &peer,
            &s,
            &mut |i, n, b, bt, what| {
                if last.elapsed().as_millis() > 200 || i == n {
                    last = std::time::Instant::now();
                    let _ = app.emit(
                        "sync-progress",
                        SyncProgress { files_done: i, files_total: n, bytes_done: b, bytes_total: bt, current: what.to_string() },
                    );
                }
            },
            &cancel,
        );
        match r {
            Ok(rep) => {
                let d = SyncDone {
                    main: rep.main.clone(),
                    files: rep.sent.len(),
                    sent: rep.sent.iter().filter(|x| !x.existed).count(),
                    bytes_sent: rep.bytes_sent,
                    freeable: rep.freeable(),
                    failed: rep.failed.clone(),
                    error: None,
                };
                *app.state::<AppState>().last_sync.lock().unwrap() = Some(rep);
                done(d);
            }
            Err(e) => done(blank(peer.name.clone(), format!("{e:#}"))),
        }
    });
    Ok(())
}

#[tauri::command]
fn sync_cancel(state: State<AppState>) {
    state.sync_cancel.store(true, Ordering::SeqCst);
}

/// Travel machine, after a sync: free copies the main library verifiably has, as the user chose.
#[tauri::command]
async fn sync_free(app: AppHandle, keep: siftshot::config::Keep) -> Res<(usize, u64)> {
    tauri::async_runtime::spawn_blocking(move || {
        let rep = app.state::<AppState>().last_sync.lock().unwrap().clone().ok_or("Sync first.")?;
        let s = Settings::load();
        let r = siftshot::sync::free(&s, &rep, keep, s.sync.keep_days).map_err(err)?;
        *app.state::<AppState>().last_sync.lock().unwrap() = None;
        Ok(r)
    })
    .await
    .map_err(err)?
}

/// Travel machine: every few minutes, see whether the main library is on this network.
fn spawn_home_watch(app: AppHandle) {
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() {
        return;
    }
    std::thread::spawn(move || {
        let mut was_home = false;
        loop {
            let s = Settings::load();
            if s.sync.role == siftshot::config::Role::Travel
                && let Some(peer) = s.sync.peers.first()
            {
                let home = siftshot::sync::locate(peer).is_some();
                if home && !was_home {
                    let _ = app.emit("main-found", peer.name.clone());
                }
                was_home = home;
            }
            std::thread::sleep(Duration::from_secs(180));
        }
    });
}

// ---------- updates: the app (Velopack) and its components ----------

#[derive(Serialize)]
struct UpdatesDto {
    app: update::AppUpdate,
    components: Vec<siftshot::components::Status>,
}

#[tauri::command]
async fn updates_check() -> Res<UpdatesDto> {
    tauri::async_runtime::spawn_blocking(|| UpdatesDto { app: update::check_app().0, components: siftshot::components::check() })
        .await
        .map_err(err)
}

#[tauri::command]
fn app_update_install(app: AppHandle) -> Res<()> {
    std::thread::spawn(move || {
        if let Err(e) = update::install_app(&app) {
            let _ = app.emit("app-update-error", e);
        }
    });
    Ok(())
}

// ---------- components (ffmpeg, AI runtime, model) ----------

#[tauri::command]
async fn components_check() -> Res<Vec<siftshot::components::Status>> {
    tauri::async_runtime::spawn_blocking(siftshot::components::check).await.map_err(err)
}

#[derive(Serialize, Clone)]
struct ComponentProgress {
    id: String,
    got: u64,
    total: u64,
    what: String,
}

#[derive(Serialize, Clone)]
struct ComponentsDone {
    installed: Vec<String>,
    error: Option<String>,
    /// The AI runtime changed after it was already loaded: a restart picks it up.
    restart: bool,
}

#[tauri::command]
fn components_install(app: AppHandle) -> Res<()> {
    std::thread::spawn(move || {
        let rows = siftshot::components::check();
        let mut last = std::time::Instant::now();
        let r = siftshot::components::install(&rows, &mut |id, got, total, what| {
            if !what.is_empty() || last.elapsed().as_millis() > 200 {
                last = std::time::Instant::now();
                let _ = app.emit("components-progress", ComponentProgress { id: id.into(), got, total, what: what.into() });
            }
        });
        let (installed, error) = match r {
            Ok(v) => (v, None),
            Err(e) => (vec![], Some(format!("{e:#}"))),
        };
        let restart = siftshot::ml::runtime_loaded()
            && installed.iter().any(|i| i == siftshot::components::RUNTIME || i == siftshot::components::MODEL);
        if !installed.is_empty() && !restart {
            spawn_indexer(app.clone());
        }
        let _ = app.emit("components-done", ComponentsDone { installed, error, restart });
    });
    Ok(())
}

#[tauri::command]
fn restart_app(app: AppHandle) {
    app.restart();
}

// ---------- develop ----------

static DEV_CACHE: std::sync::Mutex<Option<(String, image::RgbImage)>> = std::sync::Mutex::new(None);

/// Render an edit for the live preview (decoded once per photo, ~1600 px), as a data URL.
#[tauri::command]
async fn develop_preview(path: String, edit: siftshot::develop::Edit, max: u32) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let src = {
            let mut c = DEV_CACHE.lock().unwrap();
            match c.as_ref() {
                Some((p, img)) if *p == path => img.clone(),
                _ => {
                    let img = siftshot::preview::decode(Path::new(&path), max.clamp(400, 2400)).ok_or("Couldn't read this photo")?;
                    *c = Some((path.clone(), img.clone()));
                    img
                }
            }
        };
        let mut out = siftshot::develop::geometry(&src, &edit);
        siftshot::develop::tone(&mut out, &edit);
        let buf = siftshot::preview::encode_jpeg(&out, 88).ok_or("Couldn't encode the preview")?;
        use base64::Engine as _;
        Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(buf)))
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn get_edit(path: String) -> siftshot::develop::Edit {
    siftshot::develop::edit_for(Path::new(&path))
}

#[tauri::command]
fn save_edit(path: String, edit: siftshot::develop::Edit) -> Res<()> {
    siftshot::develop::save_edit(Path::new(&path), &edit).map_err(err)
}

#[tauri::command]
async fn auto_straighten(path: String) -> Option<f32> {
    tauri::async_runtime::spawn_blocking(move || siftshot::develop::auto_straighten(Path::new(&path))).await.ok().flatten()
}

/// Export edited photos as JPEGs into Exports/{year}/{the library day's folder name}/.
#[tauri::command]
async fn export_photos(app: AppHandle, paths: Vec<String>, quality: u8) -> Res<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let mut out = vec![];
        for (i, p) in paths.iter().enumerate() {
            let p = PathBuf::from(p);
            let root = siftshot::library::root_of(&p).ok_or("This photo isn't in a siftshot library")?;
            let exports_root = s.exports.clone().unwrap_or_else(|| root.parent().unwrap_or(&root).join("Exports"));
            let day = p.parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let year = day.get(..4).filter(|y| y.chars().all(|c| c.is_ascii_digit())).unwrap_or("Undated").to_string();
            let dest = exports_root.join(&year).join(&day);
            let edit = siftshot::develop::edit_for(&p);
            let written = siftshot::develop::export(&p, &edit, &dest, quality, None).map_err(err)?;
            let taken = siftshot::media::read_meta(&p).and_then(|m| m.taken);
            let _ = siftshot::picks::append_record(&root, &written, &p, &format!("{year}/{day}"), taken);
            let _ = app.emit("export-progress", (i + 1, paths.len()));
            out.push(written.display().to_string());
        }
        Ok(out)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn set_flag(path: String, flag: Option<String>) -> Res<()> {
    siftshot::library::set_flag(Path::new(&path), flag.as_deref()).map_err(err)
}

// ---------- tray, window, card watcher ----------

fn show_main(app: &AppHandle) {
    // macOS: a Dock icon only while the window is open; otherwise Siftshot lives in the menu bar.
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The tray / menu bar icon's menu: open, inserted cards, sync, updates, settings, quit.
fn tray_menu(app: &AppHandle, cards: &[PathBuf]) -> tauri::Result<Menu<tauri::Wry>> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    let mut m = MenuBuilder::new(app).item(&MenuItemBuilder::with_id("open", "Open Siftshot").build(app)?);
    if !cards.is_empty() {
        m = m.separator();
        for c in cards {
            let label = format!("Import from {}…", card_info(c).label);
            m = m.item(&MenuItemBuilder::with_id(format!("card:{}", c.display()), label).build(app)?);
        }
    }
    let settings = if cfg!(target_os = "macos") { "Settings…" } else { "Settings" };
    m.separator()
        .item(&MenuItemBuilder::with_id("tray-sync", "Main Library & Travel…").build(app)?)
        .item(&MenuItemBuilder::with_id("tray-updates", "Check for Updates…").build(app)?)
        .item(&MenuItemBuilder::with_id("tray-settings", settings).build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("quit", "Quit Siftshot").build(app)?)
        .build()
}

fn on_tray_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main(app),
        "quit" => {
            if let Some(p) = app.state::<AppState>().progress.lock().unwrap().as_ref() {
                p.cancel.store(true, Ordering::Relaxed);
            }
            app.exit(0)
        }
        "tray-sync" | "tray-updates" | "tray-settings" => {
            show_main(app);
            let _ = app.emit("menu", id.trim_start_matches("tray-").to_string());
        }
        id if id.starts_with("card:") => {
            show_main(app);
            let _ = app.emit("card-inserted", card_info(Path::new(&id["card:".len()..])));
        }
        _ => {}
    }
}

/// The Mac menu bar: the standard Siftshot / File / Edit / View / Window / Help menus.
/// Items that act in the UI are forwarded to it as a "menu" event.
#[cfg(target_os = "macos")]
fn mac_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{AboutMetadata, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let item = |id: &str, label: &str, key: Option<&str>| {
        let b = MenuItemBuilder::with_id(id, label);
        match key {
            Some(k) => b.accelerator(k).build(app),
            None => b.build(app),
        }
    };
    let about = AboutMetadata { comments: Some("Import camera cards, sift and keep your photos.".into()), ..Default::default() };
    let siftshot = SubmenuBuilder::new(app, "Siftshot")
        .about(Some(about))
        .separator()
        .item(&item("settings", "Settings…", Some("Cmd+,"))?)
        .item(&item("updates", "Check for Updates…", None)?)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&item("sync", "Main Library & Travel…", Some("Cmd+Shift+S"))?)
        .separator()
        .close_window()
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&item("bigger", "Bigger Thumbnails", Some("Cmd+="))?)
        .item(&item("smaller", "Smaller Thumbnails", Some("Cmd+-"))?)
        .separator()
        .fullscreen()
        .build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().separator().close_window().build()?;
    let help = SubmenuBuilder::new(app, "Help").build()?;
    let menu = MenuBuilder::new(app).items(&[&siftshot, &file, &edit, &view, &window, &help]).build()?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        let id = e.id().as_ref();
        if ["settings", "updates", "sync", "bigger", "smaller"].contains(&id) {
            show_main(app);
            let _ = app.emit("menu", id.to_string());
        }
    });
    Ok(())
}

fn spawn_card_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut stamp = ledger_stamp();
        let mut tick = 0u32;
        loop {
            tick += 1;
            if tick.is_multiple_of(15) {
                let now = ledger_stamp();
                if now != stamp {
                    stamp = now;
                    spawn_indexer(app.clone());
                }
            }
            if EJECTING.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            let now = card::find_cards();
            let state = app.state::<AppState>();
            let (added, changed) = {
                let mut cards = state.cards.lock().unwrap();
                let added: Vec<PathBuf> = now.iter().filter(|c| !cards.contains(c)).cloned().collect();
                let changed = *cards != now;
                for gone in cards.iter().filter(|c| !now.contains(c)) {
                    state.scans.lock().unwrap().remove(gone);
                }
                *cards = now.clone();
                (added, changed)
            };
            if changed {
                let _ = app.emit("cards", now.iter().map(|c| card_info(c)).collect::<Vec<_>>());
                if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), tray_menu(&app, &now)) {
                    let _ = tray.set_menu(Some(menu));
                }
            }
            for c in added {
                show_main(&app);
                let _ = app.emit("card-inserted", card_info(&c));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

fn main() {
    // Velopack's install / update / uninstall hooks run (and exit) here, before anything else.
    update::velopack_hooks(unregister_explorer_menu);
    if std::env::args().any(|a| a == "--update-now") {
        update::update_now_and_exit();
    }
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode};
        // Never pop "There is no disk in the drive" while probing card readers.
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    leave_cards();
    let pool = thumbs::Pool::new();

    let mut builder = tauri::Builder::default();
    // One Siftshot at a time, except under test (SIFTSHOT_TEST_INSTANCE), so UI tests never touch the user's running app.
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A second launch (Explorer menu, link) hands its arguments to the running Siftshot.
            match args.iter().skip(1).find_map(|a| resolve_open(a)) {
                Some(p) => request_open(app, p),
                None => show_main(app),
            }
        }));
    }
    builder
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_decorum::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .manage(AppState::default())
        .register_asynchronous_uri_scheme_protocol("thumb", move |_ctx, request, responder| pool.serve(request, responder))
        .invoke_handler(tauri::generate_handler![
            app_info,
            components_check,
            sync_status,
            set_sync,
            pair_code,
            pair_with,
            sync_push,
            sync_cancel,
            sync_free,
            updates_check,
            app_update_install,
            components_install,
            restart_app,
            save_settings,
            set_autostart,
            pick_folder,
            free_space,
            reveal,
            open_path,
            exif,
            preview_import,
            start_import,
            cancel_import,
            library_days,
            library_day,
            find_old_imports,
            plan_old_imports,
            run_merge,
            undo_merge,
            take_pending_open,
            cull_day,
            set_flag,
            ai_status,
            shot_tags,
            search_tag,
            develop_preview,
            get_edit,
            save_edit,
            auto_straighten,
            export_photos,
        ])
        .setup(move |app| {
            update::spawn_checker(app.handle().clone());
            apply_role(app.handle());
            spawn_home_watch(app.handle().clone());
            // Keep "Start with Windows" pointing at this install (the installer's path, kept across updates).
            {
                use tauri_plugin_autostart::ManagerExt;
                let al = app.autolaunch();
                if al.is_enabled().unwrap_or(false) {
                    let _ = al.enable();
                }
            }
            // Windows 11: our own title bar with native-style caption buttons (Snap Layouts) over Mica.
            // macOS: traffic lights inset into our bar. Linux keeps its native frame.
            #[cfg(any(windows, target_os = "macos"))]
            if let Some(w) = app.get_webview_window("main") {
                use tauri_plugin_decorum::WebviewWindowExt;
                #[cfg(windows)]
                let _ = w.create_overlay_titlebar();
                #[cfg(target_os = "macos")]
                let _ = w.set_traffic_lights_inset(14.0, 20.0);
            }
            #[cfg(target_os = "macos")]
            mac_menu(app)?;
            let menu = tray_menu(app.handle(), &card::find_cards())?;
            // macOS: a monochrome "template" icon the menu bar tints for light/dark; elsewhere the app icon.
            #[cfg(target_os = "macos")]
            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template@2x.png"))?;
            #[cfg(not(target_os = "macos"))]
            let tray_icon = app.default_window_icon().cloned().expect("icon");
            TrayIconBuilder::with_id("main")
                .icon(tray_icon)
                .icon_as_template(cfg!(target_os = "macos"))
                .tooltip("Siftshot: waiting for a camera card")
                .menu(&menu)
                // macOS: a menu bar extra opens its menu on click. Windows: click opens the window, right-click the menu.
                .show_menu_on_left_click(cfg!(target_os = "macos"))
                .on_menu_event(|app, e| on_tray_menu(app, e.id.as_ref()))
                .on_tray_icon_event(|tray, e| {
                    #[cfg(target_os = "macos")]
                    let _ = (&tray, &e);
                    #[cfg(not(target_os = "macos"))]
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            if start_hidden {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
                #[cfg(target_os = "macos")]
                let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
            spawn_card_watcher(app.handle().clone());
            if let Some(lib) = Settings::load().photos.dest.filter(|d| d.is_dir()) {
                thumbs::warm_library(lib);
            }
            spawn_indexer(app.handle().clone());
            // Opened with a file/folder/link on the command line?
            if let Some(p) = std::env::args().skip(1).find_map(|a| resolve_open(&a)) {
                *app.state::<AppState>().pending_open.lock().unwrap() = Some(p.display().to_string());
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                }
            }
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                #[cfg(windows)]
                let _ = app.deep_link().register_all();
                let handle = app.handle().clone();
                app.deep_link().on_open_url(move |e| {
                    if let Some(p) = e.urls().iter().find_map(|u| resolve_open(u.as_str())) {
                        request_open(&handle, p);
                    }
                });
            }
            #[cfg(windows)]
            if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_none() {
                register_explorer_menu();
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            // Closing the window keeps siftshot in the tray, watching for cards.
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
                #[cfg(target_os = "macos")]
                let _ = w.app_handle().set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building siftshot")
        .run(|_app, _event| {
            // macOS: clicking the Dock icon with the window closed brings it back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = &_event {
                show_main(_app);
            }
            // macOS delivers Finder "Open With" and double-clicks as Opened events, not arguments.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = &_event {
                if let Some(p) = urls.iter().find_map(|u| u.to_file_path().ok().or_else(|| resolve_open(u.as_str()))) {
                    request_open(_app, p);
                }
            }
        });
}
