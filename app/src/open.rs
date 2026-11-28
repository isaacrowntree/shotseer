//! Opening files, folders and siftshot:// links from Explorer, Finder and the command line.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! open_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            open::take_pending_open,
            open::ack_open,
            open::installed_editors,
            open::open_in_editor,
        ] $($rest)*)
    };
}
pub(crate) use open_commands;

// ---------- open from Explorer / siftshot:// links ----------

/// `D:\x\DSC1.ARW`, `"D:\x"`, or `siftshot://open?path=D%3A%5Cx%5CDSC1.ARW` → a path that exists.
pub(crate) fn resolve_open(arg: &str) -> Option<PathBuf> {
    let arg = arg.trim().trim_matches('"');
    if let Some(rest) = arg.strip_prefix("siftshot:") {
        let rest = rest.trim_start_matches('/');
        let raw = rest
            .split_once('?')
            .and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix("path=")))
            .unwrap_or_else(|| rest.strip_prefix("open/").unwrap_or(rest));
        let s = percent_encoding::percent_decode_str(&raw.replace('+', " ")).decode_utf8_lossy().into_owned();
        // A web page can fire siftshot:// links: never let one point at a network share (touching
        // \\server\share makes Windows send the user's credentials to that server).
        let p = local_path(&s)?;
        return p.exists().then_some(p);
    }
    let p = PathBuf::from(arg);
    (!arg.starts_with('-') && p.exists()).then_some(p)
}

/// Hand a path to the UI: stored (for a UI that isn't listening yet, which collects it with
/// `take_pending_open`) and announced with "open-path" (a listening UI answers with `ack_open`,
/// so the stored copy is never opened a second time or replayed on reload).
pub(crate) fn request_open(app: &AppHandle, p: PathBuf) {
    let s = p.display().to_string();
    *app.state::<AppState>().pending_open.lock().unwrap_or_else(|p| p.into_inner()) = Some(s.clone());
    show_main(app);
    let _ = OpenPathEvent(s).emit(app);
}

#[tauri::command]
#[specta::specta]
pub(crate) fn take_pending_open(state: State<AppState>) -> Option<String> {
    state.pending_open.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// The UI opened `path` from an "open-path" event: it's no longer pending.
#[tauri::command]
#[specta::specta]
pub(crate) fn ack_open(state: State<AppState>, path: String) {
    let mut pending = state.pending_open.lock().unwrap_or_else(|p| p.into_inner());
    if pending.as_deref() == Some(path.as_str()) {
        *pending = None;
    }
}

// ---------- Open in Lightroom Classic / LightCraft (ADR 0019) ----------

/// The editors installed on this computer (the photo menu offers "Open in …" for each).
#[tauri::command]
#[specta::specta]
pub(crate) async fn installed_editors() -> Vec<siftshot::editors::Installed> {
    tauri::async_runtime::spawn_blocking(siftshot::editors::installed).await.unwrap_or_default()
}

/// Hand the selection's files to an editor (the RAWs: what Lightroom and LightCraft develop, with their sidecars).
#[tauri::command]
#[specta::specta]
pub(crate) async fn open_in_editor(editor: siftshot::editors::Editor, paths: Vec<String>) -> Res<()> {
    let files: Vec<PathBuf> = paths.iter().filter_map(|p| local_path(p)).collect();
    tauri::async_runtime::spawn_blocking(move || siftshot::editors::open(editor, &files).map_err(err)).await.map_err(err)?
}
