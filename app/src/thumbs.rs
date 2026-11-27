//! `thumb://` protocol: small, oriented, cached JPEG thumbnails for any
//! photo or clip, served from a bounded worker pool so a big grid doesn't
//! hammer the card reader with hundreds of parallel reads.
//!
//! URL: thumb://localhost/<percent-encoded absolute path>?w=<max px>[&s=<size>&m=<mtime secs>]
//! (`s`/`m`: the file as last catalogued, so an unplugged library's thumbnails still come from the cache).

use image::RgbImage;
use percent_encoding::percent_decode_str;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;
use tauri::UriSchemeResponder;
use tauri::http::{Request, Response};

type Job = (Request<Vec<u8>>, UriSchemeResponder);

pub struct Pool {
    tx: Mutex<Sender<Job>>,
}

impl Pool {
    pub fn new() -> Self {
        let (tx, rx) = channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        for _ in 0..n {
            let rx = rx.clone();
            std::thread::spawn(move || {
                loop {
                    let job = rx.lock().unwrap_or_else(|p| p.into_inner()).recv();
                    let Ok((req, resp)) = job else { break };
                    // A decoder panic on one damaged file costs that thumbnail, never the worker.
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&req)))
                        .unwrap_or_else(|_| Response::builder().status(500).body(vec![]).unwrap());
                    resp.respond(r);
                }
            });
        }
        Pool { tx: Mutex::new(tx) }
    }

    pub fn serve(&self, req: Request<Vec<u8>>, resp: UriSchemeResponder) {
        let _ = self.tx.lock().unwrap_or_else(|p| p.into_inner()).send((req, resp));
    }
}

fn handle(req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let uri = req.uri();
    let raw = uri.path().trim_start_matches('/');
    let origin = req.headers().get("Origin").and_then(|o| o.to_str().ok()).unwrap_or("");
    let cors = if APP_ORIGINS.contains(&origin) { origin } else { "null" }.to_string();
    // Local files only: a \\server\share path would make Windows send credentials to that server.
    let Some(path) = crate::paths::local_path(&percent_decode_str(raw).decode_utf8_lossy()) else {
        return Response::builder().status(403).header("Access-Control-Allow-Origin", &cors).body(vec![]).unwrap();
    };
    // Hands off a card while it's being ejected (an open file would make the eject fail).
    if crate::platform::being_ejected(&path) {
        return Response::builder().status(503).header("Access-Control-Allow-Origin", &cors).body(vec![]).unwrap();
    }
    let w: u32 = uri
        .query()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("w=")))
        .and_then(|v| v.parse().ok())
        .unwrap_or(480)
        .clamp(64, 8192);
    // stream LIB: an offline library's file is gone; the catalog's size and mtime find its cached thumbnail.
    let q = |k: &str| uri.query().and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix(k))).and_then(|v| v.parse::<u64>().ok());
    let seen = q("s=").zip(q("m="));
    match thumbnail_seen(&path, w, seen) {
        Some(bytes) => Response::builder()
            .header("Content-Type", "image/jpeg")
            .header("Cache-Control", "max-age=31536000, immutable")
            .header("Access-Control-Allow-Origin", &cors)
            .header("Vary", "Origin")
            .body(bytes)
            .unwrap(),
        // stream MAC: a photo this computer can't decode (HEIF on Windows) gets a tile that says so.
        None if siftshot::preview::undecodable(&path).is_some() => Response::builder()
            .header("Content-Type", "image/svg+xml")
            .header("Access-Control-Allow-Origin", &cors)
            .body(placeholder_svg(siftshot::preview::undecodable(&path).unwrap_or_default()).into_bytes())
            .unwrap(),
        None => Response::builder().status(404).header("Access-Control-Allow-Origin", &cors).body(vec![]).unwrap(),
    }
}

/// A neutral 3:2 tile with `msg` in it (escaped, wrapped), for photos with no decoder here.
fn placeholder_svg(msg: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut lines: Vec<String> = vec![String::new()];
    for w in msg.split_whitespace() {
        if lines.last().is_some_and(|l| l.len() + w.len() > 34) {
            lines.push(String::new());
        }
        let l = lines.last_mut().unwrap();
        if !l.is_empty() {
            l.push(' ');
        }
        l.push_str(w);
    }
    let y0 = 200 - (lines.len() as i32 - 1) * 14;
    let text: String = lines
        .iter()
        .enumerate()
        .map(|(i, l)| format!(r#"<text x="300" y="{}" text-anchor="middle">{}</text>"#, y0 + i as i32 * 28, esc(l)))
        .collect();
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 400"><rect width="600" height="400" fill="#3a3a3c"/><g font-family="system-ui, sans-serif" font-size="22" fill="#d8d8dc">{text}</g></svg>"##
    )
}

/// The app's own page origins (Windows/Linux, macOS, dev server): only they may read thumbnails
/// into a canvas (the develop view's WebGL).
const APP_ORIGINS: &[&str] = &["http://tauri.localhost", "https://tauri.localhost", "tauri://localhost", "http://localhost:1420"];

fn cache_file(path: &Path, w: u32) -> Option<PathBuf> {
    cache_file_seen(path, w, None)
}

/// The cache file for `path` as it is now, or (when it isn't reachable) as `seen` (size, mtime).
fn cache_file_seen(path: &Path, w: u32, seen: Option<(u64, u64)>) -> Option<PathBuf> {
    let (len, mt) = match std::fs::metadata(path) {
        Ok(md) => (md.len(), md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs()),
        Err(_) => seen?,
    };
    // Videos: a real frame once ffmpeg is installed, the card's thumbnail before that.
    let ver = match siftshot::media::classify(path) {
        Some(siftshot::media::Kind::Video | siftshot::media::Kind::Sidecar) if siftshot::video::ffmpeg().is_some() => "v4f",
        _ => "v3",
    };
    let key = blake3::hash(format!("{ver}|{}|{}|{}|{}", path.display(), len, mt, w).as_bytes()).to_hex();
    Some(dirs::cache_dir()?.join("siftshot").join("thumbs").join(&key[..2]).join(format!("{}.jpg", &key[..32])))
}

pub fn thumbnail(path: &Path, w: u32) -> Option<Vec<u8>> {
    thumbnail_seen(path, w, None)
}

fn thumbnail_seen(path: &Path, w: u32, seen: Option<(u64, u64)>) -> Option<Vec<u8>> {
    let cache = cache_file_seen(path, w, seen);
    if let Some(c) = &cache
        && let Ok(b) = std::fs::read(c)
    {
        return Some(b);
    }
    let img = render(path, w)?;
    let out = siftshot::preview::encode_jpeg(&img, 82)?;
    if let Some(c) = cache {
        let _ = std::fs::create_dir_all(c.parent().unwrap());
        let _ = std::fs::write(c, &out);
    }
    Some(out)
}

fn render(path: &Path, w: u32) -> Option<RgbImage> {
    siftshot::preview::decode(path, w)
}

/// Quietly pre-render grid thumbnails for the whole library (newest days first), so opening
/// an old day is instant. Two low-priority threads; already-cached files cost one stat.
pub fn warm_library(root: PathBuf) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(15)); // let startup and the first view finish
        let mut days: Vec<PathBuf> = walkdir::WalkDir::new(&root)
            .min_depth(1)
            .max_depth(3)
            .into_iter()
            .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !siftshot::library::skip_dir(e))
            .flatten()
            .filter(|e| e.file_type().is_dir())
            .map(|e| e.into_path())
            .collect();
        days.sort();
        days.reverse();
        let files: Vec<PathBuf> = days
            .iter()
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
            .filter(|p| matches!(siftshot::media::classify(p), Some(siftshot::media::Kind::Raw | siftshot::media::Kind::Jpeg)))
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(p) = files.get(i) else { break };
                        if cache_file(p, 400).is_some_and(|c| !c.exists()) {
                            let _ = thumbnail(p, 400);
                        }
                    }
                });
            }
        });
    });
}

#[cfg(test)]
mod placeholder_tests {
    /// stream MAC: a HEIF tile on a computer without a decoder says why, never a blank.
    #[test]
    fn undecodable_photo_gets_a_tile_with_the_reason() {
        let svg = super::placeholder_svg("Siftshot can't show HEIF photos <here> & now, a longer sentence that wraps.");
        assert!(svg.starts_with("<svg") && svg.contains("&lt;here&gt; &amp; now"));
        assert!(svg.matches("<text").count() >= 2, "wrapped onto lines");
    }
}
