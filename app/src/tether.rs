//! Receiving shots from the camera while shooting (the camera's FTP transfer; `siftshot::tether`).

use crate::prelude::*;
use siftshot::tether::{self, TetherInfo};

/// The receiver: started once (the port stays bound), switched on and off with the setting.
#[derive(Default)]
pub(crate) struct Tether {
    pub(crate) on: Arc<std::sync::atomic::AtomicBool>,
    started: std::sync::atomic::AtomicBool,
    error: Mutex<Option<String>>,
}

/// Follow the saved setting: start the receiver the first time it's switched on.
pub(crate) fn apply_tether(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut s = Settings::load();
    let t = &state.tether;
    t.on.store(s.tether.enabled, Ordering::Relaxed);
    if !s.tether.enabled || t.started.swap(true, Ordering::SeqCst) {
        return;
    }
    if tether::ensure_password(&mut s.tether) {
        let _ = s.save();
    }
    let Some(staging) = tether::staging_dir(&s) else {
        *t.error.lock().unwrap_or_else(|p| p.into_inner()) = Some("Choose a photo library first.".into());
        t.started.store(false, Ordering::SeqCst);
        return;
    };
    let (app2, app3, app4) = (app.clone(), app.clone(), app.clone());
    let on = t.on.clone();
    std::thread::spawn(move || {
        let importer = tether::Importer::start(staging.clone(), Settings::path(), move |b| {
            let _ = app2.emit("tether-batch", b);
        });
        let r = tether::serve_listener_on(&s.tether, &staging, on, move |p| {
            let _ = app3.emit("tether-received", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            importer.uploaded(p);
        });
        if let Err(e) = r {
            let state = app4.state::<AppState>();
            *state.tether.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("{e:#}"));
            state.tether.started.store(false, Ordering::SeqCst);
        }
    });
}

#[tauri::command]
pub(crate) fn tether_info(state: State<AppState>) -> TetherInfo {
    let s = Settings::load();
    let t = &state.tether;
    TetherInfo {
        host: tether::local_ip().map(|i| i.to_string()),
        port: s.tether.port,
        user: s.tether.user,
        password: s.tether.password,
        running: t.started.load(Ordering::SeqCst) && t.on.load(Ordering::Relaxed),
        error: t.error.lock().unwrap_or_else(|p| p.into_inner()).clone(),
    }
}
