//! A stand-in for the cut-out worker, for tests (`shotseer tools fake-masks`, a hidden command;
//! `SHOTSEER_TEST_MASK_WORKER` runs it): the same JSON lines as `birefnet_worker.py`, no model. Its
//! "cut-out" is every pixel whose red is over half. `SHOTSEER_FAKE_MASKS` changes its behaviour
//! (comma-separated): `no-model` (says it couldn't load and exits 3), `slow=<ms>` per picture,
//! `die-after=<n>` (exits after n pictures, mid-session), `hang` (never answers a picture),
//! `garbage` (writes a file that isn't a picture), `bad-size` (a mask half the picture's size). Each answer carries its process id, so a
//! test sees whether the worker stayed loaded.

use serde_json::json;
use std::io::{BufRead, Write};

fn flags() -> Vec<String> {
    std::env::var("SHOTSEER_FAKE_MASKS").unwrap_or_default().split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

fn value(name: &str) -> Option<u64> {
    flags().iter().find_map(|f| f.strip_prefix(&format!("{name}=")).and_then(|v| v.parse().ok()))
}

fn say(v: serde_json::Value) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{v}");
    let _ = o.flush();
}

/// Run the fake worker on stdin/stdout; the process's exit code.
pub fn main() -> i32 {
    if flags().iter().any(|f| f == "no-model") {
        say(json!({ "ready": false, "error": "fake: no model" }));
        return 3;
    }
    let pid = std::process::id();
    say(json!({ "ready": true, "device": "fake", "load_ms": 0, "pid": pid }));
    let mut done = 0u64;
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        if value("die-after").is_some_and(|n| done >= n) {
            return 1;
        }
        let req: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
        let id = req.get("id").cloned().unwrap_or_default();
        if let Some(ms) = value("slow") {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        if flags().iter().any(|f| f == "hang") {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        }
        let r = (|| -> anyhow::Result<()> {
            let input = req.get("image").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("no image"))?;
            let out = req.get("out").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("no out"))?;
            let img = image::open(input)?.to_rgb8();
            let m = image::GrayImage::from_fn(img.width(), img.height(), |x, y| {
                image::Luma([if img.get_pixel(x, y)[0] > 127 { 255 } else { 0 }])
            });
            let part = format!("{out}.part");
            if flags().iter().any(|f| f == "garbage") {
                std::fs::write(&part, b"not a picture")?;
            } else if flags().iter().any(|f| f == "bad-size") {
                image::imageops::resize(&m, (m.width() / 2).max(1), (m.height() / 2).max(1), image::imageops::FilterType::Nearest)
                    .save_with_format(&part, image::ImageFormat::Png)?;
            } else {
                m.save_with_format(&part, image::ImageFormat::Png)?;
            }
            std::fs::rename(&part, out)?;
            Ok(())
        })();
        done += 1;
        match r {
            Ok(()) => say(json!({ "id": id, "ok": true, "ms": 1, "pid": pid })),
            Err(e) => say(json!({ "id": id, "error": e.to_string(), "pid": pid })),
        }
    }
    0
}
