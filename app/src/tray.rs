//! The tray / menu bar icon, its menu, showing the window, and watching for cards.

use crate::prelude::*;

// ---------- tray, window, card watcher ----------

pub(crate) fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        crate::platform::window_shown(app); // stream MAC: macOS back in the Dock and ⌘Tab first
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
        "quit" => quit_after_import(app),
        "tray-sync" | "tray-updates" | "tray-settings" => {
            show_main(app);
            let _ = MenuEvent(id.trim_start_matches("tray-").to_string()).emit(app);
        }
        id if id.starts_with("card:") => {
            show_main(app);
            let _ = CardInsertedEvent(card_info(Path::new(&id["card:".len()..]))).emit(app);
        }
        _ => {}
    }
}

/// Quit, but not in the middle of a copy: cancel a running import or merge and give it up to
/// ten seconds (off the main thread) to stop cleanly, so no half-written file is left behind.
pub(crate) fn quit_after_import(app: &AppHandle) {
    let running = app
        .state::<AppState>()
        .progress
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|p| p.cancel.store(true, Ordering::Relaxed))
        .is_some();
    if !running {
        return app.exit(0);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let t = std::time::Instant::now();
        while t.elapsed() < Duration::from_secs(10) && app.state::<AppState>().progress.lock().unwrap_or_else(|p| p.into_inner()).is_some()
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        app.exit(0);
    });
}

pub(crate) fn spawn_card_watcher(app: AppHandle, start_hidden: bool) {
    std::thread::spawn(move || {
        let mut stamp = ledger_stamp();
        let mut tick = 0u32;
        // Cards already in when Siftshot starts hidden (at login) are offered, but don't pop the window up.
        // stream MAC: macOS decides "hidden at login" as it finishes launching; DiskArbitration
        // wakes this loop when a card mounts (the 2 s wait stays as the poll).
        let mut quiet = start_hidden || crate::platform::hidden_start();
        let mut disk_events = 0u64;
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
            // stream MAC: no peeking into volumes (macOS's Removable Volumes prompt) until the window
            // has been seen or this library has imported before; then report a refusal.
            if !crate::platform::may_read_cards() {
                crate::platform::wait_for_cards(&mut disk_events, Duration::from_secs(2));
                continue;
            }
            crate::platform::check_card_access(&app);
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
                let _ = CardsEvent(now.iter().map(|c| card_info(c)).collect::<Vec<_>>()).emit(&app);
                if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), tray_menu(&app, &now)) {
                    let _ = tray.set_menu(Some(menu));
                }
            }
            for c in added {
                if !quiet {
                    show_main(&app);
                }
                let _ = CardInsertedEvent(card_info(&c)).emit(&app);
            }
            quiet = false;
            crate::platform::wait_for_cards(&mut disk_events, Duration::from_secs(2));
        }
    });
}
