//! Updates and components (ffmpeg, AI runtime, model) as the UI sees them.

use crate::prelude::*;

// ---------- updates: the app (Velopack) and its components ----------

#[derive(Serialize)]
pub(crate) struct UpdatesDto {
    pub(crate) app: update::AppUpdate,
    pub(crate) components: Vec<siftshot::components::Status>,
}

#[tauri::command]
pub(crate) async fn updates_check() -> Res<UpdatesDto> {
    tauri::async_runtime::spawn_blocking(|| UpdatesDto { app: update::check_app().0, components: siftshot::components::check() })
        .await
        .map_err(err)
}

#[tauri::command]
pub(crate) fn app_update_install(app: AppHandle) -> Res<()> {
    std::thread::spawn(move || {
        if let Err(e) = update::install_app(&app) {
            let _ = app.emit("app-update-error", e);
        }
    });
    Ok(())
}

// ---------- components (ffmpeg, AI runtime, model) ----------

#[tauri::command]
pub(crate) async fn components_check() -> Res<Vec<siftshot::components::Status>> {
    tauri::async_runtime::spawn_blocking(siftshot::components::check).await.map_err(err)
}

#[derive(Serialize, Clone)]
pub(crate) struct ComponentProgress {
    pub(crate) id: String,
    pub(crate) got: u64,
    pub(crate) total: u64,
    pub(crate) what: String,
}

#[derive(Serialize, Clone)]
pub(crate) struct ComponentsDone {
    pub(crate) installed: Vec<String>,
    pub(crate) error: Option<String>,
    /// The AI runtime changed after it was already loaded: a restart picks it up.
    pub(crate) restart: bool,
}

#[tauri::command]
pub(crate) fn components_install(app: AppHandle) -> Res<()> {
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
pub(crate) fn restart_app(app: AppHandle) {
    app.restart();
}
