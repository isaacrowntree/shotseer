//! Receiving shots from the camera while shooting (`tether`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::tether;

/// One line of `tether --json`: "ready" (where the camera connects; never the password), "received",
/// "filed", "segment", "usb", "error".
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

pub fn run(port: Option<u16>, no_usb: bool, show_password: bool) -> Result<()> {
    let mut s = Settings::load();
    let Some(staging) = tether::staging_dir(&s) else {
        return Err(fail_hint(
            Code::NoLibrary,
            "No photo library set.",
            "Run `siftshot import --photos DIR --save` once, or choose it in the app.",
        ));
    };
    let mut changed = tether::ensure_password(&mut s.tether);
    if let Some(p) = port {
        changed |= s.tether.port != p;
        s.tether.port = p;
    }
    if changed {
        s.save()?;
    }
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
        ..Default::default()
    });
    say!("On the camera: MENU → Network → Transfer/Remote → FTP Transfer Func. → Server Setting:");
    say!("  Host Name  {host}\n  Port       {}\n  User       {}\n  Password   {password}", t.port, t.user);
    say!("  Secure Protocol Off, Passive Mode On. Then FTP Function On, and Auto FTP Transfer On to send each shot as you take it.");
    say!("Waiting for the camera… (Ctrl+C to stop)");
    say!("Segments: Enter starts the next one · type a name first to name it (\"Portraits @ Garden\" adds a place)");
    say!("          \"= Name @ Place\" names the current one · \".\" goes back to the day folder");
    let importer = std::sync::Arc::new(tether::Importer::start(staging.clone(), Settings::path(), |b| {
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
    let imp = importer.clone();
    let serve = move || {
        tether::serve(&t, &staging, move |p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            say!("  received {name}");
            ev(TetherEvent { event: "received".into(), file: Some(name), ..Default::default() });
            imp.uploaded(p);
        })
    };
    if !s.tether.usb || no_usb {
        return serve();
    }
    // USB too: any camera plugged in (Windows Portable Devices, ImageCaptureCore). FTP runs on its
    // own thread (the main thread belongs to ImageCaptureCore's run loop on macOS).
    std::thread::spawn(move || {
        if let Err(e) = serve() {
            eprintln!("FTP: not receiving ({e:#}); USB still is");
        }
    });
    let Some(staging) = tether::staging_dir(&s) else { bail!("set a photo library first") };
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
