//! Develop: previews of edits, saving them, auto-straighten, export.

use crate::prelude::*;

// ---------- develop ----------

pub(crate) static DEV_CACHE: std::sync::Mutex<Option<(String, image::RgbImage)>> = std::sync::Mutex::new(None);

/// Render an edit for the live preview (decoded once per photo, ~1600 px), as a data URL.
#[tauri::command]
pub(crate) async fn develop_preview(path: String, edit: siftshot::develop::Edit, max: u32) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let src = {
            let mut c = DEV_CACHE.lock().unwrap_or_else(|p| p.into_inner());
            match c.as_ref() {
                Some((p, img)) if *p == path => img.clone(),
                _ => {
                    let img = siftshot::preview::decode(Path::new(&path), max.clamp(400, 2400)).ok_or("Couldn't read this photo")?;
                    *c = Some((path.clone(), img.clone()));
                    img
                }
            }
        };
        let mut out = siftshot::develop::geometry(&src, &edit);
        siftshot::develop::tone(&mut out, &edit);
        let buf = siftshot::preview::encode_jpeg(&out, 88).ok_or("Couldn't encode the preview")?;
        use base64::Engine as _;
        Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(buf)))
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub(crate) async fn get_edit(path: String) -> siftshot::develop::Edit {
    tauri::async_runtime::spawn_blocking(move || siftshot::develop::edit_for(Path::new(&path))).await.unwrap_or_default()
}

// set_flag and save_edit stay synchronous on purpose: they're small writes whose order matters
// (two quick edits must land in the order made).

#[tauri::command]
pub(crate) fn save_edit(path: String, edit: siftshot::develop::Edit) -> Res<()> {
    siftshot::develop::save_edit(Path::new(&path), &edit).map_err(err)
}

#[tauri::command]
pub(crate) async fn auto_straighten(path: String) -> Option<f32> {
    tauri::async_runtime::spawn_blocking(move || siftshot::develop::auto_straighten(Path::new(&path))).await.ok().flatten()
}

/// Export edited photos as JPEGs into Exports/{year}/{the library day's folder name}/.
#[tauri::command]
pub(crate) async fn export_photos(app: AppHandle, paths: Vec<String>, quality: u8) -> Res<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let mut out = vec![];
        for (i, p) in paths.iter().enumerate() {
            let p = PathBuf::from(p);
            let root = siftshot::library::root_of(&p).ok_or("This photo isn't in a siftshot library")?;
            let exports_root = s.exports.clone().unwrap_or_else(|| root.parent().unwrap_or(&root).join("Exports"));
            let day = p.parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let year = day.get(..4).filter(|y| y.chars().all(|c| c.is_ascii_digit())).unwrap_or("Undated").to_string();
            let dest = exports_root.join(&year).join(&day);
            let edit = siftshot::develop::edit_for(&p);
            let written = siftshot::develop::export(&p, &edit, &dest, quality, None).map_err(err)?;
            let taken = siftshot::media::read_meta(&p).and_then(|m| m.taken);
            let _ = siftshot::picks::append_record(&root, &written, &p, &format!("{year}/{day}"), taken);
            let _ = app.emit("export-progress", (i + 1, paths.len()));
            out.push(written.display().to_string());
        }
        Ok(out)
    })
    .await
    .map_err(err)?
}
