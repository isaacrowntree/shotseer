//! Updates and components (ffmpeg, AI runtime, model) as the UI sees them.

use crate::prelude::*;

// ---------- updates: the app (Velopack) and its components ----------

#[tauri::command]
#[specta::specta]
pub(crate) async fn updates_check() -> Res<UpdatesDto> {
    tauri::async_runtime::spawn_blocking(|| UpdatesDto { app: update::check_app().0, components: siftshot::components::check() })
        .await
        .map_err(err)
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
pub(crate) async fn components_check() -> Res<Vec<siftshot::components::Status>> {
    tauri::async_runtime::spawn_blocking(siftshot::components::check).await.map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn components_install(app: AppHandle) -> Res<()> {
    std::thread::spawn(move || {
        let rows = siftshot::components::check();
        let mut last = std::time::Instant::now();
        let r = siftshot::components::install(&rows, &mut |id, got, total, what| {
            if !what.is_empty() || last.elapsed().as_millis() > 200 {
                last = std::time::Instant::now();
                let _ = ComponentsProgressEvent(ComponentProgress { id: id.into(), got, total, what: what.into() }).emit(&app);
            }
        });
        let error = (!r.errors.is_empty()).then(|| r.errors.join("\n"));
        // Downloaded but still in use (Windows locks a loaded ONNX Runtime): swapped in at the next
        // start. Or swapped in, but the old runtime is already loaded in this process.
        let restart = !r.restart.is_empty()
            || (siftshot::ml::runtime_loaded()
                && r.installed.iter().any(|i| i == siftshot::components::RUNTIME || i == siftshot::components::MODEL));
        let installed = r.installed;
        if !installed.is_empty() && !restart {
            spawn_indexer(app.clone());
        }
        let _ = ComponentsDoneEvent(ComponentsDone { installed, error, restart }).emit(&app);
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub(crate) fn restart_app(app: AppHandle, state: State<AppState>) -> Res<()> {
    busy(&state)?;
    app.restart();
}
