//! Lens detection and correction for the UI (`shotseer::lens`, ADR 0016).

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! lens_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            lens::lens_report,
            lens::lens_correction,
            lens::library_lenses,
            lens::person_matte,
            lens::skin_mask,
        ] $($rest)*)
    };
}
pub(crate) use lens_commands;

/// The photo's lens and what shotseer does about it: the info panel's lens line.
#[tauri::command]
#[specta::specta]
pub(crate) async fn lens_report(path: String) -> Option<shotseer::lens::Report> {
    tauri::async_runtime::spawn_blocking(move || local_path(&path).and_then(|p| shotseer::lens::report(&p))).await.ok().flatten()
}

/// The correction table for the WebGL preview (`lib/glens.ts`), laid out on the picture the
/// preview shows (`width` × `height`); null when there is nothing to correct.
#[tauri::command]
#[specta::specta]
pub(crate) async fn lens_correction(
    path: String,
    width: u32,
    height: u32,
    profile: Option<shotseer::develop::Profile>,
) -> Option<shotseer::lens::model::Correction> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path)?;
        // "Camera JPEG" (ADR 0028) shows the camera's picture, corrected as one.
        let developed = shotseer::rawdev::develops(&p) && profile != Some(shotseer::develop::Profile::CameraJpeg);
        (width > 0 && height > 0)
            .then(|| shotseer::lens::correction(&p, width as f64 / height as f64, width.max(height), developed))
            .flatten()
    })
    .await
    .ok()
    .flatten()
}

/// Every lens a library (or folder) was shot with, most used first.
#[tauri::command]
#[specta::specta]
pub(crate) async fn library_lenses(root: String) -> Vec<shotseer::lens::LensUse> {
    tauri::async_runtime::spawn_blocking(move || local_path(&root).map(|p| shotseer::lens::library_lenses(&p)).unwrap_or_default())
        .await
        .unwrap_or_default()
}

/// The photo's person matte for the WebGL preview of a mask that follows the people
/// (`develop::matte`, stream AUTOFACE), over the people the edit's mask lifts (`people`: its
/// `Mask::people`, stream AUTOFIX; empty: everyone); null where Vision doesn't run or finds no one.
#[tauri::command]
#[specta::specta]
pub(crate) async fn person_matte(
    path: String,
    people: Vec<shotseer::develop::people::PersonRole>,
) -> Option<shotseer::develop::matte::Wire> {
    tauri::async_runtime::spawn_blocking(move || local_path(&path).and_then(|p| shotseer::develop::matte::wire(&p, &people)))
        .await
        .ok()
        .flatten()
}

/// The photo's facial-skin map for the GPU preview of the Face retouch (`develop::skin`, ADR 0032);
/// null where no face engine runs or no face is found (the retouch then does nothing, as in exports).
#[tauri::command]
#[specta::specta]
pub(crate) async fn skin_mask(path: String) -> Option<shotseer::develop::skin::SkinWire> {
    tauri::async_runtime::spawn_blocking(move || local_path(&path).and_then(|p| shotseer::develop::skin::wire(&p))).await.ok().flatten()
}
