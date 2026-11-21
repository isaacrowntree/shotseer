//! The import view: cards (one or several), the preview of what goes where, and running the import.

use crate::prelude::*;

/// Every file on every card in `root`, using (and filling) the scan cache.
pub(crate) fn scan_roots(state: &AppState, root: &Path, rescan: bool) -> Vec<Item> {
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
pub(crate) struct AppInfo {
    pub(crate) settings: Settings,
    pub(crate) first_run: bool,
    pub(crate) defaults: Settings,
    pub(crate) cards: Vec<CardInfo>,
    pub(crate) importing: bool,
    pub(crate) autostart: bool,
    pub(crate) settings_path: String,
    pub(crate) version: &'static str,
    /// ffmpeg or the AI runtime/model isn't installed yet: offer the components setup.
    pub(crate) needs_components: bool,
}

// ---------- commands: import ----------

#[tauri::command]
pub(crate) async fn preview_import(app: AppHandle, root: String, settings: Settings, rescan: bool) -> Res<ImportPreview> {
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

#[derive(Serialize, Clone)]
pub(crate) struct ProgressDto {
    pub(crate) files_done: u64,
    pub(crate) files_total: u64,
    pub(crate) bytes_done: u64,
    pub(crate) bytes_total: u64,
    pub(crate) current: String,
}

#[derive(Serialize, Clone)]
pub(crate) struct DoneDto {
    pub(crate) root: String,
    pub(crate) copied: usize,
    pub(crate) bytes: u64,
    pub(crate) verified: usize,
    pub(crate) backed_up: usize,
    pub(crate) ejected: bool,
    /// Set when an eject was asked for but Windows refused it.
    pub(crate) eject_note: Option<String>,
    pub(crate) cancelled: bool,
    pub(crate) errors: Vec<(String, String)>,
    pub(crate) folders: Vec<String>,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // mirrors the frontend's startImport() call
pub(crate) fn start_import(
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

#[tauri::command]
pub(crate) fn cancel_import(state: State<AppState>) {
    if let Some(p) = state.progress.lock().unwrap().as_ref() {
        p.cancel.store(true, Ordering::Relaxed);
    }
}
