//! The tray / menu bar icon, its menu, showing the window, and watching for cards.

use crate::prelude::*;

// ---------- tray, window, card watcher ----------

pub(crate) fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The tray / menu bar icon's menu: open, inserted cards, sync, updates, settings, quit.
pub(crate) fn tray_menu(app: &AppHandle, cards: &[PathBuf]) -> tauri::Result<Menu<tauri::Wry>> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    let mut m = MenuBuilder::new(app).item(&MenuItemBuilder::with_id("open", "Open Siftshot").build(app)?);
    if !cards.is_empty() {
        m = m.separator();
        for c in cards {
            let label = format!("Import from {}…", card_info(c).label);
            m = m.item(&MenuItemBuilder::with_id(format!("card:{}", c.display()), label).build(app)?);
        }
    }
    // macOS: the top menu bar has everything else (Chrome-style), so the icon's menu stays short.
    if cfg!(target_os = "macos") {
        return m.separator().item(&MenuItemBuilder::with_id("quit", "Quit Siftshot").build(app)?).build();
    }
    let settings = "Settings";
    m.separator()
        .item(&MenuItemBuilder::with_id("tray-sync", "Main Library & Travel…").build(app)?)
        .item(&MenuItemBuilder::with_id("tray-updates", "Check for Updates…").build(app)?)
        .item(&MenuItemBuilder::with_id("tray-settings", settings).build(app)?)
        .separator()
        .item(&MenuItemBuilder::with_id("quit", "Quit Siftshot").build(app)?)
        .build()
}

pub(crate) fn on_tray_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main(app),
        "quit" => {
            if let Some(p) = app.state::<AppState>().progress.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                p.cancel.store(true, Ordering::Relaxed);
            }
            app.exit(0)
        }
        "tray-sync" | "tray-updates" | "tray-settings" => {
            show_main(app);
            let _ = app.emit("menu", id.trim_start_matches("tray-").to_string());
        }
        id if id.starts_with("card:") => {
            show_main(app);
            let _ = app.emit("card-inserted", card_info(Path::new(&id["card:".len()..])));
        }
        _ => {}
    }
}

pub(crate) fn spawn_card_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut stamp = ledger_stamp();
        let mut tick = 0u32;
        loop {
            tick += 1;
            if tick.is_multiple_of(15) {
                let now = ledger_stamp();
                if now != stamp {
                    stamp = now;
                    spawn_indexer(app.clone());
                }
            }
            if EJECTING.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            let now = card::find_cards();
            let state = app.state::<AppState>();
            let (added, changed) = {
                let mut cards = state.cards.lock().unwrap_or_else(|p| p.into_inner());
                let added: Vec<PathBuf> = now.iter().filter(|c| !cards.contains(c)).cloned().collect();
                let changed = *cards != now;
                for gone in cards.iter().filter(|c| !now.contains(c)) {
                    state.scans.lock().unwrap_or_else(|p| p.into_inner()).remove(gone);
                }
                *cards = now.clone();
                (added, changed)
            };
            if changed {
                let _ = app.emit("cards", now.iter().map(|c| card_info(c)).collect::<Vec<_>>());
                if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), tray_menu(&app, &now)) {
                    let _ = tray.set_menu(Some(menu));
                }
            }
            for c in added {
                show_main(&app);
                let _ = app.emit("card-inserted", card_info(&c));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
