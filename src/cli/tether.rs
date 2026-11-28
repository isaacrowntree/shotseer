//! Receiving shots from the camera while shooting (`tether`).

use crate::*;
use siftshot::tether;

pub fn run(port: Option<u16>, no_usb: bool) -> Result<()> {
    let mut s = Settings::load();
    let Some(staging) = tether::staging_dir(&s) else {
        bail!("set a photo library first (run `siftshot import` once, or choose it in the app)");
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
    println!("On the camera: MENU → Network → Transfer/Remote → FTP Transfer Func. → Server Setting:");
    println!("  Host Name  {host}\n  Port       {}\n  User       {}\n  Password   {}", t.port, t.user, t.password);
    println!("  Secure Protocol Off, Passive Mode On. Then FTP Function On, and Auto FTP Transfer On to send each shot as you take it.");
    println!("Waiting for the camera… (Ctrl+C to stop)");
    println!("Segments: Enter starts the next one · type a name first to name it (\"Portraits @ Garden\" adds a place)");
    println!("          \"= Name @ Place\" names the current one · \".\" goes back to the day folder");
    let importer = std::sync::Arc::new(tether::Importer::start(staging.clone(), Settings::path(), |b| {
        if b.imported > 0 {
            println!("  filed {} into {}", b.imported, b.days.join(", "));
        }
        if b.skipped > 0 {
            println!("  {} left in staging (already in the library, or left out by your import rules)", b.skipped);
        }
        for e in &b.errors {
            eprintln!("  FAILED {e}");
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
                println!("  → new shots go to the day folder");
            } else if let Some(rest) = line.strip_prefix('=') {
                let (n, p) = split(rest);
                match keys.name_segment(n, p) {
                    Ok(seg) => println!("  → this segment is now \"{}\"", seg.folder_name()),
                    Err(e) => eprintln!("  can't name it: {e:#}"),
                }
            } else {
                let (n, p) = if line.is_empty() { (None, None) } else { split(line) };
                match keys.new_segment(n, p) {
                    Some(seg) => println!("  → new shots go to segment \"{}\"", seg.folder_name()),
                    None => eprintln!("  can't start a segment: no photo library set"),
                }
            }
        }
    });
    let imp = importer.clone();
    let serve = move || {
        tether::serve(&t, &staging, move |p| {
            println!("  received {}", p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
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
        println!("  received {} over USB", p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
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
                println!("{now}");
                shown = now;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
    tether::usb::run_main_loop()
}

/// `siftshot segment list|rename`: the numbered sub-folders of a day.
pub fn segment(cmd: crate::SegmentCmd) -> Result<()> {
    match cmd {
        crate::SegmentCmd::List { day } => {
            let segs = siftshot::segments::list(&day);
            if segs.is_empty() {
                println!("{} has no segments", day.display());
            }
            for (s, p) in segs {
                let n = siftshot::browse::shots_in(&p).len();
                println!("  {:>3}  {}  ({n} shots)", s.number, p.file_name().unwrap_or_default().to_string_lossy());
            }
            Ok(())
        }
        crate::SegmentCmd::Rename { day, number, name, place } => {
            let library =
                siftshot::library::root_of(&day.join("x")).ok_or_else(|| anyhow::anyhow!("that folder isn't in a siftshot library"))?;
            let s = Settings::load();
            let to = siftshot::segments::rename(&library, &day, number, name, place, siftshot::config::lightroom_catalog(&s).as_deref())?;
            println!("Renamed to {}", to.display());
            Ok(())
        }
    }
}
