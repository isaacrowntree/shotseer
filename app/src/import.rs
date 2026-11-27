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
#[specta::specta]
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
        stopped: Some(e),
        failures: vec![],
        verdict: Verdict { safe: false, text: "Not safe to format: the import didn't finish.".into() },
        folders: vec![],
    }
}

/// What to say when a card wouldn't eject after a clean import. On a Mac, pulling a mounted card
/// gives "Disk Not Ejected Properly" and can leave it needing repair, so the user ejects it in
/// Finder; Windows' quick removal makes a card Siftshot only read from safe to pull out.
pub(crate) fn eject_note(macos: bool, holder: Option<&str>, verified: bool) -> String {
    let done = if verified { "Everything is copied and verified" } else { "Everything is copied" };
    if macos {
        let who = holder.map(|h| format!("{h} is using it")).unwrap_or_else(|| "another app is using it".into());
        format!("macOS couldn't eject the card because {who}. {done}. Eject it in Finder before you take it out.")
    } else if cfg!(target_os = "linux") {
        let who = holder.map(|h| format!("{h} is using it")).unwrap_or_else(|| "another program is using it".into());
        format!("The card couldn't be ejected because {who}. {done}. Eject it in your file manager before you take it out.")
    } else {
        let who = holder.map(|h| format!("{h} still has it open")).unwrap_or_else(|| "another program still has it open".into());
        format!("Windows couldn't eject the card because {who}. {done}, and Siftshot only reads cards, so it's safe to pull out.")
    }
}

/// Set once the app is quitting: no new import starts.
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Is an import or merge copying right now?
pub(crate) fn copying(app: &AppHandle) -> bool {
    app.state::<AppState>().progress.lock().unwrap_or_else(|p| p.into_inner()).is_some()
}

/// The app is about to quit (its Quit, ⌘Q, Dock › Quit, logout, restart, shutdown): let the file
/// being copied finish and the import end cleanly (no half file, a correct ledger). A file that
/// takes longer than a few seconds (a long clip) is abandoned cleanly instead. Blocks (at most
/// 15 s); returns at once when nothing is copying.
pub(crate) fn finish_for_exit(app: &AppHandle) {
    QUITTING.store(true, Ordering::SeqCst);
    let running = app.state::<AppState>().progress.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(p) = running {
        p.stop_for_exit(Duration::from_secs(5), Duration::from_secs(15), || !copying(app));
    }
}

/// Quit asked for while copying: hold the exit, finish cleanly off the main thread, then exit.
/// (`RunEvent::ExitRequested`; the second request, after the import ended, goes through.)
pub(crate) fn on_exit_requested(app: &AppHandle, api: &tauri::ExitRequestApi) {
    if QUITTING.load(Ordering::SeqCst) || !copying(app) {
        return;
    }
    api.prevent_exit();
    let app = app.clone();
    std::thread::spawn(move || {
        finish_for_exit(&app);
        app.exit(0);
    });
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
            let _ = ImportDoneEvent(failed(&self.root, e.to_string())).emit(&self.app);
        }
    }
}

#[tauri::command]
#[specta::specta]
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
        if QUITTING.load(Ordering::SeqCst) {
            return Err("Siftshot is quitting.".into());
        }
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
    let verify = settings.verify;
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
                let _ = ImportDoneEvent(failed(&root, err(e))).emit(&app2);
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
                    let _ = ImportProgressEvent(ProgressDto {
                        files_done: p.files_done.load(Ordering::Relaxed),
                        files_total: p.files_total.load(Ordering::Relaxed),
                        bytes_done: p.bytes_done.load(Ordering::Relaxed),
                        bytes_total: p.bytes_total.load(Ordering::Relaxed),
                        current: p.current.lock().unwrap_or_else(|p| p.into_inner()).clone(),
                    })
                    .emit(&app);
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
        let try_eject = eject_after && !out.cancelled && out.stopped.is_none() && out.failures.is_empty();
        // Every card in the batch (several cards in one reader eject together anyway).
        // Try every card, even after one fails (each needs its own attempt).
        let refusals: Vec<EjectRefused> = if try_eject { roots_of(&root).iter().filter_map(|r| eject(r).err()).collect() } else { vec![] };
        let ejected = try_eject && refusals.is_empty();
        // The slot stays claimed until the eject is over, so nothing starts on a card being ejected.
        drop(slot);
        let eject_note = refusals.first().map(|r| eject_note(cfg!(target_os = "macos"), r.holder.as_deref(), verify));
        let _ = ImportDoneEvent(DoneDto {
            root: root.display().to_string(),
            copied: out.copied,
            bytes: out.bytes,
            verified: out.verified,
            backed_up: out.backed_up,
            ejected,
            eject_note,
            cancelled: out.cancelled,
            stopped: out.stopped.as_ref().map(|s| s.sentence()),
            failures: out.failures.iter().map(FailedFile::from).collect(),
            verdict: verdict(&out.skipped, &out.untried, &out.failures, true),
            folders,
        })
        .emit(&app2);
    });
    Ok(())
}

/// Save an import's list of failed files where the user picks.
#[tauri::command]
#[specta::specta]
pub(crate) async fn save_import_log(app: AppHandle, text: String) -> Res<Option<String>> {
    let picked = app.dialog().file().set_title("Save import log").set_file_name("Siftshot import log.txt").blocking_save_file();
    leave_cards(); // the dialog may have changed our working directory
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    std::fs::write(&path, text).map_err(err)?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
#[specta::specta]
pub(crate) fn cancel_import(state: State<AppState>) {
    if let Some(p) = state.progress.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        p.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::eject_note;

    #[test]
    fn a_failed_eject_on_a_mac_never_says_pull_it_out() {
        let mac = eject_note(true, Some("Spotlight"), true);
        assert_eq!(
            mac,
            "macOS couldn't eject the card because Spotlight is using it. Everything is copied and verified. Eject it in Finder before you take it out."
        );
        assert!(!mac.contains("pull"));
        assert_eq!(
            eject_note(true, None, false),
            "macOS couldn't eject the card because another app is using it. Everything is copied. Eject it in Finder before you take it out."
        );
        assert!(eject_note(true, Some("Photos"), true).contains("because Photos is using it"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn windows_keeps_safe_to_pull_out() {
        assert_eq!(
            eject_note(false, None, true),
            "Windows couldn't eject the card because another program still has it open. Everything is copied and verified, and Siftshot only reads cards, so it's safe to pull out."
        );
    }
}
