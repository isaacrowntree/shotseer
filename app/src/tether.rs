//! Receiving shots from the camera while shooting (the camera's FTP transfer, and cameras on USB;
//! `siftshot::tether`).

use crate::prelude::*;
use siftshot::segments::Segment;
use siftshot::tether::{self, TetherInfo};

/// The receiver: started once (the port stays bound), switched on and off with the setting.
#[derive(Default)]
pub(crate) struct Tether {
    pub(crate) on: Arc<std::sync::atomic::AtomicBool>,
    started: std::sync::atomic::AtomicBool,
    error: Mutex<Option<String>>,
    importer: Mutex<Option<Arc<tether::Importer>>>,
    /// Cameras on USB (`tether::usb`): started the first time it's on, gated like the FTP switch.
    usb_on: Arc<std::sync::atomic::AtomicBool>,
    usb: Mutex<Option<Arc<tether::usb::UsbReceiver>>>,
}

/// Follow the saved setting: start the receiver the first time it's switched on.
pub(crate) fn apply_tether(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut s = Settings::load();
    test_tether(&mut s);
    let t = &state.tether;
    t.on.store(s.tether.enabled, Ordering::Relaxed);
    t.usb_on.store(s.tether.enabled && s.tether.usb, Ordering::Relaxed);
    if !s.tether.enabled {
        return;
    }
    if t.started.swap(true, Ordering::SeqCst) {
        start_usb(app, &s);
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
    let importer = Arc::new(tether::Importer::start(staging.clone(), Settings::path(), move |b| {
        let _ = TetherBatchEvent(b).emit(&app2);
    }));
    *t.importer.lock().unwrap_or_else(|p| p.into_inner()) = Some(importer.clone());
    start_usb(app, &s);
    std::thread::spawn(move || {
        let on_upload = move |p: PathBuf| {
            let _ = TetherReceivedEvent(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).emit(&app3);
            importer.uploaded(p);
        };
        // Under test the receiver listens on loopback only (no Local Network prompt, nothing on the LAN).
        let r = if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() || !crate::sync::local_network("tether FTP receiver") {
            tether::serve_on(std::net::SocketAddr::from(([127, 0, 0, 1], s.tether.port)), &s.tether, &staging, on, tether::STALL, on_upload)
        } else {
            tether::serve_listener_on(&s.tether, &staging, on, on_upload)
        };
        if let Err(e) = r {
            let state = app4.state::<AppState>();
            *state.tether.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("{e:#}"));
            state.tether.started.store(false, Ordering::SeqCst);
        }
    });
}

/// Receive from cameras on USB too, once the receiver is running (the importer exists).
fn start_usb(app: &AppHandle, s: &Settings) {
    let t = &app.state::<AppState>().tether;
    let mut usb = t.usb.lock().unwrap_or_else(|p| p.into_inner());
    let importer = t.importer.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let (true, None, Some(importer), Some(staging)) = (s.tether.usb, usb.as_ref(), importer, tether::staging_dir(s)) else { return };
    let app2 = app.clone();
    let rx = Arc::new(tether::usb::UsbReceiver::start(staging, t.usb_on.clone(), move |p| {
        let _ = TetherReceivedEvent(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).emit(&app2);
        importer.uploaded(p);
    }));
    *usb = Some(rx.clone());
    // Cameras plugged in or out: the Settings status line and the tether bar follow.
    let app3 = app.clone();
    std::thread::spawn(move || {
        let mut last = String::new();
        loop {
            let st = rx.status();
            let now = format!("{:?}{:?}", st.error, st.cameras.iter().map(|c| (&c.name, c.received, &c.error)).collect::<Vec<_>>());
            if now != last {
                let _ = TetherUsbEvent(st).emit(&app3);
                last = now;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

/// UI tests only (`SIFTSHOT_TEST_INSTANCE` + `SIFTSHOT_TEST_TETHER=<port>:<user>:<password>`): tethering
/// on, FTP on that loopback port with that login, no USB; the settings file is left alone.
fn test_tether_on() -> bool {
    std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() && std::env::var_os("SIFTSHOT_TEST_TETHER").is_some()
}
fn test_tether(s: &mut Settings) {
    if !test_tether_on() {
        return;
    }
    if let Some((port, user, password)) = parse_test_tether(&std::env::var("SIFTSHOT_TEST_TETHER").unwrap_or_default()) {
        s.tether.enabled = true;
        s.tether.usb = false;
        s.tether.port = port;
        s.tether.user = user;
        s.tether.password = password;
    }
}
/// `<port>:<user>:<password>` (the password may contain colons).
fn parse_test_tether(v: &str) -> Option<(u16, String, String)> {
    let mut it = v.splitn(3, ':');
    let (port, user, password) = (it.next()?.parse().ok()?, it.next()?, it.next()?);
    (!user.is_empty() && !password.is_empty()).then(|| (port, user.to_string(), password.to_string()))
}

#[cfg(test)]
#[test]
fn test_tether_config() {
    assert_eq!(parse_test_tether("2199:camera:pa:ss"), Some((2199, "camera".into(), "pa:ss".into())));
    assert_eq!(parse_test_tether("x:camera:pw"), None);
    assert_eq!(parse_test_tether("2199:camera:"), None);
    assert_eq!(parse_test_tether(""), None);
}

#[tauri::command]
#[specta::specta]
pub(crate) fn tether_info(state: State<AppState>) -> TetherInfo {
    let mut s = Settings::load();
    test_tether(&mut s);
    let t = &state.tether;
    TetherInfo {
        host: tether::local_ip().map(|i| i.to_string()),
        port: s.tether.port,
        user: s.tether.user,
        password: s.tether.password,
        running: t.started.load(Ordering::SeqCst) && t.on.load(Ordering::Relaxed),
        error: t.error.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        segment: s.tether.segment,
        segment_day: s.tether.segment_day,
        usb: (s.tether.enabled && s.tether.usb)
            .then(|| t.usb.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|u| u.status()))
            .flatten(),
    }
}

fn importer(state: &AppState) -> Res<Arc<tether::Importer>> {
    state.tether.importer.lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or_else(|| "Receiving from the camera is off.".to_string())
}

/// Start the next segment of today's shoot (Space / Ctrl+Shift+T while tethered).
#[tauri::command]
#[specta::specta]
pub(crate) async fn tether_new_segment(app: AppHandle, name: Option<String>, place: Option<String>) -> Res<Option<Segment>> {
    let imp = importer(&app.state::<AppState>())?;
    tauri::async_runtime::spawn_blocking(move || imp.new_segment(name, place)).await.map_err(err)
}

/// Name the current segment (renames its folder if shots are already in it).
#[tauri::command]
#[specta::specta]
pub(crate) async fn tether_name_segment(app: AppHandle, name: Option<String>, place: Option<String>) -> Res<Segment> {
    let imp = importer(&app.state::<AppState>())?;
    tauri::async_runtime::spawn_blocking(move || imp.name_segment(name, place).map_err(err)).await.map_err(err)?
}

/// Back to the plain day folder.
#[tauri::command]
#[specta::specta]
pub(crate) async fn tether_end_segments(app: AppHandle) -> Res<()> {
    let imp = importer(&app.state::<AppState>())?;
    tauri::async_runtime::spawn_blocking(move || imp.end_segments()).await.map_err(err)
}

/// Name (or rename) segment `number` of a library day. Keeps the tethered shoot pointing at it.
#[tauri::command]
#[specta::specta]
pub(crate) async fn segment_rename(app: AppHandle, day: String, number: u32, name: Option<String>, place: Option<String>) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let day = local_path(&day).ok_or("Not a local folder.")?;
        let library = siftshot::library::root_of(&day.join("x")).ok_or("That folder isn't in a siftshot library.")?;
        let s = Settings::load();
        // The segment being shot into right now: rename through the receiver, so it stays in step.
        let current = s.tether.segment.as_ref().is_some_and(|c| c.number == number)
            && s.tether.segment_day.as_deref().zip(s.photos.dest.as_ref()).is_some_and(|(r, d)| d.join(r) == day);
        if current && let Ok(imp) = importer(&app.state::<AppState>()) {
            imp.name_segment(name.clone(), place.clone()).map_err(err)?;
            return Ok(siftshot::segments::find(&day, number).unwrap_or_default().display().to_string());
        }
        siftshot::segments::rename(&library, &day, number, name, place, s.lightroom.as_deref())
            .map(|p| p.display().to_string())
            .map_err(err)
    })
    .await
    .map_err(err)?
}
