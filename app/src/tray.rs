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
    use tauri::menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder};
    let mut m = MenuBuilder::new(app).item(&MenuItemBuilder::with_id("open", "Open Siftshot").build(app)?);
    // Stream PHONE: the phone library's switch (ADR 0024), with where it can be reached from now
    // (stream DESKUI: "Phone Library: Online (anywhere)").
    let reach = crate::mobile::reach_now();
    let phone = CheckMenuItemBuilder::with_id("tray-phone", phone_label(&reach)).checked(reach.on).build(app)?;
    if !cards.is_empty() {
        m = m.separator();
        for c in cards {
            let label = format!("Import from {}…", card_info(c).label);
            m = m.item(&MenuItemBuilder::with_id(format!("card:{}", c.display()), label).build(app)?);
        }
    }
    // stream ONBOARD (J12-02): an update waiting stays in the menu until it's installed.
    let waiting = update::pending();
    let updates = if waiting.app.is_some() || !waiting.components.is_empty() { "Updates Available…" } else { "Updates & Components…" };
    // macOS: the top menu bar has everything else (Chrome-style), so the icon's menu stays short.
    if cfg!(target_os = "macos") {
        if updates == "Updates Available…" {
            m = m.separator().item(&MenuItemBuilder::with_id("tray-updates", updates).build(app)?);
        }
        return m.separator().item(&phone).separator().item(&MenuItemBuilder::with_id("quit", "Quit Siftshot").build(app)?).build();
    }
    let settings = "Settings";
    m.separator()
        .item(&MenuItemBuilder::with_id("tray-sync", "Main Library & Travel…").build(app)?)
        .item(&MenuItemBuilder::with_id("tray-updates", updates).build(app)?)
        .item(&MenuItemBuilder::with_id("tray-settings", settings).build(app)?)
        .item(&phone)
        .separator()
        .item(&MenuItemBuilder::with_id("quit", "Quit Siftshot").build(app)?)
        .build()
}

/// The tray's phone item: its switch's name and, while on, where phones can reach it from.
pub(crate) fn phone_label(r: &crate::mobile::PhoneReach) -> String {
    use crate::mobile::Reachable::*;
    use siftshot::mobile::Reach;
    let mode = match r.reach {
        Reach::Auto => "Automatic",
        Reach::Tunnel => "Anywhere",
        Reach::Lan => "This Network",
    };
    match r.state {
        Off => format!("Phone Library ({mode})"),
        Starting => format!("Phone Library: Starting… ({mode})"),
        Lan => format!("Phone Library: On This Network ({mode})"),
        Online => format!("Phone Library: Online, Reachable from Anywhere ({mode})"),
        Problem => format!("Phone Library: Problem ({mode})"),
    }
}

pub(crate) fn on_tray_menu(app: &AppHandle, id: &str) {
    match id {
        "open" => show_main(app),
        // Through the exit request, like ⌘Q: a running import finishes its file first (import::on_exit_requested).
        "quit" => app.exit(0),
        "tray-phone" => {
            if let Err(e) = crate::mobile::set_on(app, !crate::mobile::is_on()) {
                let _ = ToastEvent(e.to_string()).emit(app);
            }
        }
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

pub(crate) fn spawn_card_watcher(app: AppHandle, start_hidden: bool) {
    std::thread::spawn(move || {
        let mut stamp = ledger_stamp();
        let mut tick = 0u32;
        // Cards already in when Siftshot starts hidden (at login) are offered, but don't pop the window up.
        // stream MAC: macOS decides "hidden at login" as it finishes launching; DiskArbitration
        // wakes this loop when a card mounts (the 2 s wait stays as the poll).
        let mut quiet = start_hidden || crate::platform::hidden_start();
        let mut disk_events = 0u64;
        let mut known: Vec<CardInfo> = vec![];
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
            // Each card with its identity (stream SAFE-CARD, J2-01): card B in the slot card A just
            // left (same drive letter, `/Volumes/Untitled` again) is a removal and an insertion,
            // even when both happen between two looks.
            let infos: Vec<CardInfo> = now.iter().map(|c| card_info(c)).collect();
            let state = app.state::<AppState>();
            let (added, changed) = {
                let mut cards = state.cards.lock().unwrap_or_else(|p| p.into_inner());
                let added: Vec<CardInfo> = infos.iter().filter(|c| !known.contains(*c)).cloned().collect();
                let changed = known != infos;
                for gone in known.iter().filter(|c| !infos.contains(*c)) {
                    state.scans.lock().unwrap_or_else(|p| p.into_inner()).remove(Path::new(&gone.root));
                }
                for c in &added {
                    state.scans.lock().unwrap_or_else(|p| p.into_inner()).remove(Path::new(&c.root));
                }
                *cards = now.clone();
                known = infos.clone();
                (added, changed)
            };
            if changed {
                let _ = CardsEvent(infos.clone()).emit(&app);
                if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), tray_menu(&app, &now)) {
                    let _ = tray.set_menu(Some(menu));
                }
            }
            for c in added {
                if !quiet {
                    show_main(&app);
                }
                let _ = CardInsertedEvent(c).emit(&app);
            }
            quiet = false;
            crate::platform::wait_for_cards(&mut disk_events, Duration::from_secs(2));
        }
    });
}

// ---------- the update badge on the tray / menu bar icon (stream ONBOARD, J12-02) ----------

/// The icon as it is now: plain, or with a dot while an update waits.
pub(crate) fn tray_icon_now(app: &AppHandle) -> Option<tauri::image::Image<'static>> {
    #[cfg(target_os = "macos")]
    let base = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template@2x.png")).ok()?.to_owned();
    #[cfg(not(target_os = "macos"))]
    let base = app.default_window_icon().cloned()?.to_owned();
    let _ = app;
    let w = update::pending();
    let update_waiting = w.app.is_some() || !w.components.is_empty();
    // Stream DESKUI: reachable from anywhere is a solid dot at the bottom right; a problem a ring.
    let phone = crate::mobile::reach_now().state;
    let mark = match phone {
        crate::mobile::Reachable::Online => Some(Mark::Dot),
        crate::mobile::Reachable::Problem => Some(Mark::Ring),
        _ => None,
    };
    if !update_waiting && mark.is_none() {
        return Some(base);
    }
    let (wd, ht) = (base.width(), base.height());
    let mac = cfg!(target_os = "macos");
    // A template icon is drawn by its alpha alone (the menu bar tints it); elsewhere coloured.
    let mut px = base.rgba().to_vec();
    if update_waiting {
        px = badged(&px, wd, ht, if mac { [0, 0, 0, 255] } else { [232, 89, 12, 255] });
    }
    if let Some(m) = mark {
        let colour = match (mac, m) {
            (true, _) => [0, 0, 0, 255],
            (false, Mark::Dot) => [46, 160, 67, 255],
            (false, Mark::Ring) => [210, 153, 34, 255],
        };
        px = marked(&px, wd, ht, Corner::BottomRight, m, colour);
    }
    Some(tauri::image::Image::new_owned(px, wd, ht))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mark {
    Dot,
    Ring,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Corner {
    TopRight,
    BottomRight,
}

/// `rgba` (w × h) with a filled dot in the top-right corner, a clear ring around it.
pub(crate) fn badged(rgba: &[u8], w: u32, h: u32, colour: [u8; 4]) -> Vec<u8> {
    marked(rgba, w, h, Corner::TopRight, Mark::Dot, colour)
}

/// `rgba` (w × h) with a dot or a ring in a corner, a clear gap around it.
pub(crate) fn marked(rgba: &[u8], w: u32, h: u32, corner: Corner, mark: Mark, colour: [u8; 4]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    let r = (w.min(h) as f32) * 0.22;
    let cx = w as f32 - r - 1.0;
    let cy = match corner {
        Corner::TopRight => r + 1.0,
        Corner::BottomRight => h as f32 - r - 1.0,
    };
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let i = ((y * w + x) * 4) as usize;
            let filled = match mark {
                Mark::Dot => d <= r,
                Mark::Ring => d <= r && d >= r * 0.55,
            };
            if filled {
                out[i..i + 4].copy_from_slice(&colour);
            } else if d <= r + r * 0.35 {
                out[i + 3] = 0; // the gap that sets the mark off from the icon (and a ring's hole)
            }
        }
    }
    out
}

/// Rebuild the tray menu and icon (cards, the update item and badge), e.g. after a check or install.
pub(crate) fn refresh_tray(app: &AppHandle) {
    let cards = app.state::<AppState>().cards.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let Some(tray) = app.tray_by_id("main") else { return };
    if let Ok(menu) = tray_menu(app, &cards) {
        let _ = tray.set_menu(Some(menu));
    }
    let _ = tray.set_icon(tray_icon_now(app));
    let _ = tray.set_icon_as_template(cfg!(target_os = "macos"));
    let w = update::pending();
    let tip =
        if w.app.is_some() || !w.components.is_empty() { "Siftshot: updates available" } else { "Siftshot: waiting for a camera card" };
    // Stream DESKUI: while the phone library is on, the tooltip says where it can be reached from.
    let r = crate::mobile::reach_now();
    let tip = if r.on { format!("{tip}\n{}", phone_label(&r)) } else { tip.to_string() };
    let _ = tray.set_tooltip(Some(tip));
}

#[cfg(test)]
mod tests {
    /// J12-02: the badge is a solid dot in the corner; the rest of the icon is untouched.
    #[test]
    fn badge_marks_only_the_corner() {
        let (w, h) = (32u32, 32u32);
        let icon = vec![10u8; (w * h * 4) as usize];
        let b = super::badged(&icon, w, h, [1, 2, 3, 255]);
        let px = |x: u32, y: u32| &b[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize];
        assert_eq!(px(w - 8, 7), &[1, 2, 3, 255], "dot in the top right");
        assert_eq!(px(2, h - 3), &[10, 10, 10, 10], "bottom left unchanged");
        assert_ne!(b, icon);
    }

    /// Stream DESKUI: reachable from anywhere is a dot at the bottom right, a problem a ring (its
    /// middle clear), apart from the update dot at the top right.
    #[test]
    fn phone_marks_sit_bottom_right() {
        use super::{Corner, Mark, marked};
        let (w, h) = (32u32, 32u32);
        let icon = vec![10u8; (w * h * 4) as usize];
        let px = |b: &[u8], x: u32, y: u32| b[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize].to_vec();
        let (cx, cy) = (w - 8, h - 8);
        let dot = marked(&icon, w, h, Corner::BottomRight, Mark::Dot, [1, 2, 3, 255]);
        assert_eq!(px(&dot, cx, cy), vec![1, 2, 3, 255]);
        assert_eq!(px(&dot, w - 8, 7), vec![10, 10, 10, 10], "top right left for the update dot");
        let ring = marked(&icon, w, h, Corner::BottomRight, Mark::Ring, [1, 2, 3, 255]);
        assert_eq!(px(&ring, cx, cy)[3], 0, "a ring is hollow");
        assert_eq!(px(&ring, cx + 6, cy), vec![1, 2, 3, 255], "and drawn round its edge");
    }
}
