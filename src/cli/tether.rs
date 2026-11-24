//! Receiving shots from the camera while shooting (`tether`).

use crate::*;
use siftshot::tether;

pub fn run(port: Option<u16>) -> Result<()> {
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
    let importer = tether::Importer::start(staging.clone(), Settings::path(), |b| {
        if b.imported > 0 {
            println!("  filed {} into {}", b.imported, b.days.join(", "));
        }
        if b.skipped > 0 {
            println!("  {} left in staging (already in the library, or left out by your import rules)", b.skipped);
        }
        for e in &b.errors {
            eprintln!("  FAILED {e}");
        }
    });
    tether::serve(&t, &staging, move |p| {
        println!("  received {}", p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        importer.uploaded(p);
    })
}
