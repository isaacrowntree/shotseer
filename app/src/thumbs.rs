//! `thumb://` protocol: small, oriented, cached JPEG thumbnails for any
//! photo or clip, served from a bounded worker pool so a big grid doesn't
//! hammer the card reader with hundreds of parallel reads.
//!
//! URL: thumb://localhost/<percent-encoded absolute path>?w=<max px>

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
                    let job = rx.lock().unwrap().recv();
                    let Ok((req, resp)) = job else { break };
                    resp.respond(handle(&req));
                }
            });
        }
        Pool { tx: Mutex::new(tx) }
    }

    pub fn serve(&self, req: Request<Vec<u8>>, resp: UriSchemeResponder) {
        let _ = self.tx.lock().unwrap().send((req, resp));
    }
}

fn handle(req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let uri = req.uri();
    let raw = uri.path().trim_start_matches('/');
    let path = PathBuf::from(percent_decode_str(raw).decode_utf8_lossy().into_owned());
    let w: u32 = uri
        .query()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("w=")))
        .and_then(|v| v.parse().ok())
        .unwrap_or(480)
        .clamp(64, 8192);
    match thumbnail(&path, w) {
        Some(bytes) => Response::builder()
            .header("Content-Type", "image/jpeg")
            .header("Cache-Control", "max-age=31536000, immutable")
            .header("Access-Control-Allow-Origin", "*")
            .body(bytes)
            .unwrap(),
        None => Response::builder().status(404).header("Access-Control-Allow-Origin", "*").body(vec![]).unwrap(),
    }
}

fn cache_file(path: &Path, w: u32) -> Option<PathBuf> {
    let md = std::fs::metadata(path).ok()?;
    let mt = md.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let key = blake3::hash(format!("v2|{}|{}|{}|{}", path.display(), md.len(), mt, w).as_bytes()).to_hex();
    Some(dirs::cache_dir()?.join("siftshot").join("thumbs").join(&key[..2]).join(format!("{}.jpg", &key[..32])))
}

pub fn thumbnail(path: &Path, w: u32) -> Option<Vec<u8>> {
    let cache = cache_file(path, w);
    if let Some(c) = &cache {
        if let Ok(b) = std::fs::read(c) {
            return Some(b);
        }
    }
    let img = render(path, w)?;
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&img).ok()?;
    if let Some(c) = cache {
        let _ = std::fs::create_dir_all(c.parent().unwrap());
        let _ = std::fs::write(c, &out);
    }
    Some(out)
}

fn render(path: &Path, w: u32) -> Option<RgbImage> {
    siftshot::preview::decode(path, w)
}
