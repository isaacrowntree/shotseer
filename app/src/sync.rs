//! Main library and travel machines: role, pairing, serving, sending, freeing space.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! sync_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            sync::sync_status,
            sync::set_sync,
            sync::pair_code,
            sync::pair_code_left,
            sync::sync_forget,
            sync::pair_with,
            sync::sync_push,
            sync::sync_cancel,
            sync::sync_free,
        ] $($rest)*)
    };
}
pub(crate) use sync_commands;

// ---------- main library ⇄ travel machine ----------

/// May Shotseer use the local network (Bonjour, the sync server, finding peers) for `what`? Always, except
/// in a UI test (`SHOTSEER_TEST_INSTANCE`) that hasn't asked for it with `SHOTSEER_TEST_NETWORK=1`: macOS
/// asks the user before an app touches the local network, and a test must never trigger that. Every use is
/// logged as `shotseer: local network: <what>` so the UI test can assert there was none.
pub(crate) fn local_network(what: &str) -> bool {
    let allowed = std::env::var_os("SHOTSEER_TEST_INSTANCE").is_none() || std::env::var_os("SHOTSEER_TEST_NETWORK").is_some();
    if allowed {
        tracing::info!("shotseer: local network: {what}");
    }
    allowed
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn sync_status() -> Res<SyncStatus> {
    tauri::async_runtime::spawn_blocking(|| {
        let s = Settings::load();
        let me = shotseer::config::device_id();
        let travel = s.sync.role == shotseer::config::Role::Travel;
        let main = s.sync.role == shotseer::config::Role::Main;
        let (pending_files, pending_bytes) = if travel && !s.sync.peers.is_empty() { shotseer::sync::pending(&s) } else { (0, 0) };
        let folders = [("photos", &s.photos.dest), ("videos", &s.videos.dest)]
            .into_iter()
            .filter_map(|(st, d)| {
                let d = d.as_ref()?;
                Some(SyncFolder { stream: st.into(), path: d.display().to_string(), present: shotseer::sync::usable_root(d) })
            })
            .collect();
        SyncStatus {
            role: s.sync.role,
            name: s.sync.device_name.clone(),
            peers: s.sync.peers.iter().map(|p| SyncPeer { id: p.id.clone(), name: p.name.clone(), addr: p.addr.clone() }).collect(),
            found: if local_network("Bonjour browse") {
                shotseer::sync::discover(2).into_iter().filter(|f| f.id != me).collect()
            } else {
                vec![]
            },
            keep: s.sync.keep,
            keep_days: s.sync.keep_days,
            last: travel.then(shotseer::sync::load_last).flatten().map(|r| SyncDone::from_report(&r, s.sync.keep_days)),
            pending_files,
            pending_bytes,
            addresses: if main && local_network("this computer's address") { local_addresses() } else { vec![] },
            folders,
        }
    })
    .await
    .map_err(err)
}

/// This computer's address on the local network, as a travel machine would type it. A UDP
/// "connect" sends nothing; it only asks the OS which interface it would use.
fn local_addresses() -> Vec<String> {
    let port = shotseer::sync::port();
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|u| {
            u.connect("192.0.2.1:9")?; // TEST-NET-1: never routed anywhere real
            u.local_addr()
        })
        .ok()
        .filter(|a| !a.ip().is_unspecified() && !a.ip().is_loopback())
        .map(|a| vec![format!("{}:{port}", a.ip())])
        .unwrap_or_default()
}

/// Start (or stop) serving as the main library, to match the saved role.
pub(crate) fn apply_role(app: &AppHandle) {
    let s = Settings::load();
    let state = app.state::<AppState>();
    let mut mdns = state.mdns.lock().unwrap_or_else(|p| p.into_inner());
    if s.sync.role != shotseer::config::Role::Main {
        *mdns = None; // stop advertising; the server refuses requests while not main
        return;
    }
    if !local_network("sync server and Bonjour advertisement") {
        return;
    }
    if mdns.is_some() {
        return;
    }
    drop(mdns);
    static SERVING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SERVING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (pair, app2) = (state.pair.clone(), app.clone());
    std::thread::spawn(move || {
        let app3 = app2.clone();
        let events = Arc::new(move |e: shotseer::sync::ServerEvent| {
            if matches!(e, shotseer::sync::ServerEvent::Received { existed: false, .. }) {
                spawn_indexer(app3.clone());
            }
            let _ = SyncServerEvent(e).emit(&app3);
        });
        let app4 = app2.clone();
        // Advertise only once the port is ours, so travel machines never find a library that isn't listening.
        let r = shotseer::sync::serve(pair, events, move || match shotseer::sync::advertise(&Settings::load()) {
            Ok(d) => *app4.state::<AppState>().mdns.lock().unwrap_or_else(|p| p.into_inner()) = Some(mdns_sd_handle::Handle(d)),
            Err(e) => {
                let _ = SyncErrorEvent(format!("Couldn't announce on the network: {e:#}")).emit(&app4);
            }
        });
        // Stopped (or never started): stop advertising and allow a later retry.
        *app2.state::<AppState>().mdns.lock().unwrap_or_else(|p| p.into_inner()) = None;
        SERVING.store(false, Ordering::SeqCst);
        if let Err(e) = r {
            let _ = SyncErrorEvent(format!("{e:#}")).emit(&app2);
        }
    });
}

#[tauri::command]
#[specta::specta]
pub(crate) fn set_sync(
    app: AppHandle,
    role: shotseer::config::Role,
    name: Option<String>,
    keep: Option<shotseer::config::Keep>,
    keep_days: Option<u32>,
) -> Res<()> {
    let mut s = Settings::load();
    if let Some(d) = keep_days {
        s.sync.keep_days = d.clamp(1, 3650);
    }
    s.sync.role = role;
    if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
        s.sync.device_name = n.trim().to_string();
    }
    if let Some(k) = keep {
        s.sync.keep = k;
    }
    s.save().map_err(err)?;
    if role == shotseer::config::Role::Main {
        shotseer::sync::mark_main_libraries(&s).map_err(err)?;
    }
    apply_role(&app);
    Ok(())
}

/// Main library: show a 6-digit code a travel machine types to pair (valid 10 minutes).
#[tauri::command]
#[specta::specta]
pub(crate) fn pair_code(state: State<AppState>) -> String {
    state.pair.lock().unwrap_or_else(|p| p.into_inner()).open()
}

/// Main library: seconds the shown code still works (None: expired, used, or tried five times).
#[tauri::command]
#[specta::specta]
pub(crate) fn pair_code_left(state: State<AppState>) -> Option<u32> {
    state.pair.lock().unwrap_or_else(|p| p.into_inner()).left()
}

/// Forget a paired computer: on a travel machine its main library, on the main library a travel
/// computer (its secret is revoked: it can't send again without pairing).
#[tauri::command]
#[specta::specta]
pub(crate) fn sync_forget(id: String) -> Res<()> {
    let mut s = Settings::load();
    s.sync.peers.retain(|p| p.id != id);
    s.save().map_err(err)?;
    if s.sync.peers.is_empty() {
        shotseer::sync::clear_last();
    }
    Ok(())
}

/// Travel machine: pair with a main library found on the network.
#[tauri::command]
#[specta::specta]
pub(crate) async fn pair_with(addr: String, code: String) -> Res<String> {
    if !local_network("pair with the main library") {
        return Err("The local network is off in this test run.".into());
    }
    tauri::async_runtime::spawn_blocking(move || shotseer::sync::pair(&addr, &code).map(|p| p.name).map_err(err)).await.map_err(err)?
}

/// Travel machine: send everything new to the main library (progress events, then sync-done).
#[tauri::command]
#[specta::specta]
pub(crate) fn sync_push(app: AppHandle, state: State<AppState>) -> Res<()> {
    static PUSHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if PUSHING.swap(true, Ordering::SeqCst) {
        return Err("Already sending to the main library.".into());
    }
    state.sync_cancel.store(false, Ordering::SeqCst);
    let cancel = state.sync_cancel.clone();
    std::thread::spawn(move || {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                PUSHING.store(false, Ordering::SeqCst);
            }
        }
        let _done = Done;
        let s = Settings::load();
        let done = |d: SyncDone| {
            let _ = SyncDoneEvent(d).emit(&app);
        };
        let blank = SyncDone::error;
        let Some(peer) = s.sync.peers.first().cloned() else {
            return done(blank(String::new(), "Not paired with a main library yet.".into()));
        };
        let Some(addr) = local_network("find the main library").then(|| shotseer::sync::locate(&peer)).flatten() else {
            return done(blank(peer.name.clone(), format!("Can't reach {} right now.", peer.name)));
        };
        let mut last = std::time::Instant::now();
        let r = shotseer::sync::push(
            &addr,
            &peer,
            &s,
            &mut |i, n, b, bt, what| {
                if last.elapsed().as_millis() > 200 || i == n {
                    last = std::time::Instant::now();
                    let _ = SyncProgressEvent(SyncProgress {
                        files_done: i,
                        files_total: n,
                        bytes_done: b,
                        bytes_total: bt,
                        current: what.to_string(),
                    })
                    .emit(&app);
                }
            },
            &cancel,
        );
        match r {
            Ok(rep) => {
                // Kept on disk: the freeing choice survives a restart.
                if let Err(e) = shotseer::sync::save_last(&rep) {
                    tracing::warn!("shotseer: couldn't keep the sync report: {e:#}");
                }
                done(SyncDone::from_report(&rep, s.sync.keep_days));
            }
            Err(e) => done(blank(peer.name.clone(), format!("{e:#}"))),
        }
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub(crate) fn sync_cancel(state: State<AppState>) {
    state.sync_cancel.store(true, Ordering::SeqCst);
}

/// Travel machine, after a sync: free copies the main library verifiably has, as the user chose
/// (the choice is saved for next time). The kept report then lists only what's still here.
#[tauri::command]
#[specta::specta]
pub(crate) async fn sync_free(keep: shotseer::config::Keep) -> Res<shotseer::sync::Freed> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = Settings::load();
        s.sync.keep = keep;
        s.save().map_err(err)?;
        if keep == shotseer::config::Keep::All {
            return Ok(shotseer::sync::Freed::default());
        }
        let rep = shotseer::sync::load_last().ok_or("Send to the main library first: there's nothing it has confirmed yet.")?;
        let peer = s.sync.peers.first().cloned().ok_or("Not paired with a main library.")?;
        // The main library must be here to confirm, file by file, that it has each one right now.
        let addr = local_network("find the main library").then(|| shotseer::sync::locate(&peer)).flatten().ok_or_else(|| {
            Problem::said(format!("Can't reach {} right now, so nothing was deleted. Free space when it's on this network.", peer.name))
        })?;
        let r = shotseer::sync::free(&addr, &peer, &rep, keep, s.sync.keep_days).map_err(err)?;
        let left = shotseer::sync::after_free(&rep);
        if left.sent.is_empty() {
            shotseer::sync::clear_last();
        } else {
            shotseer::sync::save_last(&left).map_err(err)?;
        }
        Ok(r)
    })
    .await
    .map_err(err)?
}

/// Travel machine: every few minutes, see whether the main library is on this network.
pub(crate) fn spawn_home_watch(app: AppHandle) {
    if std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() {
        return;
    }
    std::thread::spawn(move || {
        let mut was_home = false;
        loop {
            let s = Settings::load();
            if s.sync.role == shotseer::config::Role::Travel
                && let Some(peer) = s.sync.peers.first()
            {
                let home = shotseer::sync::locate(peer).is_some();
                if home && !was_home {
                    let _ = MainFoundEvent(peer.name.clone()).emit(&app);
                }
                was_home = home;
            }
            std::thread::sleep(Duration::from_secs(180));
        }
    });
}
