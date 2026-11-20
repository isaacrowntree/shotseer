// Siftshot desktop app: tray + one window (import view, library browser, settings).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod thumbs;

use serde::Serialize;
use siftshot::config::Settings;
use siftshot::media::{Item, Kind};
use siftshot::plan::{self, Mode, Plan, PlanOptions, Progress, Skip, Stream};
use siftshot::card;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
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
}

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

fn card_info(p: &Path) -> CardInfo {
    let s = p.display().to_string();
    CardInfo { label: format!("Sony card {}", s.trim_end_matches(['\\', '/'])), root: s }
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
    s.photos.dest = std::env::var_os("SIFTSHOT_DEFAULT_PHOTOS").map(PathBuf::from).or_else(dirs::picture_dir);
    s.videos.dest = std::env::var_os("SIFTSHOT_DEFAULT_VIDEOS").map(PathBuf::from).or_else(dirs::video_dir);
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
    d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string())
}

#[tauri::command]
fn free_space(path: String) -> Option<u64> {
    Path::new(&path).ancestors().find(|p| p.exists()).and_then(|p| fs4_free(p))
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
        let items = {
            let cached = (!rescan).then(|| state.scans.lock().unwrap().get(&root).cloned()).flatten();
            match cached {
                Some(i) => i,
                None => {
                    let i = card::scan(&root);
                    state.scans.lock().unwrap().insert(root.clone(), i.clone());
                    i
                }
            }
        };
        let opts = PlanOptions::from_settings(&settings);
        let plan = plan::build_from_items(&root, items.clone(), &opts).map_err(err)?;
        Ok(preview_from(&root, &items, &plan, &settings))
    })
    .await
    .map_err(err)?
}

fn preview_from(root: &Path, items: &[Item], plan: &Plan, settings: &Settings) -> ImportPreview {
    let mut status: HashMap<&Path, (String, Option<String>)> = HashMap::new();
    let mut folder_exists: HashMap<String, bool> = HashMap::new();
    let roots: HashMap<Stream, PathBuf> = [
        (Stream::Photos, settings.photos.dest.clone()),
        (Stream::Videos, settings.videos.dest.clone()),
    ]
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
            if let Some((s, _)) = status.get(f.path.as_path()) {
                if s == "new" {
                    shot.new_files += 1;
                    shot.new_bytes += f.size;
                }
            }
        }
        for f in files {
            if let Some((s, t)) = status.get(f.path.as_path()) {
                if s == "new" {
                    st = "new".into();
                    target = t.clone();
                    break;
                }
                if st == "off" || s == "imported" || s == "duplicate" {
                    if s != "companion" {
                        st = s.clone();
                    }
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
                let folder = shots.iter().find(|s| s.stream == "photos").and_then(|s| s.target.clone())
                    .or_else(|| shots.iter().find_map(|s| s.target.clone()));
                let folder_exists = folder.as_ref().and_then(|f| folder_exists.get(f)).copied().unwrap_or(false);
                DayGroup { day: d.format("%Y-%m-%d").to_string(), label: day_label(d), shots, folder, folder_exists }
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
    cancelled: bool,
    errors: Vec<(String, String)>,
    folders: Vec<String>,
}

#[tauri::command]
fn start_import(
    app: AppHandle,
    state: State<AppState>,
    root: String,
    settings: Settings,
    remember: bool,
    selection: Option<Vec<String>>,
    day_names: HashMap<String, String>,
) -> Res<()> {
    if state.progress.lock().unwrap().is_some() {
        return Err("An import is already running.".into());
    }
    if remember {
        settings.save().map_err(err)?;
    }
    let root = PathBuf::from(root);
    let items = state.scans.lock().unwrap().get(&root).cloned().unwrap_or_else(|| card::scan(&root));
    let mut opts = PlanOptions::from_settings(&settings);
    opts.mode = Mode::Copy;
    opts.only_groups = selection.map(|v| v.into_iter().collect());
    opts.day_names = day_names;
    let eject_after = settings.eject;
    let progress = Arc::new(Progress::default());
    *state.progress.lock().unwrap() = Some(progress.clone());
    let app2 = app.clone();
    std::thread::spawn(move || {
        let result = plan::build_from_items(&root, items, &opts);
        let plan = match result {
            Ok(p) => p,
            Err(e) => {
                *app2.state::<AppState>().progress.lock().unwrap() = None;
                let _ = app2.emit("import-done", DoneDto {
                    root: root.display().to_string(),
                    copied: 0,
                    bytes: 0,
                    verified: 0,
                    backed_up: 0,
                    ejected: false,
                    cancelled: false,
                    errors: vec![(root.display().to_string(), err(e))],
                    folders: vec![],
                });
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
                    let _ = app.emit("import-progress", ProgressDto {
                        files_done: p.files_done.load(Ordering::Relaxed),
                        files_total: p.files_total.load(Ordering::Relaxed),
                        bytes_done: p.bytes_done.load(Ordering::Relaxed),
                        bytes_total: p.bytes_total.load(Ordering::Relaxed),
                        current: p.current.lock().unwrap().clone(),
                    });
                    std::thread::sleep(Duration::from_millis(250));
                }
            })
        };
        let out = plan::execute(plan, &progress);
        *app2.state::<AppState>().progress.lock().unwrap() = None;
        drop(progress);
        let _ = ticker.join();
        // Eject only after a clean, complete import.
        let ejected = eject_after && !out.cancelled && out.errors.is_empty() && eject(&root);
        let _ = app2.emit("import-done", DoneDto {
            root: root.display().to_string(),
            copied: out.copied,
            bytes: out.bytes,
            verified: out.verified,
            backed_up: out.backed_up,
            ejected,
            cancelled: out.cancelled,
            errors: out.errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect(),
            folders,
        });
    });
    Ok(())
}

/// Safely eject a card. Returns true if the OS accepted the request.
fn eject(root: &Path) -> bool {
    let r = root.display().to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let drive = r.trim_end_matches('\\').to_string();
        let script = format!("(New-Object -ComObject Shell.Application).Namespace(17).ParseName('{drive}').InvokeVerb('Eject')");
        return std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status()
            .is_ok_and(|s| s.success());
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
            !n.starts_with('.') && n != "$RECYCLE.BIN" && n != "System Volume Information"
        });
        for e in walker.flatten().filter(|e| e.file_type().is_dir()) {
            let Ok(rd) = std::fs::read_dir(e.path()) else { continue };
            let mut stems = std::collections::BTreeSet::new();
            let mut best: Vec<(u8, PathBuf)> = vec![];
            for f in rd.flatten() {
                let p = f.path();
                let Some(k) = siftshot::media::classify(&p) else { continue };
                if k == Kind::Sidecar {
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
            let year = rel.split('/').next().filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit())).unwrap_or("Other").to_string();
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

// ---------- tray, window, card watcher ----------

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn spawn_card_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            let now = card::find_sony_cards();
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
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode};
        // Never pop "There is no disk in the drive" while probing card readers.
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
    let start_hidden = std::env::args().any(|a| a == "--hidden");
    let pool = thumbs::Pool::new();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
        .manage(AppState::default())
        .register_asynchronous_uri_scheme_protocol("thumb", move |_ctx, request, responder| pool.serve(request, responder))
        .invoke_handler(tauri::generate_handler![
            app_info,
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
        ])
        .setup(move |app| {
            let open = MenuItem::with_id(app, "open", "Open Siftshot", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Siftshot", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().expect("icon"))
                .tooltip("Siftshot: waiting for a Sony card")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "open" => show_main(app),
                    "quit" => {
                        if let Some(p) = app.state::<AppState>().progress.lock().unwrap().as_ref() {
                            p.cancel.store(true, Ordering::Relaxed);
                        }
                        app.exit(0)
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            if start_hidden {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }
            spawn_card_watcher(app.handle().clone());
            Ok(())
        })
        .on_window_event(|w, e| {
            // Closing the window keeps siftshot in the tray, watching for cards.
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running siftshot");
}

