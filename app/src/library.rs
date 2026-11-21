//! Browsing the library: years, days and the shots in a day; pick/reject flags.

use crate::prelude::*;

// ---------- commands: library ----------

#[tauri::command]
pub(crate) async fn library_days(root: String) -> Res<Vec<siftshot::browse::Day>> {
    tauri::async_runtime::spawn_blocking(move || siftshot::browse::days(Path::new(&root))).await.map_err(err)
}

#[tauri::command]
pub(crate) async fn library_day(path: String) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || siftshot::browse::shots_in(Path::new(&path))).await.map_err(err)
}

#[tauri::command]
pub(crate) fn set_flag(path: String, flag: Option<String>) -> Res<()> {
    siftshot::library::set_flag(Path::new(&path), flag.as_deref()).map_err(err)
}
