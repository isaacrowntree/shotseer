//! A small media server for the video player, on 127.0.0.1 only, with a random per-run token.
//!
//! * `/file?p=…`: the clip itself, with HTTP range requests, for codecs the webview plays.
//! * `/live?p=…&s=…`: a fragmented-MP4 preview stream from `s` seconds (ffmpeg, hardware first),
//!   for codecs no webview decodes (Sony 10-bit 4:2:2 HEVC). Streamed as it's made; ffmpeg is
//!   stopped as soon as the player hangs up (a seek starts a new stream).
//! * `/story?p=…`: the clip's scrub storyboard sprite.
//!
//! Tauri's own protocols can't stream a response body, hence plain HTTP. Every response carries
//! `Access-Control-Allow-Origin: *` (the player reads with fetch(), which must see error statuses
//! too); the token is what guards the server.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! media_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            media::video_source,
            media::video_storyboard,
        ] $($rest)*)
    };
}
pub(crate) use media_commands;
use siftshot::video::{self, Pipeline, VideoInfo};
use std::collections::HashSet;
use std::io::Read;
use std::process::{Child, ChildStdout};
use std::sync::{OnceLock, Weak};

pub(crate) struct Media {
    pub(crate) port: u16,
    pub(crate) token: String,
}

static MEDIA: OnceLock<Media> = OnceLock::new();

/// Pipelines that failed on a clip (never retried for that clip while another is left).
static CLIP_FAILS: Mutex<Option<HashMap<PathBuf, HashSet<Pipeline>>>> = Mutex::new(None);
/// Per pipeline, the different clips it failed on since it last worked. One hiccup demotes
/// nothing; a pipeline that fails on [`GIVE_UP_AFTER`] different clips is skipped everywhere.
static PIPE_FAILS: Mutex<Option<HashMap<Pipeline, HashSet<PathBuf>>>> = Mutex::new(None);
const GIVE_UP_AFTER: usize = 3;
/// How long a pipeline may take to produce its first bytes before it's killed and the next tried.
const FIRST_BYTES: Duration = Duration::from_secs(15);

/// Live streams now running, by clip (so ejecting a card can stop the ones reading it).
type LiveList = Vec<(PathBuf, Weak<Mutex<Child>>)>;
static LIVE: Mutex<LiveList> = Mutex::new(Vec::new());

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

#[expect(clippy::expect_used, reason = "every header here is an ASCII name and value (constants, numbers, a mime type)")]
fn header(k: &str, v: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("valid header")
}

/// Send `resp` with the CORS header every response from this server carries.
fn respond<R: Read>(req: tiny_http::Request, resp: tiny_http::Response<R>) {
    let _ = req.respond(resp.with_header(header("Access-Control-Allow-Origin", "*")));
}

fn status(req: tiny_http::Request, code: u16) {
    respond(req, tiny_http::Response::empty(code));
}

/// A local video file, never a network path (\\server\share) or anything that isn't video, and
/// nothing on a card that's being ejected.
fn allowed(p: &str) -> Option<PathBuf> {
    let path = local_path(p)?;
    if being_ejected(&path) {
        return None;
    }
    matches!(siftshot::media::classify(&path), Some(siftshot::media::Kind::Video)).then_some(path).filter(|p| p.is_file())
}

fn handle(req: tiny_http::Request) {
    let Some(m) = MEDIA.get() else { return };
    let url = req.url().to_string();
    eprintln!("VIDFLAKE-DIAG recv peer {:?} {} {:?} at {:?}", req.remote_addr().map(|a| a.port()), url.split('?').next().unwrap_or(""), std::thread::current().id(), std::time::SystemTime::now()); // VIDFLAKE-DIAG
    let q = query(&url);
    if q.get("t") != Some(&m.token) {
        return status(req, 403);
    }
    let route = url.split('?').next().unwrap_or("");
    let Some(path) = q.get("p").and_then(|p| allowed(p)) else { return status(req, 404) };
    match route {
        "/file" => serve_file(req, &path),
        "/live" => serve_live(req, &path, q.get("s").and_then(|s| s.parse().ok()).unwrap_or(0.0)),
        "/story" => match storyboard_for(&path).ok().and_then(|sb| std::fs::File::open(&sb.image).ok()) {
            Some(f) => respond(req, tiny_http::Response::from_file(f).with_header(header("Content-Type", "image/jpeg"))),
            None => status(req, 404),
        },
        _ => status(req, 404),
    }
}

/// What a `Range` header asks of a `len`-byte file: `Ok(None)` the whole file, `Ok(Some((a, b)))`
/// bytes a..=b, `Err(())` unsatisfiable (416). Ends past the file are trimmed; `bytes=-N` is the
/// last N bytes. Anything unparseable (or several ranges) gets the whole file, as servers do.
fn parse_range(v: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(spec) = v.and_then(|v| v.trim().strip_prefix("bytes=")) else { return Ok(None) };
    if spec.contains(',') {
        return Ok(None);
    }
    let Some((a, b)) = spec.split_once('-') else { return Ok(None) };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        // Suffix: the last N bytes.
        let Ok(n) = b.parse::<u64>() else { return Ok(None) };
        if n == 0 || len == 0 {
            return Err(());
        }
        return Ok(Some((len.saturating_sub(n), len - 1)));
    }
    let Ok(start) = a.parse::<u64>() else { return Ok(None) };
    if start >= len {
        return Err(());
    }
    let end = if b.is_empty() {
        len - 1
    } else {
        match b.parse::<u64>() {
            Ok(e) if e >= start => e.min(len - 1),
            _ => return Ok(None),
        }
    };
    Ok(Some((start, end)))
}

/// The clip with byte ranges, so the player can seek anywhere without reading the whole file.
fn serve_file(req: tiny_http::Request, path: &Path) {
    let Ok(mut f) = std::fs::File::open(path) else { return status(req, 404) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mime = match path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).as_deref() {
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        _ => "video/mp4",
    };
    let asked = req.headers().iter().find(|h| h.field.equiv("Range")).map(|h| h.value.as_str().to_string());
    let (code, start, end) = match parse_range(asked.as_deref(), len) {
        Ok(Some((s, e))) => (206, s, e),
        Ok(None) => (200, 0, len.saturating_sub(1)),
        Err(()) => {
            let r = tiny_http::Response::empty(416).with_header(header("Content-Range", &format!("bytes */{len}")));
            return respond(req, r);
        }
    };
    use std::io::Seek;
    if f.seek(std::io::SeekFrom::Start(start)).is_err() {
        return status(req, 416);
    }
    let n = if len == 0 { 0 } else { end - start + 1 };
    let mut headers = vec![header("Content-Type", mime), header("Accept-Ranges", "bytes")];
    if code == 206 {
        headers.push(header("Content-Range", &format!("bytes {start}-{end}/{len}")));
    }
    let peer = req.remote_addr().map(|a| a.port()).unwrap_or(0); // VIDFLAKE-DIAG
    let t0 = std::time::Instant::now(); // VIDFLAKE-DIAG
    eprintln!("VIDFLAKE-DIAG req peer {peer} range {asked:?} -> {code} {start}-{end}/{len} at {:?}", std::time::SystemTime::now()); // VIDFLAKE-DIAG
    let r = req.respond(tiny_http::Response::new(code.into(), headers, f.take(n), Some(n as usize), None).with_header(header("Access-Control-Allow-Origin", "*"))); // VIDFLAKE-DIAG
    eprintln!("VIDFLAKE-DIAG done peer {peer} {code} {start}- after {:?}: {r:?}", t0.elapsed()); // VIDFLAKE-DIAG
}

/// ffmpeg's stdout, stopping ffmpeg when the player hangs up (the reader is dropped).
struct Live {
    child: Arc<Mutex<Child>>,
    out: ChildStdout,
    first: std::io::Cursor<Vec<u8>>,
}

impl Read for Live {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.first.read(buf)?;
        if n > 0 {
            return Ok(n);
        }
        self.out.read(buf)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let mut c = self.child.lock().unwrap_or_else(|p| p.into_inner());
        let _ = c.kill();
        let _ = c.wait();
        drop(c);
        LIVE.lock().unwrap_or_else(|p| p.into_inner()).retain(|(_, w)| w.strong_count() > 0 && !w.ptr_eq(&Arc::downgrade(&self.child)));
    }
}

/// Stop every live stream reading a clip under `root` (a card about to be ejected).
pub(crate) fn stop_live_under(root: &Path) {
    let live = LIVE.lock().unwrap_or_else(|p| p.into_inner());
    for (p, w) in live.iter() {
        if crate::paths::is_under(p, root)
            && let Some(c) = w.upgrade()
        {
            let _ = c.lock().unwrap_or_else(|p| p.into_inner()).kill();
        }
    }
}

/// The pipelines to try for this clip, fastest first: minus those that already failed on it and
/// those that failed on several clips. If that leaves none, all of them again.
fn pipeline_order(path: &Path) -> Vec<Pipeline> {
    let all = video::pipelines();
    let clip = CLIP_FAILS.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|m| m.get(path).cloned()).unwrap_or_default();
    let pipes = PIPE_FAILS.lock().unwrap_or_else(|p| p.into_inner());
    let broken = |p: &Pipeline| pipes.as_ref().and_then(|m| m.get(p)).is_some_and(|s| s.len() >= GIVE_UP_AFTER);
    let order: Vec<Pipeline> = all.iter().copied().filter(|p| !clip.contains(p) && !broken(p)).collect();
    if order.is_empty() { all } else { order }
}

fn note_result(path: &Path, p: Pipeline, ok: bool) {
    let mut pipes = PIPE_FAILS.lock().unwrap_or_else(|p| p.into_inner());
    let pipes = pipes.get_or_insert_with(HashMap::new);
    let mut clips = CLIP_FAILS.lock().unwrap_or_else(|p| p.into_inner());
    let clips = clips.get_or_insert_with(HashMap::new);
    if ok {
        // It works on this machine: earlier failures were about those clips, not the pipeline.
        pipes.remove(&p);
        if let Some(s) = clips.get_mut(path) {
            s.remove(&p);
        }
    } else {
        pipes.entry(p).or_default().insert(path.to_path_buf());
        clips.entry(path.to_path_buf()).or_default().insert(p);
    }
}

/// Start a pipeline and wait (at most [`FIRST_BYTES`]) for its first bytes; a pipeline that can't
/// handle this clip (or this machine) exits without output or hangs, and the next one is tried.
fn start_live(path: &Path, start: f64, info: &VideoInfo) -> Option<Live> {
    for p in pipeline_order(path) {
        let Some(mut cmd) = video::live_command(path, start, info, p) else { continue };
        let Ok(mut child) = cmd.spawn() else {
            note_result(path, p, false);
            continue;
        };
        let Some(mut out) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            continue;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut first = vec![0u8; 64 * 1024];
            let got = out.read(&mut first).unwrap_or(0);
            first.truncate(got);
            let _ = tx.send((out, first));
        });
        match rx.recv_timeout(FIRST_BYTES) {
            Ok((out, first)) if !first.is_empty() => {
                note_result(path, p, true);
                let child = Arc::new(Mutex::new(child));
                LIVE.lock().unwrap_or_else(|p| p.into_inner()).push((path.to_path_buf(), Arc::downgrade(&child)));
                return Some(Live { child, out, first: std::io::Cursor::new(first) });
            }
            _ => {
                // No output, or none in time: kill it (which also ends the reader thread).
                let _ = child.kill();
                let _ = child.wait();
                note_result(path, p, false);
            }
        }
    }
    None
}

fn serve_live(req: tiny_http::Request, path: &Path, start: f64) {
    let Ok(info) = info_for(path) else { return status(req, 415) };
    let Some(live) = start_live(path, start.clamp(0.0, info.duration.max(0.0)), &info) else { return status(req, 503) };
    let headers = vec![header("Content-Type", "video/mp4"), header("Cache-Control", "no-store")];
    // Unknown length: tiny_http sends it chunked, as ffmpeg writes it.
    respond(req, tiny_http::Response::new(200.into(), headers, live, None, None));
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
#[specta::specta]
pub(crate) async fn video_source(path: String) -> Res<PlayerSource> {
    tauri::async_runtime::spawn_blocking(move || {
        let m = MEDIA.get().ok_or("The media server isn't running.")?;
        let p = allowed(&path).ok_or("Not a local video file.")?;
        // No ffprobe (video support not installed): let the webview try the file anyway (J11-04).
        let (info, unprobed) = match info_for(&p) {
            Ok(i) => (i, false),
            Err(_) if video::ffprobe().is_none() => (unprobed_info(&p), true),
            Err(e) => return Err(err(e)),
        };
        let enc = percent_encoding::utf8_percent_encode(&path, percent_encoding::NON_ALPHANUMERIC).to_string();
        let base = format!("http://127.0.0.1:{}", m.port);
        Ok(PlayerSource {
            info,
            file_url: format!("{base}/file?t={}&p={enc}", m.token),
            live_url: format!("{base}/live?t={}&p={enc}", m.token),
            story_url: format!("{base}/story?t={}&p={enc}", m.token),
            unprobed,
            ffmpeg: video::ffmpeg().is_some(),
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn video_storyboard(path: String) -> Res<video::Storyboard> {
    tauri::async_runtime::spawn_blocking(move || storyboard_for(&allowed(&path).ok_or("Not a local video file.")?).map_err(err))
        .await
        .map_err(err)?
}

/// A clip's info guessed from its name alone (no ffprobe): the webview decides whether it plays,
/// and the duration comes from the element.
pub(crate) fn unprobed_info(p: &Path) -> video::VideoInfo {
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let mime = match ext.as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "mov" => Some("video/quicktime"),
        "webm" => Some("video/webm"),
        _ => None,
    };
    video::VideoInfo {
        duration: 0.0,
        width: 0,
        height: 0,
        rotated: false,
        fps: 0.0,
        codec: String::new(),
        pix_fmt: String::new(),
        has_audio: true,
        mime: mime.map(str::to_string),
        needs_preview: false,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    /// J11-04: without ffprobe a clip is still handed to the webview to try natively.
    #[test]
    fn unprobed_clips_are_tried_natively() {
        let i = super::unprobed_info(std::path::Path::new("/x/C0001.MP4"));
        assert_eq!((i.mime.as_deref(), i.needs_preview), (Some("video/mp4"), false));
        assert_eq!(super::unprobed_info(std::path::Path::new("/x/a.MTS")).mime, None);
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-"), 100), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=10-19"), 100), Ok(Some((10, 19))));
        assert_eq!(parse_range(Some("bytes=0-1000"), 100), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=100-"), 100), Err(()));
        assert_eq!(parse_range(Some("bytes=150-200"), 100), Err(()));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=-1000"), 100), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=-0"), 100), Err(()));
        assert_eq!(parse_range(Some("bytes=0-"), 0), Err(()));
        assert_eq!(parse_range(Some("bytes=20-10"), 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-1,5-6"), 100), Ok(None));
    }
}
