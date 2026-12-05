//! Updates and components (ffmpeg, AI runtime, model) as the UI sees them.
//!
//! stream ONBOARD: pick which components to install, install in the background (the sheet can
//! close), Cancel, Reinstall / Remove per row, "Later" remembered instead of asking at every start.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! updates_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            updates::components_check,
            updates::updates_check,
            updates::updates_pending,
            updates::app_update_install,
            updates::components_install,
            updates::components_cancel,
            updates::components_remove,
            updates::components_later,
            updates::restart_app,
        ] $($rest)*)
    };
}
use std::sync::atomic::AtomicBool;
pub(crate) use updates_commands;

// ---------- updates: the app (Velopack) and its components ----------

#[tauri::command]
#[specta::specta]
pub(crate) async fn updates_check(app: AppHandle) -> Res<UpdatesDto> {
    let dto = tauri::async_runtime::spawn_blocking(|| UpdatesDto { app: update::check_app().0, components: shotseer::components::check() })
        .await
        .map_err(err)?;
    update::record_check(&dto.app, &dto.components);
    crate::tray::refresh_tray(&app);
    Ok(dto)
}

/// What the last check found waiting (kept between checks: the sidebar and tray badge, J12-02).
#[tauri::command]
#[specta::specta]
pub(crate) fn updates_pending() -> Available {
    update::pending()
}

/// An import or merge is running: updating or restarting now would cut it off.
fn busy(state: &AppState) -> Res<()> {
    if state.progress.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
        return Err("An import or merge is running. Restart once it has finished.".into());
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub(crate) fn app_update_install(app: AppHandle, state: State<AppState>) -> Res<()> {
    busy(&state)?;
    std::thread::spawn(move || {
        if let Err(e) = update::install_app(&app) {
            let _ = AppUpdateErrorEvent(e).emit(&app);
        }
    });
    Ok(())
}

// ---------- components (ffmpeg, AI runtime, model) ----------

#[tauri::command]
#[specta::specta]
pub(crate) async fn components_check() -> Res<Vec<shotseer::components::Status>> {
    tauri::async_runtime::spawn_blocking(shotseer::components::check).await.map_err(err)
}

/// The install running now: its Cancel flag (None when idle).
static INSTALLING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// Install the components `ids` names (None: everything missing or out of date), in the background:
/// progress arrives as `components-progress`, the end as `components-done`. A picked row that's up to
/// date is downloaded again (Reinstall).
#[tauri::command]
#[specta::specta]
pub(crate) fn components_install(app: AppHandle, ids: Option<Vec<String>>) -> Res<()> {
    let cancel = {
        let mut cur = INSTALLING.lock().unwrap_or_else(|p| p.into_inner());
        if cur.is_some() {
            return Err("Shotseer is already installing components.".into());
        }
        let c = Arc::new(AtomicBool::new(false));
        *cur = Some(c.clone());
        c
    };
    std::thread::spawn(move || {
        let rows = shotseer::components::check();
        let ctl = shotseer::components::Ctl { cancel: cancel.clone(), ..Default::default() };
        let mut last = std::time::Instant::now();
        let r = shotseer::components::install_with(&rows, ids.as_deref(), &ctl, &mut |id, got, total, what| {
            if !what.is_empty() || last.elapsed().as_millis() > 200 {
                last = std::time::Instant::now();
                let _ = ComponentsProgressEvent(ComponentProgress { id: id.into(), got, total, what: what.into() }).emit(&app);
            }
        });
        *INSTALLING.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let cancelled = r.problems.iter().any(|(_, p)| p.kind == ProblemKind::Cancelled);
        let title = |id: &str| rows.iter().find(|s| s.id == id).map_or(id.to_string(), |s| s.title.to_string());
        let problems: Vec<ComponentProblem> =
            r.problems.iter().map(|(id, p)| ComponentProblem { id: id.clone(), title: title(id), problem: p.clone() }).collect();
        let error = (!problems.is_empty()).then(|| {
            problems.iter().map(|p| format!("{}: {} {}", p.title, p.problem.sentence, p.problem.todo)).collect::<Vec<_>>().join("\n")
        });
        // Downloaded but still in use (Windows locks a loaded ONNX Runtime): swapped in at the next
        // start. Or swapped in, but the old runtime is already loaded in this process.
        let restart = !r.restart.is_empty()
            || (shotseer::ml::runtime_loaded()
                && r.installed.iter().any(|i| i == shotseer::components::RUNTIME || i == shotseer::components::MODEL));
        let installed = r.installed;
        if !installed.is_empty() && !restart {
            spawn_indexer(app.clone());
        }
        // What's installed now no longer waits (the badge clears without another check).
        let mut waiting = update::pending();
        waiting.components.retain(|t| !installed.iter().any(|i| title(i) == *t));
        update::record_pending(&waiting);
        crate::tray::refresh_tray(&app);
        let _ = ComponentsDoneEvent(ComponentsDone { installed, error, problems, cancelled, restart }).emit(&app);
    });
    Ok(())
}

/// Stop the install in progress: the download stops within a moment; what was installed stays.
#[tauri::command]
#[specta::specta]
pub(crate) fn components_cancel() {
    if let Some(c) = INSTALLING.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        c.store(true, Ordering::SeqCst);
    }
}

/// Remove a downloaded component (it's offered again; the features that need it switch off).
#[tauri::command]
#[specta::specta]
pub(crate) async fn components_remove(id: String) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || shotseer::components::remove(&id).map_err(err)).await.map_err(err)?
}

// ---------- "Later": the startup offer is made once (J1-06, J12-07) ----------

fn later_file() -> PathBuf {
    shotseer::components::root().with_file_name("components-later")
}

/// The user put the optional downloads off: they're offered again only where a feature needs one
/// (the search box, a clip that won't play) or from Settings › Updates & components.
#[tauri::command]
#[specta::specta]
pub(crate) fn components_later() {
    put_off(&later_file());
}

fn put_off(f: &Path) {
    let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::write(f, chrono::Local::now().to_rfc3339());
}

/// Offer the downloads at startup? Only while something's missing and the user hasn't said Later.
pub(crate) fn offer_components(missing: bool) -> bool {
    offer_in(&later_file(), missing)
}

fn offer_in(f: &Path, missing: bool) -> bool {
    missing && !f.exists()
}

#[tauri::command]
#[specta::specta]
pub(crate) fn restart_app(app: AppHandle, state: State<AppState>) -> Res<()> {
    busy(&state)?;
    app.restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// J1-06 / J12-07: "Later" is remembered; the offer doesn't come back at every start.
    #[test]
    fn later_is_remembered() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("components-later");
        assert!(offer_in(&f, true), "missing and never asked: offer");
        assert!(!offer_in(&f, false), "nothing missing: no offer");
        put_off(&f);
        assert!(!offer_in(&f, true), "put off: not offered again at startup");
    }
}
