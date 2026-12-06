//! `thumb://` protocol: small, oriented, cached JPEG thumbnails for any
//! photo or clip, served from a bounded worker pool so a big grid doesn't
//! hammer the card reader with hundreds of parallel reads.
//!
//! URL: thumb://localhost/<percent-encoded absolute path>?w=<max px>[&p=view|pre|grid|edit][&e=<stamp>][&d=1[&g=1][&mg=<merge sliders>]][&s=<size>&m=<mtime secs>]
//! (`d=1`: the Edit view's source, a raw developed from its sensor data when Settings say so, ADR 0023;
//! `g=1` with it: that develop's HDR gain plane, a grey PNG, ADR 0029)
//! (`s`/`m`: stream LIB's offline catalog, for a file whose drive is unplugged; `e`: drawn with the photo's
//! edit, `Shot.edit_stamp`, in the `edit` lane after every plain tile unless `p` says otherwise)
//!
//! The queue and the caches are `shotseer::thumbs` (stream H): the loupe's frame first, then its
//! prefetch, then grid tiles newest first; a lane that overflows, or a day that is left
//! ([`thumbs_leave`]), answers its oldest requests 503 "cancelled" (`Cache-Control: no-store`, so the
//! tile asks again when it is back on screen).
use percent_encoding::percent_decode_str;
use shotseer::thumbs::{Class, LANE_CAPS, Queue, Thumbs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tauri::UriSchemeResponder;
use tauri::http::{Request, Response};

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! thumbs_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            thumbs::thumbs_leave,
        ] $($rest)*)
    };
}
pub(crate) use thumbs_commands;

struct Job {
    req: Request<Vec<u8>>,
    resp: UriSchemeResponder,
    queued: Instant,
}

pub struct Pool {
    q: Arc<Queue<Job>>,
}

static POOL_QUEUE: OnceLock<Arc<Queue<Job>>> = OnceLock::new();

/// The caches (one per process), at `<cache dir>/shotseer/thumbs` with the cap from Settings.
pub fn cache() -> &'static Thumbs {
    static T: OnceLock<Thumbs> = OnceLock::new();
    T.get_or_init(|| {
        let root = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("thumbs");
        Thumbs::open(&root, cap_bytes(&shotseer::Settings::load()), shotseer::thumbs::DEFAULT_MEM_MB << 20)
    })
}

fn cap_bytes(s: &shotseer::Settings) -> u64 {
    s.thumb_cache_mb.max(100) << 20
}

/// Settings were saved: apply the cache cap.
pub fn apply_settings(s: &shotseer::Settings) {
    cache().set_cap(cap_bytes(s));
}

fn cancelled(resp: UriSchemeResponder) {
    resp.respond(built(Response::builder().status(503).header("Cache-Control", "no-store").body(vec![])));
}

/// The builder's response; one it refuses (a header value it won't take) becomes a plain 500.
fn built(r: tauri::http::Result<Response<Vec<u8>>>) -> Response<Vec<u8>> {
    r.unwrap_or_else(|_| {
        let mut e = Response::new(vec![]);
        *e.status_mut() = tauri::http::StatusCode::INTERNAL_SERVER_ERROR;
        e
    })
}

impl Pool {
    pub fn new() -> Self {
        let q = POOL_QUEUE.get_or_init(|| Arc::new(Queue::new(LANE_CAPS))).clone();
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        // n workers for everything plus one kept for the loupe (its frame and prefetch).
        for i in 0..=n {
            let q = q.clone();
            let upto = if i == n { Class::Prefetch } else { Class::Edited };
            std::thread::spawn(move || {
                loop {
                    let (class, job) = q.pop_upto(upto);
                    let wait = job.queued.elapsed().as_secs_f64() * 1e3;
                    let t0 = Instant::now();
                    // A decoder panic on one damaged file costs that thumbnail, never the worker.
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(&job.req)))
                        .unwrap_or_else(|_| built(Response::builder().status(500).body(vec![])));
                    crate::perf::mark(
                        "thumb_served",
                        &[("class", class as u8 as f64), ("wait_ms", wait), ("ms", t0.elapsed().as_secs_f64() * 1e3)],
                    );
                    job.resp.respond(r);
                }
            });
        }
        Pool { q }
    }

    pub fn serve(&self, req: Request<Vec<u8>>, resp: UriSchemeResponder) {
        let path = request_path(&req).unwrap_or_default();
        let class = Class::from_request(param(&req, "p"), width(&req));
        for j in self.q.push(class, path, Job { req, resp, queued: Instant::now() }) {
            cancelled(j.resp);
        }
    }
}

/// The view left `dir` (a day): its grid tiles and loupe prefetches still waiting are cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) fn thumbs_leave(dir: String) {
    let Some(q) = POOL_QUEUE.get() else { return };
    if dir.is_empty() {
        return;
    }
    for j in q.cancel_under(Path::new(&dir), &[Class::Grid, Class::Prefetch, Class::Edited]) {
        cancelled(j.resp);
    }
}

fn param<'a>(req: &'a Request<Vec<u8>>, name: &str) -> Option<&'a str> {
    req.uri().query()?.split('&').find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
}

fn width(req: &Request<Vec<u8>>) -> u32 {
    param(req, "w").and_then(|v| v.parse().ok()).unwrap_or(480).clamp(64, 8192)
}

fn request_path(req: &Request<Vec<u8>>) -> Option<PathBuf> {
    let raw = req.uri().path().trim_start_matches('/');
    // Local files only: a \\server\share path would make Windows send credentials to that server.
    crate::paths::local_path(&percent_decode_str(raw).decode_utf8_lossy())
}

fn handle(req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let origin = req.headers().get("Origin").and_then(|o| o.to_str().ok()).unwrap_or("");
    let cors = if APP_ORIGINS.contains(&origin) { origin } else { "null" }.to_string();
    let Some(path) = request_path(req) else {
        return built(Response::builder().status(403).header("Access-Control-Allow-Origin", &cors).body(vec![]));
    };
    // Hands off a card while it's being ejected (an open file would make the eject fail).
    if crate::platform::being_ejected(&path) {
        return built(Response::builder().status(503).header("Access-Control-Allow-Origin", &cors).body(vec![]));
    }
    // stream LIB: an offline library's file is gone; the catalog's size and mtime (`s`, `m`) find its thumbnails.
    let num = |k: &str| param(req, k).and_then(|v| v.parse::<u64>().ok());
    let seen = num("s").zip(num("m"));
    // PIPE: `e` asks for the picture with its edit; a stamp that's no longer the photo's gets the current
    // picture, not kept under that address. An unplugged file is shown from its plain thumbnails.
    let stamp = param(req, "e").filter(|s| !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    // ADR 0023: `d=1` asks for the Edit view's source, a raw developed from its sensor data.
    let developed = param(req, "d") == Some("1");
    // A merged set's sliders (`rawdev::merge::Params`), for the Edit view's source.
    let merge = param(req, "mg").and_then(shotseer::rawdev::merge::Params::parse);
    // ADR 0029: `d=1&g=1` its HDR gain plane (grey PNG, same rung); 404 when the photo has none.
    if developed && param(req, "g") == Some("1") {
        return built(match cache().get_developed_gain(&path, width(req), merge) {
            Some((bytes, _)) => Response::builder()
                .header("Content-Type", "image/png")
                .header("Cache-Control", "max-age=31536000, immutable")
                .header("Access-Control-Allow-Origin", &cors)
                .header("Vary", "Origin")
                .body(Arc::unwrap_or_clone(bytes)),
            None => Response::builder().status(404).header("Access-Control-Allow-Origin", &cors).body(vec![]),
        });
    }
    let got = match stamp {
        _ if developed && std::fs::metadata(&path).is_ok() => {
            cache().get_developed(&path, width(req), merge).map(|(b, src)| (b, src, true))
        }
        Some(s) if std::fs::metadata(&path).is_ok() => cache().get_edited(&path, width(req), s),
        _ => cache().get_seen(&path, width(req), seen).map(|(b, src)| (b, src, true)),
    };
    built(match got {
        Some((bytes, _, fresh)) => Response::builder()
            // The Edit view's develop is PNG (lossless: it's edited further); everything else JPEG.
            .header("Content-Type", if bytes.starts_with(b"\x89PNG") { "image/png" } else { "image/jpeg" })
            .header("Cache-Control", if fresh { "max-age=31536000, immutable" } else { "no-store" })
            .header("Access-Control-Allow-Origin", &cors)
            .header("Vary", "Origin")
            .body(Arc::unwrap_or_clone(bytes)),
        // stream MAC: a photo this computer can't decode (HEIF on Windows) gets a tile that says so.
        None if shotseer::preview::undecodable(&path).is_some() => Response::builder()
            .header("Content-Type", "image/svg+xml")
            .header("Access-Control-Allow-Origin", &cors)
            .body(placeholder_svg(shotseer::preview::undecodable(&path).unwrap_or_default()).into_bytes()),
        None => Response::builder().status(404).header("Access-Control-Allow-Origin", &cors).body(vec![]),
    })
}

/// A neutral 3:2 tile with `msg` in it (escaped, wrapped), for photos with no decoder here.
fn placeholder_svg(msg: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut lines: Vec<String> = vec![String::new()];
    for w in msg.split_whitespace() {
        if lines.last().is_some_and(|l| l.len() + w.len() > 34) {
            lines.push(String::new());
        }
        if let Some(l) = lines.last_mut() {
            if !l.is_empty() {
                l.push(' ');
            }
            l.push_str(w);
        }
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

/// Quietly pre-render grid thumbnails for the whole library (newest days first), so opening
/// an old day is instant. Two low-priority threads; already-cached files cost one stat.
pub fn warm_library(root: PathBuf) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(15)); // let startup and the first view finish
        let mut days: Vec<PathBuf> = walkdir::WalkDir::new(&root)
            .min_depth(1)
            .max_depth(3)
            .into_iter()
            .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !shotseer::library::skip_dir(e))
            .flatten()
            .filter(|e| e.file_type().is_dir())
            .map(|e| e.into_path())
            .collect();
        days.sort();
        days.reverse();
        let files: Vec<PathBuf> = days
            .iter()
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()))
            .filter(|p| matches!(shotseer::media::classify(p), Some(shotseer::media::Kind::Raw | shotseer::media::Kind::Jpeg)))
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(p) = files.get(i) else { break };
                        if !cache().has(p, 400) {
                            let _ = cache().get(p, 400);
                        }
                    }
                });
            }
        });
    });
}

#[cfg(test)]
mod request_tests {
    use super::*;

    fn req(q: &str) -> Request<Vec<u8>> {
        Request::builder().uri(format!("thumb://localhost/%2Ftmp%2Fa.jpg?{q}")).body(vec![]).unwrap()
    }

    /// The offline catalog's `s`/`m` (stream LIB) and the lane (`p`) read alongside the width.
    #[test]
    fn query_parameters() {
        let r = req("w=480&s=12345&m=1700000000&p=pre&r=2");
        assert_eq!((width(&r), param(&r, "s"), param(&r, "m"), param(&r, "p")), (480, Some("12345"), Some("1700000000"), Some("pre")));
        assert_eq!(Class::from_request(param(&r, "p"), width(&r)), Class::Prefetch);
        // `s` is not `sx`, and a missing width is the old default.
        let r = req("sx=1");
        assert_eq!((param(&r, "s"), width(&r)), (None, 480));
        assert_eq!(width(&req("w=99999")), 8192);
    }
}

#[cfg(test)]
mod placeholder_tests {
    /// stream MAC: a HEIF tile on a computer without a decoder says why, never a blank.
    #[test]
    fn undecodable_photo_gets_a_tile_with_the_reason() {
        let svg = super::placeholder_svg("Shotseer can't show HEIF photos <here> & now, a longer sentence that wraps.");
        assert!(svg.starts_with("<svg") && svg.contains("&lt;here&gt; &amp; now"));
        assert!(svg.matches("<text").count() >= 2, "wrapped onto lines");
    }
}
