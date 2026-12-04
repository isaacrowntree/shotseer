//! Receiving shots while shooting, from one source at a time: the camera's FTP transfer, a camera
//! on USB, or a phone running Shutterdrop (`siftshot::tether`, `tether::phone`).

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
            tether::tether_phone_pair,
            tether::tether_phone_stop_pairing,
            tether::tether_phone_forget,
            tether::segment_rename,
        ] $($rest)*)
    };
}
use siftshot::config::TetherSource;
use siftshot::segments::Segment;
use siftshot::tether::phone::{self, PairingCode, PhoneControl, PhoneInfo, Phones};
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
    /// The phone receiver now serving (only while Phone is the source and tethering is on).
    phone: Mutex<Option<PhoneRun>>,
}

/// The phone receiver's thread, its switch, and its Bonjour advertisement.
struct PhoneRun {
    wanted: u16,
    port: u16,
    name: String,
    control: PhoneControl,
    thread: std::thread::JoinHandle<()>,
    /// Withdrawn when dropped.
    advert: Option<phone::Advert>,
}

impl PhoneRun {
    /// Stop serving and advertising; the port is free once this returns.
    fn stop(self) {
        drop(self.advert);
        self.control.stop();
        let _ = self.thread.join();
    }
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

/// [`track`], sending the status only if it changed (the phone receiver's once-a-second check).
fn track_if_changed(app: &AppHandle, f: impl FnOnce(&mut tether::Tracker)) {
    let state = app.state::<AppState>();
    let (before, after) = {
        let mut t = lock(&state.tether.tracker);
        let now = std::time::SystemTime::now();
        let before = t.status(now);
        f(&mut t);
        (before, t.status(now))
    };
    if before != after {
        let _ = TetherStatusEvent(after).emit(app);
    }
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
    let source = s.tether.source;
    if !enabled {
        t.paused.store(false, Ordering::SeqCst);
    }
    let paused = t.paused.load(Ordering::SeqCst);
    t.usb_on.store(enabled && source == TetherSource::Usb && !paused, Ordering::Relaxed);
    if let Some(c) = lock(&t.control).as_ref() {
        c.set_on(enabled && !paused);
    }
    if let Some(p) = lock(&t.phone).as_ref() {
        p.control.set_on(!paused);
    }
    // One source at a time: the others let go (their ports free, Bonjour withdrawn).
    if !enabled || source != TetherSource::Phone {
        stop_phone(app);
    }
    if source != TetherSource::Ftp {
        stop_ftp(app);
    }
    track(app, |t| {
        t.set_source(source);
        t.set_on(enabled);
        t.set_paused(paused);
    });
    crate::publish::live_follow(app, enabled, paused); // stream LIVEPUB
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
                    crate::publish::live_arrived(&b.paths);
                    let _ = TetherBatchEvent(b).emit(&app2);
                }));
                *imp = Some(i.clone());
                i
            }
        }
    };
    match source {
        TetherSource::Ftp => start_ftp(app, &s, control, staging, importer),
        TetherSource::Usb => {
            *lock(&t.error) = None;
            track(app, |t| t.set_failed(None));
            start_usb(app, &s);
        }
        TetherSource::Phone => start_phone(app, &s, staging, importer, paused),
    }
}

/// Stop the FTP part (another source was chosen): its port is let go.
fn stop_ftp(app: &AppHandle) {
    let t = &app.state::<AppState>().tether;
    if let Some(old) = lock(&t.ftp).take() {
        if let Some(c) = lock(&t.control).as_ref() {
            c.stop();
        }
        let _ = old.thread.join();
        *lock(&t.error) = None;
        track(app, |t| t.set_failed(None));
    }
}

/// Stop the phone receiver: its port is let go and its Bonjour advertisement withdrawn.
fn stop_phone(app: &AppHandle) {
    let t = &app.state::<AppState>().tether;
    let old = lock(&t.phone).take();
    if let Some(old) = old {
        old.stop();
        *lock(&t.error) = None;
        track(app, |t| t.set_failed(None));
    }
}

/// A shot arrived from any source: say so, and hand it to the importer.
fn arrived(app: &AppHandle, importer: &tether::Importer, p: PathBuf) {
    let _ = TetherReceivedEvent(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).emit(app);
    track(app, |t| t.received(std::time::SystemTime::now()));
    importer.uploaded(p);
}

/// Start the phone receiver (Shutterdrop's protocol), or restart it on a new port. It's advertised
/// over Bonjour only while it runs, and never under test (loopback only: no Local Network prompt).
/// With no phone paired yet, pairing opens straight away (as Shutterdrop's own receiver does).
fn start_phone(app: &AppHandle, s: &Settings, staging: PathBuf, importer: Arc<tether::Importer>, paused: bool) {
    let t = &app.state::<AppState>().tether;
    let wanted = s.tether.phone_port;
    let mut run = lock(&t.phone);
    if run.as_ref().is_some_and(|r| r.wanted == wanted && !r.thread.is_finished()) {
        return;
    }
    if let Some(old) = run.take() {
        old.stop();
    }
    let ip = if loopback_only() { [127, 0, 0, 1] } else { [0, 0, 0, 0] };
    let listener = match phone::bind(std::net::SocketAddr::from((ip, wanted))) {
        Ok(l) => l,
        Err(e) => {
            drop(run);
            return fail(app, format!("{e:#}"));
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(wanted);
    *lock(&t.error) = None;
    track(app, |t| t.set_failed(None));
    let name = phone::instance_name(&s.sync.device_name);
    let phones = Phones::beside_settings();
    if phones.list().is_empty() && phones.pairing().is_none() {
        let _ = phones.open_pairing();
    }
    let control = PhoneControl::new(phones.clone(), &name);
    control.set_on(!paused);
    let (app3, app4, app5, c2, st) = (app.clone(), app.clone(), app.clone(), control.clone(), staging.clone());
    let thread = std::thread::spawn(move || {
        let on_upload = move |p: PathBuf| arrived(&app3, &importer, p);
        // Phones ping every 8 s: the bar hears only what changes.
        let on_event = move |e: phone::PhoneEvent| track_if_changed(&app4, |t| t.phone(&e, std::time::SystemTime::now()));
        if let Err(e) = phone::serve_bound(listener, &c2, &st, tether::STALL, on_upload, on_event) {
            fail(&app5, format!("{e:#}"));
        }
    });
    // The pairing window lives in a file the CLI can open too, and phones drop off when they stop
    // pinging: check both every second while serving.
    let (app6, c3) = (app.clone(), control.clone());
    std::thread::spawn(move || {
        while !c3.is_stopped() {
            let p = c3.phones().pairing();
            track_if_changed(&app6, |t| t.set_pairing(p));
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    let advert = if loopback_only() {
        None
    } else {
        match phone::advertise(&name, port) {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!("siftshot: phones can't find this computer over Bonjour: {e:#}");
                None
            }
        }
    };
    *run = Some(PhoneRun { wanted, port, name, control, thread, advert });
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
        let on_upload = move |p: PathBuf| arrived(&app3, &importer, p);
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
    let (TetherSource::Usb, None, Some(importer), Some(staging)) = (s.tether.source, usb.as_ref(), importer, tether::staging_dir(s)) else {
        return;
    };
    let app2 = app.clone();
    let rx = Arc::new(tether::usb::UsbReceiver::start(staging, t.usb_on.clone(), move |p| arrived(&app2, &importer, p)));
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
/// login and port steps). "New" password gives the hook's password. Phones: on a port the OS
/// picks (loopback, never advertised) while the settings keep the default phone port.
fn test_tether_on() -> bool {
    std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() && std::env::var_os("SIFTSHOT_TEST_TETHER").is_some()
}
fn test_hook() -> Option<(u16, String, String)> {
    test_tether_on().then(|| parse_test_tether(&std::env::var("SIFTSHOT_TEST_TETHER").unwrap_or_default())).flatten()
}
fn test_tether(s: &mut Settings) {
    let Some((port, user, password)) = test_hook() else { return };
    if s.tether.source == TetherSource::Usb {
        s.tether.source = TetherSource::Ftp;
    }
    if s.tether.port == siftshot::config::TetherSettings::default().port {
        s.tether.port = port;
    }
    if s.tether.phone_port == siftshot::config::TetherSettings::default().phone_port {
        s.tether.phone_port = 0;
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
    let phone = (s.tether.source == TetherSource::Phone).then(|| {
        let run = lock(&t.phone);
        let run = run.as_ref().filter(|r| !r.thread.is_finished());
        let phones = Phones::beside_settings();
        PhoneInfo {
            port: run.map(|r| r.port).unwrap_or(s.tether.phone_port),
            name: run.map(|r| r.name.clone()).unwrap_or_else(|| phone::instance_name(&s.sync.device_name)),
            advertised: run.is_some_and(|r| r.advert.is_some()),
            pairing: phones.pairing(),
            phones: phones.list(),
            online: lock(&t.tracker).phones_online(std::time::SystemTime::now()).into_iter().map(|(n, _)| n).collect(),
        }
    });
    let phone_serving = lock(&t.phone).as_ref().is_some_and(|r| !r.thread.is_finished());
    TetherInfo {
        host: if loopback_only() { Some("127.0.0.1".into()) } else { tether::local_ip().map(|i| i.to_string()) },
        addresses,
        camera_used,
        port: serving.map(|f| f.port).unwrap_or(s.tether.port),
        enabled: s.tether.enabled,
        status,
        user: s.tether.user,
        password: s.tether.password,
        running: s.tether.enabled
            && (serving.is_some() || phone_serving || lock(&t.importer).is_some())
            && !t.paused.load(Ordering::SeqCst),
        error: lock(&t.error).clone(),
        segment: s.tether.segment,
        segment_day: s.tether.segment_day,
        source: s.tether.source,
        phone,
        usb: (s.tether.enabled && s.tether.source == TetherSource::Usb)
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

/// Phones: show a new pairing code (any code shown before stops working). Works whether or not the
/// receiver is running: the code lives beside the settings.
#[tauri::command]
#[specta::specta]
pub(crate) fn tether_phone_pair(app: AppHandle) -> Res<PairingCode> {
    let code = Phones::beside_settings().open_pairing().map_err(err)?;
    let c = code.clone();
    track(&app, |t| t.set_pairing(Some(c)));
    Ok(code)
}

/// Phones: stop showing the code.
#[tauri::command]
#[specta::specta]
pub(crate) fn tether_phone_stop_pairing(app: AppHandle) -> Res<()> {
    Phones::beside_settings().close_pairing().map_err(err)?;
    track(&app, |t| t.set_pairing(None));
    Ok(())
}

/// Phones: forget one (its token stops working at once; it pairs again with a new code).
#[tauri::command]
#[specta::specta]
pub(crate) fn tether_phone_forget(id: String) -> Res<()> {
    let gone = Phones::beside_settings().forget(Some(&id)).map_err(err)?;
    if gone.is_empty() {
        return Err("That phone isn't paired.".into());
    }
    Ok(())
}

fn importer(state: &AppState) -> Res<Arc<tether::Importer>> {
    state
        .tether
        .importer
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .ok_or_else(|| Problem::said("Receiving from the camera is off."))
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
