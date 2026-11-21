//! A small media server for the video player, on 127.0.0.1 only, with a random per-run token.
//!
//! * `/file?p=…`: the clip itself, with HTTP range requests, for codecs the webview plays.
//! * `/live?p=…&s=…`: a fragmented-MP4 preview stream from `s` seconds (ffmpeg, hardware first),
//!   for codecs no webview decodes (Sony 10-bit 4:2:2 HEVC). Streamed as it's made; ffmpeg is
//!   stopped as soon as the player hangs up (a seek starts a new stream).
//! * `/story?p=…`: the clip's scrub storyboard sprite.
//!
//! Tauri's own protocols can't stream a response body, hence plain HTTP.

use crate::prelude::*;
use siftshot::video::{self, Pipeline, VideoInfo};
use std::io::Read;
use std::sync::OnceLock;

pub(crate) struct Media {
    pub(crate) port: u16,
    pub(crate) token: String,
}

static MEDIA: OnceLock<Media> = OnceLock::new();
/// The pipeline that last worked (tried first next time).
static WINNER: Mutex<Option<Pipeline>> = Mutex::new(None);

pub(crate) fn start() {
    let Ok(server) = tiny_http::Server::http("127.0.0.1:0") else { return };
    let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
    let token = uuid::Uuid::new_v4().simple().to_string();
    if MEDIA.set(Media { port, token }).is_err() {
        return;
    }
    let server = Arc::new(server);
    for _ in 0..6 {
        let server = server.clone();
        std::thread::spawn(move || {
            while let Ok(req) = server.recv() {
                handle(req);
            }
        });
    }
}

fn query(url: &str) -> HashMap<String, String> {
    url.split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("")
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), percent_encoding::percent_decode_str(v).decode_utf8_lossy().into_owned()))
        .collect()
}

fn header(k: &str, v: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("valid header")
}

fn status(code: u16) -> tiny_http::Response<std::io::Empty> {
    tiny_http::Response::empty(code)
}

/// A local video file, never a network path (\\server\share) or anything that isn't video.
fn allowed(p: &str) -> Option<PathBuf> {
    if p.starts_with("\\\\") || p.starts_with("//") {
        return None;
    }
    let path = PathBuf::from(p);
    matches!(siftshot::media::classify(&path), Some(siftshot::media::Kind::Video)).then_some(path).filter(|p| p.is_file())
}

fn handle(req: tiny_http::Request) {
    let Some(m) = MEDIA.get() else { return };
    let url = req.url().to_string();
    let q = query(&url);
    if q.get("t") != Some(&m.token) {
        let _ = req.respond(status(403));
        return;
    }
    let route = url.split('?').next().unwrap_or("");
    let path = q.get("p").and_then(|p| allowed(p));
    let Some(path) = path else {
        let _ = req.respond(status(404));
        return;
    };
    match route {
        "/file" => serve_file(req, &path),
        "/live" => serve_live(req, &path, q.get("s").and_then(|s| s.parse().ok()).unwrap_or(0.0)),
        "/story" => match storyboard_for(&path) {
            Ok(sb) => match std::fs::File::open(&sb.image) {
                Ok(f) => {
                    let _ = req.respond(tiny_http::Response::from_file(f).with_header(header("Content-Type", "image/jpeg")));
                }
                Err(_) => drop(req.respond(status(404))),
            },
            Err(_) => drop(req.respond(status(404))),
        },
        _ => drop(req.respond(status(404))),
    }
}

/// The clip with byte ranges, so the player can seek anywhere without reading the whole file.
fn serve_file(req: tiny_http::Request, path: &Path) {
    let Ok(mut f) = std::fs::File::open(path) else { return drop(req.respond(status(404))) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mime = match path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        _ => "video/mp4",
    };
    let range = req.headers().iter().find(|h| h.field.equiv("Range")).and_then(|h| {
        let v = h.value.as_str().strip_prefix("bytes=")?;
        let (a, b) = v.split_once('-')?;
        let start: u64 = a.parse().ok()?;
        let end: u64 = if b.is_empty() { len.saturating_sub(1) } else { b.parse().ok()? };
        (start <= end && end < len).then_some((start, end))
    });
    let (code, start, end) = match range {
        Some((s, e)) => (206, s, e),
        None => (200, 0, len.saturating_sub(1)),
    };
    use std::io::Seek;
    if f.seek(std::io::SeekFrom::Start(start)).is_err() {
        return drop(req.respond(status(416)));
    }
    let n = if len == 0 { 0 } else { end - start + 1 };
    let mut headers = vec![header("Content-Type", mime), header("Accept-Ranges", "bytes")];
    if code == 206 {
        headers.push(header("Content-Range", &format!("bytes {start}-{end}/{len}")));
    }
    let _ = req.respond(tiny_http::Response::new(code.into(), headers, f.take(n), Some(n as usize), None));
}

/// ffmpeg's stdout, stopping ffmpeg when the player hangs up (the reader is dropped).
struct Live {
    child: std::process::Child,
    first: std::io::Cursor<Vec<u8>>,
}

impl Read for Live {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.first.read(buf)?;
        if n > 0 {
            return Ok(n);
        }
        self.child.stdout.as_mut().map_or(Ok(0), |o| o.read(buf))
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start a pipeline and wait for its first bytes; a pipeline that can't handle this clip (or
/// this machine) exits without output, and the next one is tried.
fn start_live(path: &Path, start: f64, info: &VideoInfo) -> Option<Live> {
    let mut order = video::pipelines();
    if let Some(w) = *WINNER.lock().unwrap_or_else(|p| p.into_inner()) {
        order.retain(|p| *p != w);
        order.insert(0, w);
    }
    for p in order {
        let Some(mut cmd) = video::live_command(path, start, info, p) else { continue };
        let Ok(mut child) = cmd.spawn() else { continue };
        let mut first = vec![0u8; 64 * 1024];
        let got = child.stdout.as_mut().and_then(|o| o.read(&mut first).ok()).unwrap_or(0);
        if got == 0 {
            let _ = child.kill();
            let _ = child.wait();
            continue;
        }
        first.truncate(got);
        *WINNER.lock().unwrap_or_else(|p| p.into_inner()) = Some(p);
        return Some(Live { child, first: std::io::Cursor::new(first) });
    }
    None
}

fn serve_live(req: tiny_http::Request, path: &Path, start: f64) {
    let Ok(info) = info_for(path) else { return drop(req.respond(status(415))) };
    let Some(live) = start_live(path, start.clamp(0.0, info.duration.max(0.0)), &info) else {
        return drop(req.respond(status(503)));
    };
    // The player reads this with fetch() (Media Source), which needs CORS; the token still guards it.
    let headers =
        vec![header("Content-Type", "video/mp4"), header("Cache-Control", "no-store"), header("Access-Control-Allow-Origin", "*")];
    // Unknown length: tiny_http sends it chunked, as ffmpeg writes it.
    let _ = req.respond(tiny_http::Response::new(200.into(), headers, live, None, None));
}

/// Probes are cached per file (path, size, mtime).
fn info_for(path: &Path) -> anyhow::Result<VideoInfo> {
    type Probes = HashMap<(PathBuf, u64, u64), VideoInfo>;
    static CACHE: Mutex<Option<Probes>> = Mutex::new(None);
    let md = std::fs::metadata(path)?;
    let mt = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let key = (path.to_path_buf(), md.len(), mt);
    if let Some(i) = CACHE.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|c| c.get(&key)) {
        return Ok(i.clone());
    }
    let info = video::probe(path)?;
    CACHE.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashMap::new).insert(key, info.clone());
    Ok(info)
}

fn storyboard_for(path: &Path) -> anyhow::Result<video::Storyboard> {
    let cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("siftshot").join("storyboards");
    video::storyboard(path, &info_for(path)?, &cache)
}

// ---------- commands ----------

#[tauri::command]
pub(crate) async fn video_source(path: String) -> Res<PlayerSource> {
    tauri::async_runtime::spawn_blocking(move || {
        let m = MEDIA.get().ok_or("The media server isn't running.")?;
        let p = allowed(&path).ok_or("Not a local video file.")?;
        let info = info_for(&p).map_err(err)?;
        let enc = percent_encoding::utf8_percent_encode(&path, percent_encoding::NON_ALPHANUMERIC).to_string();
        let base = format!("http://127.0.0.1:{}", m.port);
        Ok(PlayerSource {
            info,
            file_url: format!("{base}/file?t={}&p={enc}", m.token),
            live_url: format!("{base}/live?t={}&p={enc}", m.token),
            story_url: format!("{base}/story?t={}&p={enc}", m.token),
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub(crate) async fn video_storyboard(path: String) -> Res<video::Storyboard> {
    tauri::async_runtime::spawn_blocking(move || storyboard_for(&allowed(&path).ok_or("Not a local video file.")?).map_err(err))
        .await
        .map_err(err)?
}
