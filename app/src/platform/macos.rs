//! macOS: the menu bar and ejecting cards.

use crate::prelude::*;

/// Eject the volume at `root` the way Finder does.
pub(crate) fn eject_volume(root: &Path) -> bool {
    std::process::Command::new("diskutil").arg("eject").arg(root).status().is_ok_and(|s| s.success())
}

pub(crate) fn unregister_explorer_menu() {}

/// The Mac menu bar: only the standard menus every Mac app has (About/Hide/Quit, Edit for ⌘C/⌘V
/// in text fields, Window). Siftshot's own actions live in one place: the menu bar icon's menu
/// (see `tray`). ⌘, and the thumbnail-size keys are handled by the window itself.
pub(crate) fn mac_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{AboutMetadata, MenuBuilder, SubmenuBuilder};
    let about = AboutMetadata { comments: Some("Import camera cards, sift and keep your photos.".into()), ..Default::default() };
    let siftshot = SubmenuBuilder::new(app, "Siftshot")
        .about(Some(about))
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().fullscreen().separator().close_window().build()?;
    let menu = MenuBuilder::new(app).items(&[&siftshot, &edit, &window]).build()?;
    app.set_menu(menu)?;
    Ok(())
}
