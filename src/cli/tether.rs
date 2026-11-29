//! Receiving shots from the camera while shooting (`tether`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::config::TetherSource;
use siftshot::tether;
use siftshot::tether::phone::{self, PairedPhone, PhoneControl, PhoneEvent, Phones};

/// One line of `tether --json`: "ready" (where the camera or phone connects, `message` the source:
/// "ftp", "usb", "phone"; never the password or pairing code), "received", "filed", "segment", "usb",
/// "phone" (pairings, refusals, stalled shots), "error".
#[derive(Serialize, JsonSchema, Default)]
pub struct TetherEvent {
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filed: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

fn ev(e: TetherEvent) {
    if out::json() {
        let name = e.event.clone();
        out::event(&name, &e);
    }
}

pub fn run(port: Option<u16>, source: Option<crate::SourceArg>, show_password: bool) -> Result<()> {
    run_with(port, source, show_password, None)
}

/// What else hears each filed batch (`publish nexxara live`).
pub type OnBatch = std::sync::Arc<dyn Fn(&tether::Batch) + Send + Sync>;

/// [`run`], telling `on_batch` about each batch the importer files.
pub fn run_with(port: Option<u16>, source: Option<crate::SourceArg>, show_password: bool, on_batch: Option<OnBatch>) -> Result<()> {
    let mut s = Settings::load();
    let Some(staging) = tether::staging_dir(&s) else {
        return Err(fail_hint(
            Code::NoLibrary,
            "No photo library set.",
            "Run `siftshot import --photos DIR --save` once, or choose it in the app.",
        ));
    };
    let source = match source {
        Some(crate::SourceArg::Ftp) => TetherSource::Ftp,
        Some(crate::SourceArg::Usb) => TetherSource::Usb,
        Some(crate::SourceArg::Phone) => TetherSource::Phone,
        None => s.tether.source,
    };
    let mut changed = tether::ensure_password(&mut s.tether);
    if let Some(p) = port {
        changed |= s.tether.port != p;
        s.tether.port = p;
    }
    if changed {
        s.save()?;
    }
    let importer = std::sync::Arc::new(tether::Importer::start(staging.clone(), Settings::path(), move |b| {
        if let Some(f) = &on_batch {
            f(&b);
        }
        if b.imported > 0 {
            say!("  filed {} into {}", b.imported, b.days.join(", "));
            ev(TetherEvent { event: "filed".into(), filed: Some(b.imported), days: Some(b.days.clone()), ..Default::default() });
        }
        if b.skipped > 0 {
            say!("  {} left in staging (already in the library, or left out by your import rules)", b.skipped);
        }
        for e in &b.errors {
            eprintln!("  FAILED {e}");
            ev(TetherEvent { event: "error".into(), message: Some(e.clone()), ..Default::default() });
        }
    }));
    let keys = importer.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let line = line.trim();
            let split = |t: &str| match t.split_once('@') {
                Some((n, p)) => (Some(n.trim().to_string()), Some(p.trim().to_string())),
                None => (Some(t.trim().to_string()), None),
            };
            if line == "." {
                keys.end_segments();
                say!("  → new shots go to the day folder");
            } else if let Some(rest) = line.strip_prefix('=') {
                let (n, p) = split(rest);
                match keys.name_segment(n, p) {
                    Ok(seg) => say!("  → this segment is now \"{}\"", seg.folder_name()),
                    Err(e) => eprintln!("  can't name it: {e:#}"),
                }
            } else {
                let (n, p) = if line.is_empty() { (None, None) } else { split(line) };
                match keys.new_segment(n, p) {
                    Some(seg) => say!("  → new shots go to segment \"{}\"", seg.folder_name()),
                    None => eprintln!("  can't start a segment: no photo library set"),
                }
            }
        }
    });
    let segments_help = || {
        say!("Segments: Enter starts the next one · type a name first to name it (\"Portraits @ Garden\" adds a place)");
        say!("          \"= Name @ Place\" names the current one · \".\" goes back to the day folder");
    };
    match source {
        TetherSource::Ftp => {
            let t = s.tether.clone();
            let host = tether::local_ip().map(|i| i.to_string()).unwrap_or_else(|| "this computer's address".into());
            // J14-12: the password only to a person at a terminal (or when asked), never into logs or JSON.
            let password = if (show_password || out::can_ask()) && !out::json() {
                t.password.clone()
            } else {
                "(hidden: see Siftshot ▸ Settings ▸ Tethering, or pass --show-password)".into()
            };
            ev(TetherEvent {
                event: "ready".into(),
                host: Some(host.clone()),
                port: Some(t.port),
                user: Some(t.user.clone()),
                message: Some("ftp".into()),
                ..Default::default()
            });
            say!("On the camera: MENU → Network → Transfer/Remote → FTP Transfer Func. → Server Setting:");
            say!("  Host Name  {host}\n  Port       {}\n  User       {}\n  Password   {password}", t.port, t.user);
            say!(
                "  Secure Protocol Off, Passive Mode On. Then FTP Function On, and Auto FTP Transfer On to send each shot as you take it."
            );
            say!("Waiting for the camera… (Ctrl+C to stop)");
            segments_help();
            tether::serve(&t, &staging, move |p| {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                say!("  received {name}");
                ev(TetherEvent { event: "received".into(), file: Some(name), ..Default::default() });
                importer.uploaded(p);
            })
        }
        TetherSource::Usb => {
            ev(TetherEvent { event: "ready".into(), message: Some("usb".into()), ..Default::default() });
            say!("Waiting for a camera on USB… (Ctrl+C to stop)");
            segments_help();
            // Any camera plugged in (Windows Portable Devices, ImageCaptureCore); the main thread
            // belongs to ImageCaptureCore's run loop on macOS.
            let usb = tether::usb::UsbReceiver::start(staging, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)), move |p| {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                say!("  received {name} over USB");
                ev(TetherEvent { event: "received".into(), file: Some(name), message: Some("usb".into()), ..Default::default() });
                importer.uploaded(p);
            });
            std::thread::spawn(move || {
                let mut shown = String::new();
                loop {
                    let st = usb.status();
                    let names: Vec<&str> = st.cameras.iter().map(|c| c.name.as_str()).collect();
                    let now = match st.error {
                        Some(e) if !st.available => format!("USB: not receiving ({e})"),
                        _ if names.is_empty() => "USB: no camera connected yet".into(),
                        _ => format!("USB: {} connected", names.join(", ")),
                    };
                    if now != shown {
                        say!("{now}");
                        ev(TetherEvent { event: "usb".into(), message: Some(now.clone()), ..Default::default() });
                        shown = now;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            });
            tether::usb::run_main_loop()
        }
        TetherSource::Phone => serve_phones(&s, &staging, importer),
    }
}

/// `tether --source phone`: Shutterdrop's receiver protocol on the phone port, advertised over Bonjour
/// while it runs (never under `SIFTSHOT_TEST_INSTANCE`: loopback only, no Local Network prompt).
fn serve_phones(s: &Settings, staging: &std::path::Path, importer: std::sync::Arc<tether::Importer>) -> Result<()> {
    let phones = Phones::beside_settings();
    if phones.list().is_empty() && phones.pairing().is_none() {
        phones.open_pairing()?;
    }
    let listener = phone::bind(phone::listen_addr(s.tether.phone_port))?;
    let port = listener.local_addr()?.port();
    let name = phone::instance_name(&s.sync.device_name);
    let _advert = match phone::advertise(&name, port) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Phones can't find this computer over Bonjour ({e:#}).");
            None
        }
    };
    let host = tether::local_ip().map(|i| i.to_string());
    ev(TetherEvent { event: "ready".into(), host: host.clone(), port: Some(port), message: Some("phone".into()), ..Default::default() });
    say!("Receiving from phones as \"{name}\" on port {port}. In Shutterdrop, tap this computer.");
    match phones.pairing() {
        // The code is for the person at this terminal (`phone pair --json` gives it to scripts).
        Some(p) if !out::json() => say!("  Pairing code: {} (works once, for 5 minutes)", phone::spaced(&p.code)),
        _ => {}
    }
    for p in phones.list() {
        say!("  paired: {}", p.name);
    }
    say!("Waiting for a phone… (Ctrl+C to stop; `siftshot phone pair` shows a code for another phone)");
    say!("Segments: Enter starts the next one · \"= Name @ Place\" names it · \".\" goes back to the day folder");
    let control = PhoneControl::new(phones, &name);
    phone::serve_bound(
        listener,
        &control,
        staging,
        tether::STALL,
        move |p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            say!("  received {name}");
            ev(TetherEvent { event: "received".into(), file: Some(name), message: Some("phone".into()), ..Default::default() });
            importer.uploaded(p);
        },
        |e| {
            let line = match &e {
                PhoneEvent::Paired { phone, ip } => Some(format!("paired with {phone} ({ip})")),
                PhoneEvent::WrongCode { ip, left } => Some(format!("wrong pairing code from {ip} ({left} tries left)")),
                PhoneEvent::CodeBurned { ip } => Some(format!("too many wrong codes from {ip}: run `siftshot phone pair` for a new one")),
                PhoneEvent::Unpaired { ip } => Some(format!("refused a shot from {ip}: that phone isn't paired here")),
                PhoneEvent::Stalled { ip, why } => Some(format!("a shot from {ip} stopped: {why} (the phone sends it again)")),
                PhoneEvent::Seen { .. } => None,
            };
            if let Some(l) = line {
                say!("  {l}");
                ev(TetherEvent { event: "phone".into(), message: Some(l), ..Default::default() });
            }
        },
    )
}

/// `phone status`.
#[derive(Serialize, JsonSchema)]
pub struct PhoneStatusOut {
    /// The source tethering uses (Settings).
    pub source: TetherSource,
    /// Tethering is switched on in Settings.
    pub enabled: bool,
    /// The port phones send to.
    pub port: u16,
    /// A pairing code is shown until then (milliseconds since 1970); the code itself only from `phone pair`.
    pub pairing_until_ms: Option<f64>,
    pub phones: Vec<PairedPhone>,
}

/// `phone pair`.
#[derive(Serialize, JsonSchema)]
pub struct PhonePairOut {
    /// The 6-digit code to type in Shutterdrop (null in a dry run).
    pub code: Option<String>,
    /// It works until then (milliseconds since 1970), once.
    pub until_ms: Option<f64>,
    /// The receiver taking it: Phone is the source and tethering is on (else run `siftshot tether --source phone`).
    pub receiver_on: bool,
    pub dry_run: bool,
}

/// `phone forget`.
#[derive(Serialize, JsonSchema)]
pub struct PhoneForgetOut {
    pub forgotten: Vec<PairedPhone>,
    pub dry_run: bool,
}

fn ago(ms: Option<f64>) -> String {
    let Some(ms) = ms else { return "no shot yet".into() };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
    let s = ((now - ms) / 1000.0).max(0.0) as u64;
    match s {
        0..60 => format!("last shot {s} s ago"),
        60..3600 => format!("last shot {} min ago", s / 60),
        3600..86400 => format!("last shot {} h ago", s / 3600),
        _ => format!("last shot {} days ago", s / 86400),
    }
}

/// `siftshot phone status|pair|forget`.
pub fn phone(cmd: crate::PhoneCmd) -> Result<()> {
    let s = Settings::load();
    let phones = Phones::beside_settings();
    let receiver_on = s.tether.enabled && s.tether.source == TetherSource::Phone;
    match cmd {
        crate::PhoneCmd::Status => {
            let list = phones.list();
            let pairing = phones.pairing();
            say!(
                "Phones: {} (port {})",
                if receiver_on {
                    "receiving"
                } else {
                    "not the tether source (Settings ▸ Tethering, or `siftshot tether --source phone`)"
                },
                s.tether.phone_port
            );
            if list.is_empty() {
                say!("  No phone paired: `siftshot phone pair` shows a code.");
            }
            for p in &list {
                say!("  {}  ({}, {})  id {}", p.name, ago(p.last_ms), p.address.as_deref().unwrap_or("?"), p.id);
            }
            if pairing.is_some() {
                say!("  A pairing code is being shown.");
            }
            if out::json() {
                out::emit(
                    "phone status",
                    &PhoneStatusOut {
                        source: s.tether.source,
                        enabled: s.tether.enabled,
                        port: s.tether.phone_port,
                        pairing_until_ms: pairing.map(|p| p.until_ms),
                        phones: list,
                    },
                )?;
            }
            Ok(())
        }
        crate::PhoneCmd::Pair { dry_run } => {
            let code = if dry_run {
                say!("Would show a new pairing code (any code shown before stops working). Nothing changed.");
                None
            } else {
                let c = phones.open_pairing()?;
                say!("Pairing code: {}", phone::spaced(&c.code));
                say!("In Shutterdrop, tap this computer and type it. It works once, for 5 minutes.");
                Some(c)
            };
            if !receiver_on {
                say!(
                    "Note: phones are not the tether source: start `siftshot tether --source phone`, or choose Phone in Siftshot ▸ Settings ▸ Tethering."
                );
            }
            if out::json() {
                out::emit(
                    "phone pair",
                    &PhonePairOut { code: code.as_ref().map(|c| c.code.clone()), until_ms: code.map(|c| c.until_ms), receiver_on, dry_run },
                )?;
            }
            Ok(())
        }
        crate::PhoneCmd::Forget { phone: which, all, dry_run, yes } => {
            if all == which.is_some() {
                return Err(fail(Code::Usage, "name one phone, or --all"));
            }
            let list = phones.list();
            let chosen: Vec<PairedPhone> = list.into_iter().filter(|p| which.as_deref().is_none_or(|w| p.id == w || p.name == w)).collect();
            if chosen.is_empty() && which.is_some() {
                return Err(fail_hint(
                    Code::NotFound,
                    format!("No paired phone is called {:?}.", which.unwrap_or_default()),
                    "`siftshot phone status` lists them.",
                ));
            }
            let names = chosen.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
            let forgotten = if dry_run {
                say!("Would forget {}. Nothing changed.", if names.is_empty() { "no phone" } else { &names });
                chosen
            } else if chosen.is_empty() {
                say!("No phone is paired.");
                vec![]
            } else {
                out::confirm(&format!("Forget {names}? Its shots are refused until it pairs again."), yes)?;
                let gone = phones.forget(which.as_deref())?;
                say!("Forgot {}.", gone.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", "));
                gone
            };
            if out::json() {
                out::emit("phone forget", &PhoneForgetOut { forgotten, dry_run })?;
            }
            Ok(())
        }
    }
}

#[derive(Serialize, JsonSchema)]
pub struct SegmentsOut {
    pub day: PathBuf,
    pub segments: Vec<SegmentOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct SegmentOut {
    pub number: u32,
    pub folder: String,
    pub shots: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct RenameOut {
    pub from: PathBuf,
    pub to: PathBuf,
    pub dry_run: bool,
}

/// `siftshot segment list|rename`: the numbered sub-folders of a day.
pub fn segment(cmd: crate::SegmentCmd) -> Result<()> {
    match cmd {
        crate::SegmentCmd::List { day } => {
            let segs = siftshot::segments::list(&day);
            if segs.is_empty() {
                say!("{} has no segments", day.display());
            }
            let mut o = SegmentsOut { day: day.clone(), segments: vec![] };
            for (s, p) in segs {
                let n = siftshot::browse::shots_in(&p).len();
                let folder = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                say!("  {:>3}  {folder}  ({n} shots)", s.number);
                o.segments.push(SegmentOut { number: s.number, folder, shots: n });
            }
            if out::json() {
                out::emit("segment list", &o)?;
            }
            Ok(())
        }
        crate::SegmentCmd::Rename { day, number, name, place, dry_run } => {
            let library = siftshot::library::root_of(&day.join("x"))
                .ok_or_else(|| fail(Code::NotALibrary, format!("{} isn't in a siftshot library", day.display())))?;
            let from = siftshot::segments::find(&day, number)
                .ok_or_else(|| fail(Code::NotFound, format!("segment {number:02} has no folder in {}", day.display())))?;
            let to = if dry_run {
                let to = day.join(siftshot::segments::Segment { number, name, place }.folder_name());
                say!("Would rename {} to {} (dry run: nothing changed)", from.display(), to.display());
                to
            } else {
                let s = Settings::load();
                let to =
                    siftshot::segments::rename(&library, &day, number, name, place, siftshot::config::lightroom_catalog(&s).as_deref())?;
                say!("Renamed to {}", to.display());
                to
            };
            if out::json() {
                out::emit("segment rename", &RenameOut { from, to, dry_run })?;
            }
            Ok(())
        }
    }
}
