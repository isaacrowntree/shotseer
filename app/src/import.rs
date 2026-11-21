//! The import view: cards (one or several), the preview of what goes where, and running the import.

use crate::prelude::*;

/// Every file on every card in `root`, using (and filling) the scan cache.
pub(crate) fn scan_roots(state: &AppState, root: &Path, rescan: bool) -> Vec<Item> {
    let mut all = Vec::new();
    for r in roots_of(root) {
        let cached = (!rescan).then(|| state.scans.lock().unwrap_or_else(|p| p.into_inner()).get(&r).cloned()).flatten();
        let items = cached.unwrap_or_else(|| {
            let i = card::scan(&r);
            state.scans.lock().unwrap_or_else(|p| p.into_inner()).insert(r.clone(), i.clone());
            i
        });
        all.extend(items);
    }
    all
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

/// A finished import that copied nothing, with one error.
fn failed(root: &Path, e: String) -> DoneDto {
    DoneDto {
        root: root.display().to_string(),
        copied: 0,
        bytes: 0,
        verified: 0,
        backed_up: 0,
        ejected: false,
        eject_note: None,
        cancelled: false,
        errors: vec![(root.display().to_string(), e)],
        folders: vec![],
    }
}

/// Holds the import/merge slot for the import worker. However the worker ends, even by a panic
/// in the middle of copying, the slot is released (or "already running" would stick until a
/// restart); a panic also tells the UI the import ended, with an error.
struct Slot {
    app: AppHandle,
    root: PathBuf,
}

impl Drop for Slot {
    fn drop(&mut self) {
        *self.app.state::<AppState>().progress.lock().unwrap_or_else(|p| p.into_inner()) = None;
        if std::thread::panicking() {
            let e = "The import stopped unexpectedly. Files already copied are verified; run the import again to finish.";
            let _ = self.app.emit("import-done", failed(&self.root, e.to_string()));
        }
    }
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
    // Claim the one import/merge slot atomically (two clicks, or an import racing a merge).
    let progress = Arc::new(Progress::default());
    {
        let mut slot = state.progress.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_some() {
            return Err("An import or merge is already running.".into());
        }
        *slot = Some(progress.clone());
    }
    let root = PathBuf::from(root);
    let slot = Slot { app: app.clone(), root: root.clone() };
    if remember && let Err(e) = settings.save() {
        drop(slot);
        return Err(err(e));
    }
    let mut opts = PlanOptions::from_settings(&settings);
    opts.mode = Mode::Copy;
    opts.only_groups = selection.map(|v| v.into_iter().collect());
    opts.day_names = day_names;
    opts.video_names = video_names.unwrap_or_default();
    let eject_after = settings.eject;
    let app2 = app.clone();
    std::thread::spawn(move || {
        let slot = slot; // released when this thread ends, however it ends
        // Always a fresh scan, on this thread: the card in this slot may have been swapped since
        // the preview (same drive letter, different card), and a scan is cheap next to the copy.
        let items = scan_roots(&app2.state::<AppState>(), &root, true);
        let first = roots_of(&root).into_iter().next().unwrap_or(root.clone());
        let plan = match plan::build_from_items(&first, items, &opts) {
            Ok(p) => p,
            Err(e) => {
                drop(slot);
                let _ = app2.emit("import-done", failed(&root, err(e)));
                return;
            }
        };
        let mut folders: Vec<String> = plan.copies.iter().filter_map(|c| c.target.parent().map(|p| p.display().to_string())).collect();
        folders.sort();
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
                            current: p.current.lock().unwrap_or_else(|p| p.into_inner()).clone(),
                        },
                    );
                    std::thread::sleep(Duration::from_millis(250));
                }
            })
        };
        let out = plan::execute(plan, &progress);
        drop(progress); // the ticker stops; the slot itself stays claimed
        let _ = ticker.join();
        if out.copied > 0 {
            spawn_indexer(app2.clone());
        }
        // Eject only after a clean, complete import.
        let try_eject = eject_after && !out.cancelled && out.errors.is_empty();
        // Every card in the batch (several cards in one reader eject together anyway).
        // Try every card, even after one fails (each needs its own attempt).
        let ejected = try_eject && roots_of(&root).iter().map(|r| eject(r)).collect::<Vec<bool>>().into_iter().all(|ok| ok);
        // The slot stays claimed until the eject is over, so nothing starts on a card being ejected.
        drop(slot);
        let eject_note = (try_eject && !ejected).then(|| {
            format!(
                "{} wouldn't eject a card because another program still has it open. \
                 Everything copied and verified, and Siftshot only reads cards, so it's safe to pull out.",
                if cfg!(target_os = "macos") { "macOS" } else { "Windows" }
            )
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
    if let Some(p) = state.progress.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        p.cancel.store(true, Ordering::Relaxed);
    }
}
