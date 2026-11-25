//! macOS: the menu bar and ejecting cards.

use crate::prelude::*;

/// Eject the volume at `root` the way Finder does.
pub(crate) fn eject_volume(root: &Path) -> bool {
    std::process::Command::new("diskutil").arg("eject").arg(root).status().is_ok_and(|s| s.success())
}

pub(crate) fn unregister_explorer_menu() {}

/// Link /usr/local/bin/siftshot to the CLI inside the app bundle, as VS Code's "Install 'code'
/// command" does. macOS asks for an administrator password (the folder belongs to the system).
fn install_cli() -> Result<(), String> {
    // A copy running from the DMG or from App Translocation's random folder would leave a link
    // that breaks as soon as the DMG is ejected or the app moved.
    if !crate::update::installed() {
        return Err("Move Siftshot to Applications first, then open it from there.".into());
    }
    let cli = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("siftshot-cli");
    if !cli.is_file() {
        return Err("siftshot-cli isn't in this copy of Siftshot".into());
    }
    // The path goes in as an argument and is shell-quoted by AppleScript itself, never spliced in.
    let out = std::process::Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "do shell script \"mkdir -p /usr/local/bin && ln -sf \" & quoted form of (item 1 of argv) & \" /usr/local/bin/siftshot\" with administrator privileges",
            "-e",
            "end run",
        ])
        .arg(&cli)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// Windows only (macOS has Install Command Line Tool in the Siftshot menu).
pub(crate) fn cli_on_path(_add: bool) {}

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
        .item(&plain("install-cli", "Install Command Line Tool…")?)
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
        .item(&item("import", "Import from Card…", "Shift+Cmd+I")?) // as in Lightroom and Photos (⌘I is Get Info)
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
    let window =
        SubmenuBuilder::new(app, "Window").minimize().maximize().separator().close_window().separator().bring_all_to_front().build()?;
    // The other shortcuts are the app's own (app/frontend/src/lib/keys.ts); ⌘/ lists them all.
    let help = SubmenuBuilder::new(app, "Help").item(&item("shortcuts", "Keyboard Shortcuts", "Cmd+/")?).build()?;
    // Tell macOS which menus these are: it lists open windows in Window, and adds menu search to Help.
    window.set_as_windows_menu_for_nsapp()?;
    help.set_as_help_menu_for_nsapp()?;
    let menu = MenuBuilder::new(app).items(&[&siftshot, &file, &edit, &view, &go, &window, &help]).build()?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        let id = e.id().as_ref();
        if id == "install-cli" {
            // The password prompt can sit there for minutes: not on the main thread.
            let app = app.clone();
            std::thread::spawn(move || {
                let msg = match install_cli() {
                    Ok(()) => "Installed: type `siftshot` in Terminal.".to_string(),
                    Err(e) => format!("Couldn't install the command line tool: {e}"),
                };
                let _ = ToastEvent(msg).emit(&app);
            });
            return;
        }
        const UI: &[&str] = &[
            "settings",
            "updates",
            "import",
            "open-folder",
            "sync",
            "view-photos",
            "view-videos",
            "bigger",
            "smaller",
            "back",
            "forward",
            "shortcuts",
        ];
        if UI.contains(&id) {
            show_main(app);
            let _ = MenuEvent(id.to_string()).emit(app);
        }
    });
    Ok(())
}
