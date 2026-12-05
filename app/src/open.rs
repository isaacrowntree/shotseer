//! Opening files, folders and shotseer:// links from Explorer, Finder and the command line.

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

// ---------- open from Explorer / shotseer:// links ----------

/// Where a link lands: the photo's day (the grid), the photo in the loupe (a file's default), or the
/// photo in Edit. `shotseer://open?path=…&view=edit`: an agent or a test goes straight to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub(crate) enum OpenView {
    Grid,
    Loupe,
    Edit,
}

/// A path to open from outside, and where to land (None: a file in the loupe, a folder as its day).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub(crate) struct OpenRequest {
    pub(crate) path: String,
    pub(crate) view: Option<OpenView>,
}

/// `D:\x\DSC1.ARW`, `"D:\x"`, or `shotseer://open?path=D%3A%5Cx%5CDSC1.ARW[&view=edit]` → a path that
/// exists, and the view a link asked for.
pub(crate) fn resolve_open(arg: &str) -> Option<(PathBuf, Option<OpenView>)> {
    let arg = arg.trim().trim_matches('"');
    if let Some(rest) = arg.strip_prefix("shotseer:") {
        let rest = rest.trim_start_matches('/');
        let query = rest.split_once('?').map(|(_, q)| q);
        let param = |k: &str| query.and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=')));
        let raw = param("path").unwrap_or_else(|| rest.strip_prefix("open/").unwrap_or(rest));
        let s = percent_encoding::percent_decode_str(&raw.replace('+', " ")).decode_utf8_lossy().into_owned();
        let view = match param("view") {
            Some("grid") => Some(OpenView::Grid),
            Some("loupe") => Some(OpenView::Loupe),
            Some("edit") => Some(OpenView::Edit),
            _ => None,
        };
        // A web page can fire shotseer:// links: never let one point at a network share (touching
        // \\server\share makes Windows send the user's credentials to that server).
        let p = local_path(&s)?;
        return p.exists().then_some((p, view));
    }
    let p = PathBuf::from(arg);
    (!arg.starts_with('-') && p.exists()).then_some((p, None))
}

/// Hand a path to the UI: stored (for a UI that isn't listening yet, which collects it with
/// `take_pending_open`) and announced with "open-path" (a listening UI answers with `ack_open`,
/// so the stored copy is never opened a second time or replayed on reload).
pub(crate) fn request_open(app: &AppHandle, p: PathBuf, view: Option<OpenView>) {
    let r = OpenRequest { path: p.display().to_string(), view };
    *app.state::<AppState>().pending_open.lock().unwrap_or_else(|p| p.into_inner()) = Some(r.clone());
    show_main(app);
    let _ = OpenPathEvent(r).emit(app);
}

#[tauri::command]
#[specta::specta]
pub(crate) fn take_pending_open(state: State<AppState>) -> Option<OpenRequest> {
    state.pending_open.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// The UI opened `path` from an "open-path" event: it's no longer pending.
#[tauri::command]
#[specta::specta]
pub(crate) fn ack_open(state: State<AppState>, path: String) {
    let mut pending = state.pending_open.lock().unwrap_or_else(|p| p.into_inner());
    if pending.as_ref().is_some_and(|r| r.path == path) {
        *pending = None;
    }
}

// ---------- Open in Lightroom Classic / LightCraft (ADR 0019) ----------

/// The editors installed on this computer (the photo menu offers "Open in …" for each).
#[tauri::command]
#[specta::specta]
pub(crate) async fn installed_editors() -> Vec<shotseer::editors::Installed> {
    tauri::async_runtime::spawn_blocking(shotseer::editors::installed).await.unwrap_or_default()
}

/// Hand the selection's files to an editor (the RAWs: what Lightroom and LightCraft develop, with their sidecars).
#[tauri::command]
#[specta::specta]
pub(crate) async fn open_in_editor(editor: shotseer::editors::Editor, paths: Vec<String>) -> Res<()> {
    let files: Vec<PathBuf> = paths.iter().filter_map(|p| local_path(p)).collect();
    tauri::async_runtime::spawn_blocking(move || shotseer::editors::open(editor, &files).map_err(err)).await.map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_its_view() {
        let dir = std::env::temp_dir();
        let enc = percent_encoding::utf8_percent_encode(&dir.display().to_string(), percent_encoding::NON_ALPHANUMERIC).to_string();
        let open = |q: &str| resolve_open(&format!("shotseer://open?path={enc}{q}")).map(|(_, v)| v);
        assert_eq!(open(""), Some(None));
        assert_eq!(open("&view=edit"), Some(Some(OpenView::Edit)));
        assert_eq!(open("&view=grid"), Some(Some(OpenView::Grid)));
        assert_eq!(open("&view=nonsense"), Some(None));
        // `view` before `path`, and a key that only starts with "path" isn't the path.
        let r = resolve_open(&format!("shotseer://open?view=loupe&paths=x&path={enc}"));
        assert_eq!(r.map(|(_, v)| v), Some(Some(OpenView::Loupe)));
        assert_eq!(resolve_open(&format!("{}", dir.display())).map(|(_, v)| v), Some(None));
    }
}
