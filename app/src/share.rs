//! Handing photos to other apps (stream G, J5-03): the picture with its edit on the clipboard
//! (Ctrl/⌘+C, the context menu) and Share… (macOS: the system share sheet,
//! `NSSharingServicePicker`).

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! share_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            share::copy_image,
            share::share_files,
        ] $($rest)*)
    };
}
pub(crate) use share_commands;

/// The picture to copy, rendered here and handed to the page, which puts it on the clipboard (the
/// web Clipboard API works the same in WebView2, WKWebView and WebKitGTK, with no native code).
#[derive(Serialize, specta::Type)]
pub(crate) struct Copied {
    width: u32,
    height: u32,
    /// `data:image/jpeg;base64,…` (the page converts it to PNG, which every app pastes).
    url: String,
}

/// The photo as it looks with its edit (crop, straighten, light and colour), for the clipboard.
#[tauri::command]
#[specta::specta]
pub(crate) async fn copy_image(path: String) -> Res<Copied> {
    tauri::async_runtime::spawn_blocking(move || {
        let img = siftshot::share::picture(Path::new(&path)).map_err(err)?;
        let (width, height) = img.dimensions();
        let buf = siftshot::preview::encode_jpeg(&img, 92).ok_or("Couldn't encode the picture")?;
        use base64::Engine as _;
        Ok(Copied { width, height, url: format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(buf)) })
    })
    .await
    .map_err(err)?
}

/// Share files with the system's share sheet (macOS); elsewhere the menu doesn't offer it.
#[tauri::command]
#[specta::specta]
pub(crate) fn share_files(app: AppHandle, files: Vec<String>) -> Res<()> {
    let files: Vec<PathBuf> = files.into_iter().map(PathBuf::from).filter(|p| p.is_file()).collect();
    if files.is_empty() {
        return Err("Nothing to share: the files aren't there any more".into());
    }
    #[cfg(target_os = "macos")]
    return crate::platform::share(&app, files);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err("Share isn't available on this computer yet: Copy picture or Export instead".into())
    }
}
