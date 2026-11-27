//! Main library and travel machines: role, pairing, serving, sending, freeing space.

use crate::prelude::*;

// ---------- main library ⇄ travel machine ----------

/// May Siftshot use the local network (Bonjour, the sync server, finding peers) for `what`? Always, except
/// in a UI test (`SIFTSHOT_TEST_INSTANCE`) that hasn't asked for it with `SIFTSHOT_TEST_NETWORK=1`: macOS
/// asks the user before an app touches the local network, and a test must never trigger that. Every use is
/// logged as `siftshot: local network: <what>` so the UI test can assert there was none.
pub(crate) fn local_network(what: &str) -> bool {
    let allowed = std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_none() || std::env::var_os("SIFTSHOT_TEST_NETWORK").is_some();
    if allowed {
        eprintln!("siftshot: local network: {what}");
    }
    allowed
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn sync_status() -> Res<SyncStatus> {
    tauri::async_runtime::spawn_blocking(|| {
        let s = Settings::load();
        let me = siftshot::config::device_id();
        SyncStatus {
            role: s.sync.role,
            name: s.sync.device_name.clone(),
            peers: s.sync.peers.iter().map(|p| (p.name.clone(), p.addr.clone())).collect(),
            found: if local_network("Bonjour browse") {
                siftshot::sync::discover(2).into_iter().filter(|f| f.id != me).collect()
            } else {
                vec![]
            },
            keep: s.sync.keep,
            keep_days: s.sync.keep_days,
        }
    })
    .await
    .map_err(err)
}

/// Start (or stop) serving as the main library, to match the saved role.
pub(crate) fn apply_role(app: &AppHandle) {
    let s = Settings::load();
    let state = app.state::<AppState>();
    let mut mdns = state.mdns.lock().unwrap_or_else(|p| p.into_inner());
    if s.sync.role != siftshot::config::Role::Main {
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
        let events = Arc::new(move |e: siftshot::sync::ServerEvent| {
            if matches!(e, siftshot::sync::ServerEvent::Received { existed: false, .. }) {
                spawn_indexer(app3.clone());
            }
            let _ = SyncServerEvent(e).emit(&app3);
        });
        let app4 = app2.clone();
        // Advertise only once the port is ours, so travel machines never find a library that isn't listening.
        let r = siftshot::sync::serve(pair, events, move || match siftshot::sync::advertise(&Settings::load()) {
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
    role: siftshot::config::Role,
    name: Option<String>,
    keep: Option<siftshot::config::Keep>,
) -> Res<()> {
    let mut s = Settings::load();
    s.sync.role = role;
    if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
        s.sync.device_name = n.trim().to_string();
    }
    if let Some(k) = keep {
        s.sync.keep = k;
    }
    s.save().map_err(err)?;
    if role == siftshot::config::Role::Main {
        siftshot::sync::mark_main_libraries(&s).map_err(err)?;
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

/// Travel machine: pair with a main library found on the network.
#[tauri::command]
#[specta::specta]
pub(crate) async fn pair_with(addr: String, code: String) -> Res<String> {
    if !local_network("pair with the main library") {
        return Err("The local network is off in this test run.".into());
    }
    tauri::async_runtime::spawn_blocking(move || siftshot::sync::pair(&addr, &code).map(|p| p.name).map_err(err)).await.map_err(err)?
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
        let blank =
            |main: String, e: String| SyncDone { main, files: 0, sent: 0, bytes_sent: 0, freeable: 0, failed: vec![], error: Some(e) };
        let Some(peer) = s.sync.peers.first().cloned() else {
            return done(blank(String::new(), "Not paired with a main library yet.".into()));
        };
        let Some(addr) = local_network("find the main library").then(|| siftshot::sync::locate(&peer)).flatten() else {
            return done(blank(peer.name.clone(), format!("{} isn't on this network right now.", peer.name)));
        };
        let mut last = std::time::Instant::now();
        let r = siftshot::sync::push(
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
                let d = SyncDone {
                    main: rep.main.clone(),
                    files: rep.sent.len(),
                    sent: rep.sent.iter().filter(|x| !x.existed).count(),
                    bytes_sent: rep.bytes_sent,
                    freeable: rep.freeable(),
                    failed: rep.failed.clone(),
                    error: None,
                };
                *app.state::<AppState>().last_sync.lock().unwrap_or_else(|p| p.into_inner()) = Some(rep);
                done(d);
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

/// Travel machine, after a sync: free copies the main library verifiably has, as the user chose.
#[tauri::command]
#[specta::specta]
pub(crate) async fn sync_free(app: AppHandle, keep: siftshot::config::Keep) -> Res<(usize, u64)> {
    tauri::async_runtime::spawn_blocking(move || {
        let rep = app.state::<AppState>().last_sync.lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or("Sync first.")?;
        let s = Settings::load();
        let peer = s.sync.peers.first().cloned().ok_or("Not paired with a main library.")?;
        // The main library must be here to confirm, file by file, that it has each one right now.
        let addr = local_network("find the main library")
            .then(|| siftshot::sync::locate(&peer))
            .flatten()
            .ok_or_else(|| format!("{} isn't on this network, so nothing can be freed yet.", peer.name))?;
        let r = siftshot::sync::free(&addr, &peer, &rep, keep, s.sync.keep_days).map_err(err)?;
        *app.state::<AppState>().last_sync.lock().unwrap_or_else(|p| p.into_inner()) = None;
        Ok(r)
    })
    .await
    .map_err(err)?
}

/// Travel machine: every few minutes, see whether the main library is on this network.
pub(crate) fn spawn_home_watch(app: AppHandle) {
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() {
        return;
    }
    std::thread::spawn(move || {
        let mut was_home = false;
        loop {
            let s = Settings::load();
            if s.sync.role == siftshot::config::Role::Travel
                && let Some(peer) = s.sync.peers.first()
            {
                let home = siftshot::sync::locate(peer).is_some();
                if home && !was_home {
                    let _ = MainFoundEvent(peer.name.clone()).emit(&app);
                }
                was_home = home;
            }
            std::thread::sleep(Duration::from_secs(180));
        }
    });
}
