//! The import view: cards (one or several), the preview of what goes where, and running the import.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! import_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            import::preview_import,
            import::start_import,
            import::cancel_import,
            import::save_import_log,
            import::eject_card,
        ] $($rest)*)
    };
}
pub(crate) use import_commands;

/// Every photo and clip on every card in `root`, and everything else on them (what an import
/// leaves behind: [`card::leftovers`]), using (and filling) the scan cache.
pub(crate) fn scan_roots(state: &AppState, root: &Path, rescan: bool) -> (Vec<Item>, Vec<card::Leftover>) {
    let (mut all, mut left) = (Vec::new(), Vec::new());
    for r in roots_of(root) {
        let cached = (!rescan).then(|| state.scans.lock().unwrap_or_else(|p| p.into_inner()).get(&r).cloned()).flatten();
        let (items, other) = cached.unwrap_or_else(|| {
            let i = card::scan(&r);
            let paths: std::collections::HashSet<PathBuf> = i.iter().map(|i| i.path.clone()).collect();
            let l = card::leftovers(&r, &paths);
            state.scans.lock().unwrap_or_else(|p| p.into_inner()).insert(r.clone(), (i.clone(), l.clone()));
            (i, l)
        });
        all.extend(items);
        left.extend(other);
    }
    (all, left)
}

/// "The card isn't in the reader any more…" when any card of `root` has gone (J2-03): a scan of a
/// missing card finds nothing, which must never read as "empty" or "safe".
pub(crate) fn card_gone(root: &Path) -> Option<String> {
    roots_of(root)
        .iter()
        .any(|r| !r.is_dir())
        .then(|| "The card isn't in the reader any more. Insert it again to see what's on it and import.".to_string())
}

/// What the import copied, by day folder (photos first, then clips) and in shots per stream.
fn imported_days(moves: &[(PathBuf, PathBuf)], items: &[Item], settings: &Settings) -> (Vec<ImportedDay>, usize, usize) {
    let by_path: HashMap<&Path, &Item> = items.iter().map(|i| (i.path.as_path(), i)).collect();
    let mut days: BTreeMap<(Stream, PathBuf), std::collections::HashSet<String>> = BTreeMap::new();
    let mut shots: [std::collections::HashSet<String>; 2] = Default::default();
    for (from, to) in moves {
        let Some(item) = by_path.get(from.as_path()) else { continue };
        let stream = Stream::of(item.kind);
        let Some(dir) = to.parent() else { continue };
        days.entry((stream, dir.to_path_buf())).or_default().insert(item.shot_id());
        shots[(stream == Stream::Videos) as usize].insert(item.shot_id());
    }
    let days = days
        .into_iter()
        .map(|((stream, dir), ids)| {
            let lib = if stream == Stream::Photos { &settings.photos.dest } else { &settings.videos.dest };
            let rel =
                lib.as_deref().and_then(|l| dir.strip_prefix(l).ok()).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            ImportedDay {
                stream: if stream == Stream::Photos { "photos" } else { "videos" },
                path: dir.display().to_string(),
                name: dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                rel,
                shots: ids.len(),
            }
        })
        .collect();
    (days, shots[0].len(), shots[1].len())
}

// ---------- commands: import ----------

#[tauri::command]
#[specta::specta]
/// `accepted`: the groups of other files on the card you said you don't need ("proxy", "ext:WAV"…).
pub(crate) async fn preview_import(
    app: AppHandle,
    root: String,
    settings: Settings,
    rescan: bool,
    accepted: Vec<String>,
) -> Res<ImportPreview> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let root = PathBuf::from(root);
        if let Some(gone) = card_gone(&root) {
            return Err(gone.into());
        }
        let (items, left) = scan_roots(&state, &root, rescan);
        let left_out = left_out_of(&accepted);
        let groups = leftover_groups(&left, &accepted.into_iter().collect());
        let opts = PlanOptions::from_settings(&settings);
        let first = roots_of(&root).into_iter().next().unwrap_or(root.clone());
        let plan = plan::build_from_items(&first, items.clone(), &opts).map_err(err)?;
        Ok(preview_with(&root, &items, &plan, &settings, groups, &left_out))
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
        verdict: Verdict { safe: false, level: VerdictLevel::NotSafe, text: "Not safe to format: the import didn't finish.".into() },
        days: vec![],
        photos: 0,
        clips: 0,
    }
}

/// What to say when a card wouldn't eject after a clean import. On a Mac, pulling a mounted card
/// gives "Disk Not Ejected Properly" and can leave it needing repair, so the user ejects it in
/// Finder; Windows' quick removal makes a card Shotseer only read from safe to pull out.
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
        format!("Windows couldn't eject the card because {who}. {done}, and Shotseer only reads cards, so it's safe to pull out.")
    }
}

/// Test hook for the UI test (only under `SHOTSEER_TEST_INSTANCE`): while the file named by
/// `SHOTSEER_TEST_IMPORT_PAUSE` exists, each file that lands waits the milliseconds written in it,
/// so a step can leave the page, cancel or watch progress mid-import, deterministically.
fn test_pause() -> Option<plan::Landed> {
    std::env::var_os("SHOTSEER_TEST_INSTANCE")?;
    let file = PathBuf::from(std::env::var_os("SHOTSEER_TEST_IMPORT_PAUSE")?);
    Some(Box::new(move |_| {
        if let Some(ms) = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse::<u64>().ok()) {
            std::thread::sleep(Duration::from_millis(ms.min(60_000)));
        }
    }))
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
    card_id: Option<String>,
    accepted: Vec<String>,
) -> Res<()> {
    let root = PathBuf::from(root);
    // The card on screen must be the card in the reader (J2-01, J2-03): never import (or report
    // on) a card that was pulled, or another card in the same slot.
    if let Some(gone) = card_gone(&root) {
        return Err(gone.into());
    }
    if let Some(want) = card_id.filter(|w| !w.is_empty())
        && card_info(&root).id != want
    {
        return Err("A different card is in the reader now. Shotseer opens it on its own page; import from there.".into());
    }
    // Claim the one import/merge slot atomically (two clicks, or an import racing a merge).
    let progress = Arc::new(Progress { landed: test_pause(), ..Default::default() });
    {
        let mut slot = state.progress.lock().unwrap_or_else(|p| p.into_inner());
        if QUITTING.load(Ordering::SeqCst) {
            return Err("Shotseer is quitting.".into());
        }
        if slot.is_some() {
            return Err("An import or merge is already running.".into());
        }
        *slot = Some(progress.clone());
    }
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
    let settings_used = settings.clone();
    let app2 = app.clone();
    std::thread::spawn(move || {
        let slot = slot; // released when this thread ends, however it ends
        // Always a fresh scan, on this thread: the card in this slot may have been swapped since
        // the preview (same drive letter, different card), and a scan is cheap next to the copy.
        let (items, left) = scan_roots(&app2.state::<AppState>(), &root, true);
        let stop = |why: String| {
            let _ = ImportDoneEvent(failed(&root, why)).emit(&app2);
        };
        if items.is_empty() {
            drop(slot);
            return stop(card_gone(&root).unwrap_or_else(|| "There's nothing on the card to import any more. Insert it again.".into()));
        }
        let left_out = left_out_of(&accepted);
        let groups = leftover_groups(&left, &accepted.into_iter().collect());
        let first = roots_of(&root).into_iter().next().unwrap_or(root.clone());
        let plan = match plan::build_from_items(&first, items.clone(), &opts) {
            Ok(p) => p,
            Err(e) => {
                drop(slot);
                return stop(err(e).to_string());
            }
        };
        // Drives connected and big enough for everything that lands on each (J2-08, J2-09).
        if let Err(why) = plan.preflight() {
            drop(slot);
            return stop(why);
        }
        let streams = streams_of(&items, &plan.summary);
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
        let (days, photos, clips) = imported_days(&out.moves, &items, &settings_used);
        let verdict = verdict(&Facts {
            skipped: &out.skipped,
            pending: &out.untried,
            failures: &out.failures,
            after: Some(verify),
            leftovers: &groups,
            found: items.len(),
            streams,
            left_out: &left_out,
        });
        // D8: an import that ends while you're in another app asks for attention (taskbar flash, Dock bounce).
        if let Some(w) = app2.get_webview_window("main")
            && !w.is_focused().unwrap_or(true)
        {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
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
            verdict,
            days,
            photos,
            clips,
        })
        .emit(&app2);
    });
    Ok(())
}

/// Save an import's list of failed files where the user picks.
#[tauri::command]
#[specta::specta]
pub(crate) async fn save_import_log(app: AppHandle, text: String) -> Res<Option<String>> {
    let picked = app.dialog().file().set_title("Save import log").set_file_name("Shotseer import log.txt").blocking_save_file();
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

/// Eject a card from the window (J2-10): every card of `root`, the way Finder / Explorer's Eject
/// does. Ok: what to tell the user. Err: why not, naming the app holding the card when the system
/// says (B1/M5), and what to do.
#[tauri::command]
#[specta::specta]
pub(crate) async fn eject_card(app: AppHandle, root: String) -> Res<String> {
    let root = PathBuf::from(root);
    if copying(&app) {
        return Err("Wait for the import to finish (or cancel it) before ejecting the card.".into());
    }
    let label = card_info(&root).label;
    tauri::async_runtime::spawn_blocking(move || {
        let refusals: Vec<EjectRefused> = roots_of(&root).iter().filter_map(|r| eject(r).err()).collect();
        match refusals.first() {
            None => Ok(format!("{label} ejected. You can take it out.")),
            Some(r) => Err(eject_refused(cfg!(target_os = "macos"), &label, r.holder.as_deref()).into()),
        }
    })
    .await
    .map_err(err)?
}

/// Why Eject didn't work, and what to do (the import's own note is [`eject_note`]).
pub(crate) fn eject_refused(macos: bool, label: &str, holder: Option<&str>) -> String {
    if macos {
        let who = holder.map(|h| format!("{h} is using it")).unwrap_or_else(|| "another app is using it".into());
        format!("macOS couldn't eject {label} because {who}. Quit that app or wait a moment, then try again (or eject it in Finder).")
    } else if cfg!(windows) {
        let who = holder.map(|h| format!("{h} still has it open")).unwrap_or_else(|| "another program still has it open".into());
        format!("Windows couldn't eject {label} because {who}. Close it, then try again.")
    } else {
        let who = holder.map(|h| format!("{h} is using it")).unwrap_or_else(|| "another program is using it".into());
        format!("{label} couldn't be ejected because {who}. Close it, then try again (or eject it in your file manager).")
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
            "Windows couldn't eject the card because another program still has it open. Everything is copied and verified, and Shotseer only reads cards, so it's safe to pull out."
        );
    }
}
