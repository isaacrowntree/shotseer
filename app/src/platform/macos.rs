//! macOS: the menu bar and ejecting cards.

use crate::prelude::*;

/// Eject the volume at `root` the way Finder does.
pub(crate) fn eject_volume(root: &Path) -> bool {
    std::process::Command::new("diskutil").arg("eject").arg(root).status().is_ok_and(|s| s.success())
}

pub(crate) fn unregister_explorer_menu() {}

/// The Mac menu bar, Chrome-style: full menus that do real things while Siftshot is the active app.
/// The menu bar icon (`tray`) stays minimal (open, cards, quit) so nothing lives in two places.
/// Items that act in the UI reach it as a "menu" event with the item's id.
pub(crate) fn mac_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{AboutMetadata, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let item = |id: &str, label: &str, key: &str| MenuItemBuilder::with_id(id, label).accelerator(key).build(app);
    let plain = |id: &str, label: &str| MenuItemBuilder::with_id(id, label).build(app);
    let about = AboutMetadata { comments: Some("Import camera cards, sift and keep your photos.".into()), ..Default::default() };
    let siftshot = SubmenuBuilder::new(app, "Siftshot")
        .about(Some(about))
        .item(&plain("updates", "Check for Updates…")?)
        .separator()
        .item(&item("settings", "Settings…", "Cmd+,")?)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .quit()
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&item("import", "Import from Card…", "Cmd+I")?)
        .item(&item("open-folder", "Open Folder…", "Cmd+O")?)
        .separator()
        .item(&item("sync", "Main Library & Travel…", "Shift+Cmd+S")?)
        .separator()
        .close_window()
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&item("view-photos", "Photos", "Cmd+1")?)
        .item(&item("view-videos", "Videos", "Cmd+2")?)
        .separator()
        .item(&item("bigger", "Bigger Thumbnails", "Cmd+=")?)
        .item(&item("smaller", "Smaller Thumbnails", "Cmd+-")?)
        .separator()
        .fullscreen()
        .build()?;
    let go = SubmenuBuilder::new(app, "Go").item(&item("back", "Back", "Cmd+[")?).item(&item("forward", "Forward", "Cmd+]")?).build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().separator().close_window().build()?;
    let help = SubmenuBuilder::new(app, "Help").build()?; // macOS adds its menu search here
    let menu = MenuBuilder::new(app).items(&[&siftshot, &file, &edit, &view, &go, &window, &help]).build()?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        let id = e.id().as_ref();
        const UI: &[&str] =
            &["settings", "updates", "import", "open-folder", "sync", "view-photos", "view-videos", "bigger", "smaller", "back", "forward"];
        if UI.contains(&id) {
            show_main(app);
            let _ = app.emit("menu", id.to_string());
        }
    });
    Ok(())
}
