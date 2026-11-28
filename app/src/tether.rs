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
            tether::tether_new_password,
            tether::tether_unlock,
            tether::tether_pause,
            tether::segment_rename,
        ] $($rest)*)
    };
}
use siftshot::segments::Segment;
use siftshot::tether::{self, TetherInfo};
pub(crate) use tether_commands;

/// The receiver, following the settings: the login applies at once (`tether::Control`), a new port
/// restarts the FTP part, switching off turns cameras away (the port stays bound).
#[derive(Default)]
pub(crate) struct Tether {
    /// The login, the switch and the lockouts of the running receiver (made the first time it's on).
    control: Mutex<Option<tether::Control>>,
    /// The FTP part now serving.
    ftp: Mutex<Option<Ftp>>,
    error: Mutex<Option<String>>,
    importer: Mutex<Option<Arc<tether::Importer>>>,
    /// Paused from the tether bar: cameras turned away while tethering stays on.
    paused: std::sync::atomic::AtomicBool,
    /// Cameras on USB (`tether::usb`): started the first time it's on, gated like the FTP switch.
    usb_on: Arc<std::sync::atomic::AtomicBool>,
    usb: Mutex<Option<Arc<tether::usb::UsbReceiver>>>,
    /// What the tether bar says (decision D6), from the receiver's signals.
    tracker: Mutex<tether::Tracker>,
}

/// The FTP thread now serving.
struct Ftp {
    /// The port in the settings (0 under test: the OS picks).
    wanted: u16,
    /// The port actually listened on.
    port: u16,
    thread: std::thread::JoinHandle<()>,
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

/// Something stopped the FTP receiver (or it never started): the bar turns red with the reason.
fn fail(app: &AppHandle, reason: String) {
    let t = &app.state::<AppState>().tether;
    *lock(&t.error) = Some(reason.clone());
    track(app, |t| t.set_failed(Some(reason)));
}

/// Under test the receiver listens on loopback only (no Local Network prompt, nothing on the LAN).
fn loopback_only() -> bool {
    std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() || !crate::sync::local_network("tether FTP receiver")
}

/// Follow the saved setting (called at startup and whenever Settings are saved).
pub(crate) fn apply_tether(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut s = Settings::load();
    test_tether(&mut s);
    let t = &state.tether;
    let enabled = s.tether.enabled;
    if !enabled {
        t.paused.store(false, Ordering::SeqCst);
    }
    let paused = t.paused.load(Ordering::SeqCst);
    t.usb_on.store(enabled && s.tether.usb && !paused, Ordering::Relaxed);
    if let Some(c) = lock(&t.control).as_ref() {
        c.set_on(enabled && !paused);
    }
    track(app, |t| {
        t.set_on(enabled);
        t.set_paused(paused);
    });
    if !enabled {
        return;
    }
    if tether::ensure_password(&mut s.tether) && !test_tether_on() {
        let _ = s.save();
    }
    // The login applies to the running receiver at once (J7-01): no restart, and refusals or
    // lockouts earned with the old login are forgotten.
    let control = {
        let mut c = lock(&t.control);
        let control = c.get_or_insert_with(|| tether::Control::new(&s.tether.user, &s.tether.password)).clone();
        control.set_on(!paused);
        control
    };
    if control.set_login(&s.tether.user, &s.tether.password) {
        track(app, |t| t.forget_login_problems());
    }
    let Some(staging) = tether::staging_dir(&s) else {
        return fail(app, "Choose a photo library first.".into());
    };
    let importer = {
        let mut imp = lock(&t.importer);
        match imp.as_ref() {
            Some(i) => i.clone(),
            None => {
                let app2 = app.clone();
                let i = Arc::new(tether::Importer::start(staging.clone(), Settings::path(), move |b| {
                    track(&app2, |t| t.filed(&b));
                    let _ = TetherBatchEvent(b).emit(&app2);
                }));
                *imp = Some(i.clone());
                i
            }
        }
    };
    // USB doesn't depend on FTP: a port that's taken still leaves a USB camera working.
    start_usb(app, &s);
    start_ftp(app, &s, control, staging, importer);
}

/// Start the FTP part, or restart it on a new port (the old one is let go first, so going back
/// to a port just used works).
fn start_ftp(app: &AppHandle, s: &Settings, control: tether::Control, staging: PathBuf, importer: Arc<tether::Importer>) {
    let t = &app.state::<AppState>().tether;
    let wanted = s.tether.port;
    let mut ftp = lock(&t.ftp);
    if ftp.as_ref().is_some_and(|f| f.wanted == wanted && !f.thread.is_finished()) {
        return;
    }
    if let Some(old) = ftp.take() {
        control.stop();
        let _ = old.thread.join();
    }
    let ip = if loopback_only() { [127, 0, 0, 1] } else { [0, 0, 0, 0] };
    // Bound now, so a port that's taken is reported straight away, with the OS's reason.
    let listener = match tether::bind(std::net::SocketAddr::from((ip, wanted))) {
        Ok(l) => l,
        Err(e) => return fail(app, format!("{e:#}")),
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(wanted);
    *lock(&t.error) = None;
    track(app, |t| t.set_failed(None));
    let (app3, app4, app5) = (app.clone(), app.clone(), app.clone());
    let thread = std::thread::spawn(move || {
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
        if let Err(e) = tether::serve_bound_with(listener, &control, &staging, tether::STALL, on_upload, on_event) {
            fail(&app5, format!("{e:#}"));
        }
    });
    *ftp = Some(Ftp { wanted, port, thread });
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
/// loopback, no USB, whenever the Settings switch turns tethering on (a step switches it on and off,
/// so the rest of the run isn't tethered). The hook's port (0: one the OS picks, shown by
/// `tether_info`) is used while the settings keep the default port, and its login while the
/// settings have no password yet; a port or login typed in Settings is used as typed (the live
/// login and port steps). "New" password gives the hook's password.
fn test_tether_on() -> bool {
    std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() && std::env::var_os("SIFTSHOT_TEST_TETHER").is_some()
}
fn test_hook() -> Option<(u16, String, String)> {
    test_tether_on().then(|| parse_test_tether(&std::env::var("SIFTSHOT_TEST_TETHER").unwrap_or_default())).flatten()
}
fn test_tether(s: &mut Settings) {
    let Some((port, user, password)) = test_hook() else { return };
    s.tether.usb = false;
    if s.tether.port == siftshot::config::TetherSettings::default().port {
        s.tether.port = port;
    }
    if s.tether.password.is_empty() {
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
    let addresses = if loopback_only() {
        vec![tether::HostAddress { adapter: "loopback".into(), ip: "127.0.0.1".into(), kind: tether::AddressKind::Network }]
    } else {
        tether::host_addresses()
    };
    let (status, camera_used) = {
        let tr = lock(&t.tracker);
        (tr.status(std::time::SystemTime::now()), tr.camera_used().map(|i| i.to_string()))
    };
    let ftp = lock(&t.ftp);
    let serving = ftp.as_ref().filter(|f| !f.thread.is_finished());
    TetherInfo {
        host: if loopback_only() { Some("127.0.0.1".into()) } else { tether::local_ip().map(|i| i.to_string()) },
        addresses,
        camera_used,
        port: serving.map(|f| f.port).unwrap_or(s.tether.port),
        enabled: s.tether.enabled,
        status,
        user: s.tether.user,
        password: s.tether.password,
        running: s.tether.enabled && (serving.is_some() || lock(&t.importer).is_some()) && !t.paused.load(Ordering::SeqCst),
        error: lock(&t.error).clone(),
        segment: s.tether.segment,
        segment_day: s.tether.segment_day,
        usb: (s.tether.enabled && s.tether.usb)
            .then(|| t.usb.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|u| u.status()))
            .flatten(),
    }
}

/// A new password for the camera, made to be typed with its dial ("kmrt-vbza"). Settings saves it.
#[tauri::command]
#[specta::specta]
pub(crate) fn tether_new_password() -> String {
    test_hook().map(|(_, _, p)| p).unwrap_or_else(tether::new_password)
}

/// "Let the camera try again": lift every wrong-password lockout now (J7-08).
#[tauri::command]
#[specta::specta]
pub(crate) fn tether_unlock(app: AppHandle) {
    if let Some(c) = lock(&app.state::<AppState>().tether.control).as_ref() {
        c.unlock();
    }
    track(&app, |t| t.forget_login_problems());
}

/// Pause receiving from the tether bar (cameras are turned away; tethering stays on), or resume.
#[tauri::command]
#[specta::specta]
pub(crate) fn tether_pause(app: AppHandle, paused: bool) {
    app.state::<AppState>().tether.paused.store(paused, Ordering::SeqCst);
    apply_tether(&app);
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
