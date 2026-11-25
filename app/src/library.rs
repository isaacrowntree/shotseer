//! Browsing the library: years, days and the shots in a day; pick/reject flags, stars and colour labels.

use crate::prelude::*;

// ---------- commands: library ----------

#[tauri::command]
#[specta::specta]
pub(crate) async fn library_days(root: String) -> Res<Vec<siftshot::browse::Day>> {
    tauri::async_runtime::spawn_blocking(move || siftshot::browse::days(Path::new(&root))).await.map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn library_day(path: String) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || siftshot::browse::shots_in(Path::new(&path))).await.map_err(err)
}

// ---------- ordered writes ----------

/// Commands whose writes must land in the order they were made (a flag toggled twice, two quick
/// edits of one photo). Tauri runs plain commands on the main thread (a slow disk would freeze
/// the window) and async ones in no fixed order, so these run on one writer thread, in arrival
/// order; each still answers its own call, errors included.
const ORDERED: &[&str] = &["set_flag", "set_rating", "set_label", "save_edit"];

/// Wrap the app's command handler so [`ORDERED`] commands go through the writer thread.
pub(crate) fn serial_writes<F>(handler: F) -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static
where
    F: Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let (tx, rx) = std::sync::mpsc::channel::<tauri::ipc::Invoke<tauri::Wry>>();
    let writer = handler.clone();
    let spawned = std::thread::Builder::new().name("writer".into()).spawn(move || {
        for invoke in rx {
            // A panic costs that one write, never the writer (and so every later write).
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| writer(invoke)));
        }
    });
    let tx = spawned.is_ok().then_some(tx);
    move |invoke| match &tx {
        Some(tx) if ORDERED.contains(&invoke.message.command()) => match tx.send(invoke) {
            Ok(()) => true,
            Err(back) => handler(back.0),
        },
        _ => handler(invoke),
    }
}

/// Runs on the writer thread (see [`serial_writes`]).
#[tauri::command]
#[specta::specta]
pub(crate) fn set_flag(path: String, flag: Option<String>) -> Res<()> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    siftshot::library::set_flag(&p, flag.as_deref()).map_err(err)
}

/// 0–5 stars (0 removes them). Runs on the writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn set_rating(path: String, stars: u8) -> Res<()> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    siftshot::library::set_rating(&p, stars).map_err(err)
}

/// A Lightroom colour label ("Red" … "Purple") or none. Runs on the writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn set_label(path: String, label: Option<String>) -> Res<()> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    siftshot::library::set_label(&p, label.as_deref()).map_err(err)
}
