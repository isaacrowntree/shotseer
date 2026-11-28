//! Receiving shots from the camera while shooting (the camera's FTP transfer, and cameras on USB;
//! `siftshot::tether`).

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! tether_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            tether::tether_info,
            tether::tether_new_segment,
            tether::tether_name_segment,
            tether::tether_end_segments,
            tether::segment_rename,
        ] $($rest)*)
    };
}
use siftshot::segments::Segment;
use siftshot::tether::{self, TetherInfo};
pub(crate) use tether_commands;

/// The receiver: started once (the port stays bound), switched on and off with the setting.
#[derive(Default)]
pub(crate) struct Tether {
    pub(crate) on: Arc<std::sync::atomic::AtomicBool>,
    started: std::sync::atomic::AtomicBool,
    error: Mutex<Option<String>>,
    /// The port actually listened on (the settings' port, or the OS's pick for port 0 under test).
    port: Mutex<Option<u16>>,
    importer: Mutex<Option<Arc<tether::Importer>>>,
    /// Cameras on USB (`tether::usb`): started the first time it's on, gated like the FTP switch.
    usb_on: Arc<std::sync::atomic::AtomicBool>,
    usb: Mutex<Option<Arc<tether::usb::UsbReceiver>>>,
    /// What the tether bar says (decision D6), from the receiver's signals.
    tracker: Mutex<tether::Tracker>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Change the status, then send it to the UI.
fn track(app: &AppHandle, f: impl FnOnce(&mut tether::Tracker)) {
    let state = app.state::<AppState>();
    let st = {
        let mut t = lock(&state.tether.tracker);
        f(&mut t);
        t.status(std::time::SystemTime::now())
    };
    let _ = TetherStatusEvent(st).emit(app);
}

/// Something stopped the receiver (or it never started): the bar turns red with the reason.
fn fail(app: &AppHandle, reason: String) {
    let t = &app.state::<AppState>().tether;
    *lock(&t.error) = Some(reason.clone());
    t.started.store(false, Ordering::SeqCst);
    track(app, |t| t.set_failed(Some(reason)));
}

/// Under test the receiver listens on loopback only (no Local Network prompt, nothing on the LAN).
fn loopback_only() -> bool {
    std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() || !crate::sync::local_network("tether FTP receiver")
}

/// Follow the saved setting: start the receiver the first time it's switched on.
pub(crate) fn apply_tether(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut s = Settings::load();
    test_tether(&mut s);
    let t = &state.tether;
    t.on.store(s.tether.enabled, Ordering::Relaxed);
    t.usb_on.store(s.tether.enabled && s.tether.usb, Ordering::Relaxed);
    track(app, |t| t.set_on(s.tether.enabled));
    if !s.tether.enabled {
        return;
    }
    if t.started.swap(true, Ordering::SeqCst) {
        start_usb(app, &s);
        return;
    }
    if tether::ensure_password(&mut s.tether) && !test_tether_on() {
        let _ = s.save();
    }
    let Some(staging) = tether::staging_dir(&s) else {
        return fail(app, "Choose a photo library first.".into());
    };
    let ip = if loopback_only() { [127, 0, 0, 1] } else { [0, 0, 0, 0] };
    // Bound now, so a port that's taken is reported straight away, with the OS's reason.
    let listener = match tether::bind(std::net::SocketAddr::from((ip, s.tether.port))) {
        Ok(l) => l,
        Err(e) => return fail(app, format!("{e:#}")),
    };
    *lock(&t.port) = listener.local_addr().ok().map(|a| a.port());
    *lock(&t.error) = None;
    track(app, |t| t.set_failed(None));
    let (app2, app3, app4, app5) = (app.clone(), app.clone(), app.clone(), app.clone());
    let on = t.on.clone();
    let importer = Arc::new(tether::Importer::start(staging.clone(), Settings::path(), move |b| {
        let in_segment = b.in_segment;
        let _ = TetherBatchEvent(b).emit(&app2);
        track(&app2, |t| t.filed(in_segment));
    }));
    *lock(&t.importer) = Some(importer.clone());
    start_usb(app, &s);
    std::thread::spawn(move || {
        let on_upload = move |p: PathBuf| {
            let _ = TetherReceivedEvent(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).emit(&app3);
            track(&app3, |t| t.received(std::time::SystemTime::now()));
            importer.uploaded(p);
        };
        let on_event = move |e: tether::FtpEvent| {
            let lock_ends = matches!(e, tether::FtpEvent::Locked(..));
            track(&app4, |t| t.ftp(&e, std::time::SystemTime::now()));
            // The lockout ends by itself: say so when it does.
            if let (true, Some(until)) = (lock_ends, lock(&app4.state::<AppState>().tether.tracker).lock_ends()) {
                let app = app4.clone();
                std::thread::spawn(move || {
                    if let Ok(d) = until.duration_since(std::time::SystemTime::now()) {
                        std::thread::sleep(d + std::time::Duration::from_millis(50));
                    }
                    track(&app, |_| {});
                });
            }
        };
        if let Err(e) = tether::serve_bound_with(listener, &s.tether, &staging, on, tether::STALL, on_upload, on_event) {
            fail(&app5, format!("{e:#}"));
        }
    });
}

/// Receive from cameras on USB too, once the receiver is running (the importer exists).
fn start_usb(app: &AppHandle, s: &Settings) {
    let t = &app.state::<AppState>().tether;
    let mut usb = lock(&t.usb);
    let importer = lock(&t.importer).clone();
    let (true, None, Some(importer), Some(staging)) = (s.tether.usb, usb.as_ref(), importer, tether::staging_dir(s)) else { return };
    let app2 = app.clone();
    let rx = Arc::new(tether::usb::UsbReceiver::start(staging, t.usb_on.clone(), move |p| {
        let _ = TetherReceivedEvent(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).emit(&app2);
        track(&app2, |t| t.received(std::time::SystemTime::now()));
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
                track(&app3, |t| t.usb(&st));
                let _ = TetherUsbEvent(st).emit(&app3);
                last = now;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

/// UI tests only (`SIFTSHOT_TEST_INSTANCE` + `SIFTSHOT_TEST_TETHER=<port>:<user>:<password>`): FTP on
/// that loopback port (0: one the OS picks, shown by `tether_info`) with that login, no USB, whenever
/// the Settings switch turns tethering on (a step switches it on and off, so the rest of the run
/// isn't tethered); the camera login in the settings file is left alone.
fn test_tether_on() -> bool {
    std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() && std::env::var_os("SIFTSHOT_TEST_TETHER").is_some()
}
fn test_tether(s: &mut Settings) {
    if !test_tether_on() {
        return;
    }
    if let Some((port, user, password)) = parse_test_tether(&std::env::var("SIFTSHOT_TEST_TETHER").unwrap_or_default()) {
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
        host: if loopback_only() { Some("127.0.0.1".into()) } else { tether::local_ip().map(|i| i.to_string()) },
        port: lock(&t.port).unwrap_or(s.tether.port),
        enabled: s.tether.enabled,
        status: lock(&t.tracker).status(std::time::SystemTime::now()),
        user: s.tether.user,
        password: s.tether.password,
        running: t.started.load(Ordering::SeqCst) && t.on.load(Ordering::Relaxed),
        error: lock(&t.error).clone(),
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
    let seg = tauri::async_runtime::spawn_blocking(move || imp.new_segment(name, place)).await.map_err(err)?;
    track(&app, |t| t.segment_changed());
    Ok(seg)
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
    tauri::async_runtime::spawn_blocking(move || imp.end_segments()).await.map_err(err)?;
    track(&app, |t| t.segment_changed());
    Ok(())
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
        siftshot::segments::rename(&library, &day, number, name, place, siftshot::config::lightroom_catalog(&s).as_deref())
            .map(|p| p.display().to_string())
            .map_err(err)
    })
    .await
    .map_err(err)?
}
