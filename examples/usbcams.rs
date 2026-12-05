//! The USB camera stack on its own: lists cameras as they connect and prints every event they send
//! (`shotseer::tether::usb`). With a folder, also downloads each new file there.
//!
//!   cargo run --release --example usbcams -- [seconds=60] [download-dir]
//!
//! Windows: Windows Portable Devices. macOS: ImageCaptureCore (the main thread runs the run loop).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use shotseer::tether::usb::{self, UsbEvent};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(60);
    let dir = args.next().map(PathBuf::from);
    let (tx, rx) = std::sync::mpsc::channel();
    let backend = match usb::watch(tx) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("USB receiving isn't available: {e:#}");
            std::process::exit(1);
        }
    };
    println!("Watching for cameras for {secs} s…");
    let watch = move || {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut n = 0;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            let Ok(ev) = rx.recv_timeout(left) else { break };
            println!("{ev:?}");
            if let (UsbEvent::Added { device, object }, Some(dir)) = (&ev, &dir) {
                n += 1;
                let to = dir.join(format!(".usbcams-{n}.part"));
                match backend.download(device, object, &to) {
                    Ok(Some(name)) => {
                        let len = std::fs::metadata(&to).map(|m| m.len()).unwrap_or(0);
                        let _ = std::fs::rename(&to, dir.join(&name));
                        println!("  downloaded {name} ({len} bytes)");
                    }
                    Ok(None) => println!("  not a file"),
                    Err(e) => println!("  failed: {e:#}"),
                }
            }
        }
        println!("Done.");
        std::process::exit(0);
    };
    if cfg!(target_os = "macos") {
        std::thread::spawn(watch);
        usb::run_main_loop();
    } else {
        watch();
    }
}
