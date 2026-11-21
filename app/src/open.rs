//! Opening files, folders and siftshot:// links from Explorer, Finder and the command line.

use crate::prelude::*;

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
        let p = PathBuf::from(percent_encoding::percent_decode_str(&raw.replace('+', " ")).decode_utf8_lossy().into_owned());
        // A web page can fire siftshot:// links: never let one point at a network share (touching
        // \\server\share makes Windows send the user's credentials to that server).
        let s = p.to_string_lossy();
        if s.starts_with("\\\\") || s.starts_with("//") || !p.is_absolute() {
            return None;
        }
        return p.exists().then_some(p);
    }
    let p = PathBuf::from(arg);
    (!arg.starts_with('-') && p.exists()).then_some(p)
}

pub(crate) fn request_open(app: &AppHandle, p: PathBuf) {
    let s = p.display().to_string();
    *app.state::<AppState>().pending_open.lock().unwrap_or_else(|p| p.into_inner()) = Some(s.clone());
    show_main(app);
    let _ = app.emit("open-path", s);
}

#[tauri::command]
pub(crate) fn take_pending_open(state: State<AppState>) -> Option<String> {
    state.pending_open.lock().unwrap_or_else(|p| p.into_inner()).take()
}
