//! Handing photos to other apps (stream G, J5-03): the picture with its edit on the clipboard
//! (Ctrl/⌘+C, the context menu) and Share… (macOS: the system share sheet,
//! `NSSharingServicePicker`) and drag-out to Finder, File Explorer or another app (stream G2,
//! the `drag` crate: AppKit dragging sessions, OLE `DoDragDrop`, GTK drag and drop).

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! share_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            share::copy_image,
            share::share_files,
            share::drag_out,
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
        let img = shotseer::share::picture(Path::new(&path)).map_err(err)?;
        let (width, height) = img.dimensions();
        let buf = shotseer::preview::encode_jpeg(&img, 92).ok_or("Couldn't encode the picture")?;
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
    return crate::platform::share(&app, files).map_err(Problem::said);
    // Stream G2: the Windows share sheet (DataTransferManager), opened over the main window.
    #[cfg(windows)]
    return share_sheet(&app, files);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = app;
        Err("Share isn't available on this computer yet: Copy picture or Export instead".into())
    }
}

/// The Windows share sheet for `files`, over the main window (on its UI thread).
#[cfg(windows)]
fn share_sheet(app: &AppHandle, files: Vec<PathBuf>) -> Res<()> {
    let w = app.get_webview_window("main").ok_or("No window to share from")?;
    let hwnd = w.hwnd().map_err(err)?.0 as isize;
    let title = if files.len() == 1 {
        files[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    } else {
        format!("{} photos", files.len())
    };
    let (tx, rx) = std::sync::mpsc::channel();
    w.run_on_main_thread(move || {
        let _ = tx.send(shotseer::share_windows::share(hwnd, &title, &files).map_err(|e| e.to_string()));
    })
    .map_err(err)?;
    match rx.recv() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(Problem::said(format!("Couldn't open the share sheet ({e}): Copy picture or Export instead"))),
        Err(_) => Err("Couldn't open the share sheet".into()),
    }
}

/// Stream G2: drag photos and clips out of the window: their files as they are, or (Alt/⌥) the
/// pictures as they look (`shotseer::share::DragAs`). Called from the page's `dragstart` while the
/// mouse is held; the native drag starts on the main thread. Returns how many files it carries.
/// Where the platform can't start one, the error says what to use instead.
#[tauri::command]
#[specta::specta]
pub(crate) async fn drag_out(window: tauri::WebviewWindow, paths: Vec<String>, how: shotseer::share::DragAs) -> Res<usize> {
    let (files, icon) = tauri::async_runtime::spawn_blocking(move || -> Res<(Vec<PathBuf>, Vec<u8>)> {
        let shots: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).filter(|p| p.is_file()).collect();
        let files = match how {
            shotseer::share::DragAs::Originals => shotseer::share::drag_files(&shots),
            shotseer::share::DragAs::Edited => shotseer::share::drag_edited(&shots, &drag_dir()).map_err(err)?,
        };
        if files.is_empty() {
            return Err("Nothing to drag: the files aren't there any more".into());
        }
        Ok((files, drag_icon(&shots)))
    })
    .await
    .map_err(err)??;
    let n = files.len();
    if let Some(dir) = drag_test_file() {
        // UI test: what would be dragged, instead of an OS drag no test can drop anywhere.
        let list: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        std::fs::write(dir, list.join("\n")).map_err(err)?;
        return Ok(n);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let w = window.clone();
    window
        .run_on_main_thread(move || {
            let item = drag::DragItem::Files(files);
            let image = drag::Image::Raw(icon);
            let done = |_r: drag::DragResult, _at: drag::CursorPosition| {};
            #[cfg(target_os = "linux")]
            let r = match w.gtk_window() {
                Ok(g) => drag::start_drag(&g, item, image, done, drag::Options::default()).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            #[cfg(not(target_os = "linux"))]
            let r = drag::start_drag(&w, item, image, done, drag::Options::default()).map_err(|e| e.to_string());
            let _ = tx.send(r);
        })
        .map_err(err)?;
    match rx.recv() {
        Ok(Ok(())) => Ok(n),
        Ok(Err(e)) => Err(Problem::said(format!("Couldn't drag out of Shotseer here ({e}): use Copy path or {} instead", reveal_words()))),
        Err(_) => Err("Couldn't drag out of Shotseer here".into()),
    }
}

fn reveal_words() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in File Explorer"
    } else {
        "Show in folder"
    }
}

/// UI test hook (only under `SHOTSEER_TEST_INSTANCE`): `SHOTSEER_TEST_DRAG=<file>` gets the dragged
/// files' paths, one per line, and no OS drag starts.
fn drag_test_file() -> Option<PathBuf> {
    std::env::var_os("SHOTSEER_TEST_INSTANCE")?;
    std::env::var_os("SHOTSEER_TEST_DRAG").map(PathBuf::from)
}

/// Where pictures made for a drag go: a temp folder per drag (the receiving app may read them
/// after the drop); folders from earlier days are removed.
fn drag_dir() -> PathBuf {
    let root = std::env::temp_dir().join("shotseer-drag");
    let day = Duration::from_secs(24 * 3600);
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > day) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    root.join(uuid::Uuid::new_v4().to_string())
}

/// The picture under the cursor while dragging: the first shot, small (the app's icon if it can't be read).
fn drag_icon(shots: &[PathBuf]) -> Vec<u8> {
    shots
        .first()
        .and_then(|p| shotseer::preview::decode(p, 160))
        .and_then(|img| {
            let mut out = std::io::Cursor::new(vec![]);
            img.write_to(&mut out, image::ImageFormat::Png).ok()?;
            Some(out.into_inner())
        })
        .unwrap_or_else(|| include_bytes!("../icons/128x128.png").to_vec())
}
