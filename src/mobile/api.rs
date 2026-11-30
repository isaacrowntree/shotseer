//! What the phone asks for, and the rules every answer follows.
//!
//! ```text
//! POST /api/pair        {"code": "7KQ2MX9D4R", "name": "iPhone"} -> {"token", "device", "server"}
//!                       the one call without a token; rate-limited (per address and overall)
//! GET  /api/me          the device, this computer's name, watermarks on, what it may do
//! GET  /api/days        every day of the photo and video libraries, newest first
//! GET  /api/day?id=     a day's shots
//! GET  /api/collections the photo library's saved collections
//! GET  /api/collection?id=   a collection's shots
//! GET  /api/search?q=   the search box (the same reading as the app's), at most 300 shots
//! GET  /api/photo?id=   one shot's details (camera, exposure, caption, keywords)
//! GET  /api/timeline/days?picks=   the timeline's days and their counts, newest first (its layout)
//! GET  /api/timeline?picks=&at=YYYY-MM-DD|after=<cursor>&limit=   a page of the timeline
//!                       ([`super::timeline`]: every shot newest first, from the catalogs)
//! `picks=1` on days, day, collection, search and the timeline: picked shots only, filtered here
//! GET  /m/<t|v|s|c>/<id>?…&d=&x=&s=   pictures and clips (see below)
//! GET  anything else    the web app's own files (the shell), or its page for an app route
//! ```
//!
//! **Tokens.** Every `/api/` call but pairing needs `Authorization: Bearer <token>` of a paired,
//! unrevoked device ([`super::devices`]); without one it's 401. A token is never in a URL, a cookie
//! or a log, so another site can't make the phone send it: there is nothing for cross-site request
//! forgery to ride on (browsers attach cookies by themselves, never an Authorization header), and no
//! CORS header is ever sent, so another origin can't read an answer either. A request from a page on
//! another origin (`Origin` not this server's) is refused outright.
//!
//! **Pictures.** `<img>` and `<video>` can't send a header, so each shot in a listing carries signed
//! addresses: `/m/<kind>/<id>?…&d=<device>&x=<expiry>&s=<signature>`, the signature a keyed BLAKE3 of
//! device, expiry and id with a key that never leaves this computer ([`super::devices::Devices::media_key`]).
//! They work until the next day ends (so the phone's cache keeps them for a day) and only while the
//! device stays paired: revoking stops them at once. Kinds: `t` thumbnail (`w`, `e` the edit's
//! stamp), `v` the screen picture (2048 px with the edit), `s` the picture to share (`size=2048|full`,
//! `wm=0|1`), `c` a clip's file (with ranges).
//!
//! **Paths.** An id is `p.` or `v.` (photo or video library) and the base64url of a path inside that
//! library. It is read as a [`crate::relpath::RelPath`] (no `..`, no absolute paths, no drive
//! letters), no part may start with a dot (`.siftshot` and other hidden things stay hidden), the real
//! path (links followed) must still be inside the library, and it must be a photo or clip file (or,
//! for a day, a folder). Nothing lists a folder that isn't a library day.
//!
//! **Behind the tunnel** ([`Api::behind_tunnel`], ADR 0025 addendum) the same rules hold; only the
//! peer is cloudflared on loopback, so the phone's address (for pairing's per-address limit and
//! "last seen") is Cloudflare's `Cf-Connecting-IP`. That header is believed only on the tunnel's
//! loopback listener, which nothing but cloudflared reaches from outside this computer.
//!
//! **Read-only.** Every other method on `/api/` is 403 for now. Flagging and starring from the phone
//! will be `POST /api/mark`, allowed only to devices paired with [`super::devices::Scope::Write`].

use super::devices::{Device, Devices, Refusal, now_ms};
use super::http::{Body, Request, Response};
use crate::config::Settings;
use crate::media::{Kind, classify};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// The web app's files: path ("/index.html", "/assets/app-1a2b.js") → bytes and content type.
pub trait Shell: Send + Sync {
    fn get(&self, path: &str) -> Option<(std::borrow::Cow<'static, [u8]>, &'static str)>;
}

/// No web app (the CLI, tests): a page that says so.
pub struct NoShell;
impl Shell for NoShell {
    fn get(&self, path: &str) -> Option<(std::borrow::Cow<'static, [u8]>, &'static str)> {
        (path == "/index.html").then(|| {
            (
                std::borrow::Cow::Borrowed(
                    &b"<!doctype html><meta charset=utf-8><title>Siftshot</title><p>Siftshot's phone app isn't in this build.</p>"[..],
                ),
                "text/html; charset=utf-8",
            )
        })
    }
}

/// A thumbnail: file, width, the edit's stamp (drawn with the edit) → JPEG.
pub type Thumbnails = dyn Fn(&Path, u32, Option<&str>) -> Option<Arc<Vec<u8>>> + Send + Sync;

/// The long edge of the screen picture and of a shared picture by default (Instagram's sweet spot).
pub const SCREEN_EDGE: u32 = 2048;
/// Renders at once (a full-size raw develop takes a core or more).
const RENDERS_AT_ONCE: usize = 2;
/// Pairing attempts per address, and from everyone, per [`PAIR_SPAN`].
const PAIR_PER_ADDRESS: usize = 10;
const PAIR_OVERALL: usize = 30;
const PAIR_SPAN: Duration = Duration::from_secs(10 * 60);
/// Shots in one search answer, at most.
const SEARCH_MAX: usize = 300;
/// The timeline's catalogs are read from the drive again (in the background) when older than this.
const TIMELINE_FRESH: Duration = Duration::from_secs(5 * 60);

/// The timeline index and the catalogs it was built from (see [`super::timeline`]).
#[derive(Default)]
struct TimelineCache {
    roots: Vec<(char, PathBuf)>,
    catalogs: Vec<(char, Arc<crate::catalog::Catalog>)>,
    /// Each library's `flags.json` modification time when the index was built.
    flags_seen: Vec<Option<SystemTime>>,
    index: Option<Arc<super::timeline::Index>>,
    /// When the catalogs were last read from the drive (`None`: only the saved ones so far).
    refreshed: Option<Instant>,
    refreshing: bool,
}

/// Everything a request needs.
pub struct Api {
    pub devices: Devices,
    /// The settings file (libraries, watermarks), re-read per request.
    pub config: PathBuf,
    /// What the phone lists this computer as ("Siftshot on Studio MacBook Pro").
    pub name: String,
    /// The names this server answers to (`siftshot.zackdesign.biz`, with `:port` when not 443).
    /// Empty: any (tests).
    pub hosts: Vec<String>,
    pub thumbs: Arc<Thumbnails>,
    pub shell: Arc<dyn Shell>,
    /// Served through the Cloudflare Tunnel: the client is `Cf-Connecting-IP`.
    pub tunnel: bool,
    /// Where the libraries' catalogs are kept ([`crate::catalog::default_dir`]; tests their own).
    pub catalogs: PathBuf,
    timeline: Arc<Mutex<TimelineCache>>,
    renders: crate::thumbs::MemCache,
    slots: (Mutex<usize>, Condvar),
    pairs: Mutex<Vec<(Instant, IpAddr)>>,
}

impl Api {
    pub fn new(devices: Devices, config: PathBuf, name: String, hosts: Vec<String>, thumbs: Arc<Thumbnails>, shell: Arc<dyn Shell>) -> Api {
        Api {
            devices,
            config,
            name,
            hosts,
            thumbs,
            shell,
            tunnel: false,
            catalogs: crate::catalog::default_dir(),
            timeline: Arc::default(),
            renders: crate::thumbs::MemCache::new(256 << 20),
            slots: (Mutex::new(0), Condvar::new()),
            pairs: Mutex::new(vec![]),
        }
    }

    /// The same API, served through the tunnel (see the module's docs).
    pub fn behind_tunnel(mut self) -> Api {
        self.tunnel = true;
        self
    }

    /// The same API with the catalogs kept in `dir` (tests).
    pub fn with_catalogs(mut self, dir: PathBuf) -> Api {
        self.catalogs = dir;
        self
    }

    /// Who's asking: `peer`, or behind the tunnel the address Cloudflare saw.
    pub fn client(&self, req: &Request, peer: IpAddr) -> IpAddr {
        if self.tunnel && peer.is_loopback() {
            return req.header("cf-connecting-ip").and_then(|v| v.trim().parse().ok()).unwrap_or(peer);
        }
        peer
    }

    /// Answer one request from `peer`.
    pub fn handle(&self, req: &Request, peer: IpAddr) -> Response {
        let peer = self.client(req, peer);
        if !self.hosts.is_empty() {
            let host = req.header("host").unwrap_or("").to_ascii_lowercase();
            if !self.hosts.contains(&host) {
                return Response::error(421, "wrong host");
            }
        }
        if let Some(origin) = req.header("origin")
            && !self.hosts.is_empty()
            && !self.hosts.iter().any(|h| origin.eq_ignore_ascii_case(&format!("https://{h}")))
        {
            return Response::error(403, "not from this app");
        }
        let get = matches!(req.method.as_str(), "GET" | "HEAD");
        if req.path.starts_with("/api/") {
            if req.path == "/api/pair" {
                return if req.method == "POST" { self.pair(req, peer) } else { Response::error(405, "POST to pair") };
            }
            let Some(dev) = req.bearer().and_then(|t| self.devices.authorize(t)) else {
                return Response::error(401, "pair this phone first");
            };
            let _ = self.devices.seen(&dev.id, peer);
            if !get {
                // Writes come later, for devices paired with Scope::Write (see the module's docs).
                return Response::error(403, "read-only: this phone can browse and share, not change marks");
            }
            return self.api(req, &dev).unwrap_or_else(|(s, m)| Response::error(s, &m));
        }
        if !get {
            return Response::error(405, "not allowed");
        }
        if let Some(rest) = req.path.strip_prefix("/m/") {
            return self.media(req, rest).unwrap_or_else(|(s, m)| Response::error(s, &m));
        }
        self.shell_file(&req.path)
    }

    // ---------- pairing ----------

    fn pair(&self, req: &Request, peer: IpAddr) -> Response {
        {
            let mut p = self.pairs.lock().unwrap_or_else(|p| p.into_inner());
            p.retain(|(t, _)| t.elapsed() < PAIR_SPAN);
            if p.len() >= PAIR_OVERALL || p.iter().filter(|(_, ip)| *ip == peer).count() >= PAIR_PER_ADDRESS {
                return Response::error(429, "too many tries: wait a few minutes").header("Retry-After", "600");
            }
            p.push((Instant::now(), peer));
        }
        #[derive(serde::Deserialize)]
        struct Ask {
            code: String,
            #[serde(default)]
            name: String,
        }
        let Ok(ask) = serde_json::from_slice::<Ask>(&req.body) else { return Response::error(400, "send {\"code\", \"name\"}") };
        match self.devices.pair(&ask.code, &ask.name, peer) {
            Ok(Ok((token, device))) => {
                tracing::info!("siftshot: phone library: {} paired from {peer}", device.name);
                Response::json(&serde_json::json!({ "token": token, "device": device, "server": self.name }))
            }
            Ok(Err(Refusal::Closed)) => Response::error(410, "no code is being shown: open Settings › Phone on the computer for a new one"),
            Ok(Err(Refusal::Wrong { left })) => Response::error(403, &format!("wrong code ({left} tries left)")),
            Ok(Err(Refusal::Burned)) => Response::error(410, "too many wrong codes: show a new one on the computer"),
            Err(e) => Response::error(500, &format!("{e:#}")),
        }
    }

    // ---------- the JSON API ----------

    fn roots(&self) -> Roots {
        Roots::of(&Settings::load_from(&self.config))
    }

    fn api(&self, req: &Request, dev: &Device) -> Result<Response, (u16, String)> {
        let roots = self.roots();
        let signer = Signer { key: self.devices.media_key().map_err(e500)?, device: dev.id.clone(), until: expiry() };
        let need = |k: &str| req.q(k).filter(|v| !v.is_empty()).ok_or((400, format!("missing {k}")));
        let picks = req.q("picks") == Some("1");
        let only = |v: Vec<ShotOut>| if picks { v.into_iter().filter(|s| s.flag.as_deref() == Some("pick")).collect() } else { v };
        Ok(match req.path.as_str() {
            "/api/me" => {
                let s = Settings::load_from(&self.config);
                let marks = crate::develop::export::watermark::active(&s.watermarks).map(|w| w.len()).unwrap_or(0);
                Response::json(&serde_json::json!({
                    "device": dev,
                    "server": self.name,
                    "version": env!("CARGO_PKG_VERSION"),
                    "watermarks": marks,
                    // Writes come later (Scope::Write); every device is read-only today.
                    "can_write": false,
                    "screen_edge": SCREEN_EDGE,
                }))
            }
            "/api/days" => {
                let mut days: Vec<DayOut> = vec![];
                for (k, root) in roots.list() {
                    for d in crate::browse::days(root) {
                        let cover = d.cover.as_deref().and_then(|c| roots.id_of(Path::new(c))).map(|id| signer.url("t", &id, "w=400"));
                        days.push(DayOut { id: format!("{k}.{}", b64(&d.rel)), name: d.name, shots: d.shots, cover, videos: k == 'v' });
                    }
                }
                if picks {
                    // Counted from the timeline's index (catalog + flags), never by reading each day.
                    let idx = self.timeline(&roots)?;
                    let mut n: HashMap<(char, &str), usize> = HashMap::new();
                    for &i in &idx.picks {
                        let e = &idx.entries[i];
                        *n.entry((e.lib, super::timeline::day_folder(&e.files[0]))).or_default() += 1;
                    }
                    days.retain_mut(|d| {
                        let (k, enc) = d.id.split_once('.').unwrap_or_default();
                        let rel = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, enc).unwrap_or_default();
                        let c = n.get(&(k.chars().next().unwrap_or(' '), &*String::from_utf8_lossy(&rel))).copied().unwrap_or(0);
                        d.shots = c;
                        c > 0
                    });
                }
                days.sort_by(|a, b| b.name.cmp(&a.name));
                Response::json(&days)
            }
            "/api/day" => {
                let dir = roots.resolve(need("id")?, true).ok_or((404, "no such day".to_string()))?;
                let shots = crate::browse::shots_in(&dir);
                Response::json(&serde_json::json!({
                    "name": dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    "shots": only(shots_out(&roots, &signer, shots)),
                }))
            }
            "/api/collections" => {
                let list = roots.photos.as_deref().map(crate::collections::load).unwrap_or_default();
                Response::json(&list.iter().map(|c| serde_json::json!({ "id": c.id, "name": c.name })).collect::<Vec<_>>())
            }
            "/api/collection" => {
                let lib = roots.photos.clone().ok_or((404, "no photo library".to_string()))?;
                let id = need("id")?;
                let c = crate::collections::load(&lib).into_iter().find(|c| c.id == id).ok_or((404, "no such collection".to_string()))?;
                let cat = crate::catalog::Catalog::refresh_in(&self.catalogs, &lib).map_err(e500)?;
                let l2 = lib.clone();
                let text = move |t: &str| crate::collections::text_files(&l2, t, 2000);
                let people = crate::find::Directory::load(&lib);
                let found = crate::find::run(&lib, &cat, &c.query, &text, &people).map_err(e500)?;
                Response::json(&serde_json::json!({ "name": c.name, "shots": only(found_out(&roots, &signer, &lib, found)) }))
            }
            "/api/search" => {
                let lib = roots.photos.clone().ok_or((404, "no photo library".to_string()))?;
                let q = need("q")?;
                let cat = crate::catalog::Catalog::refresh_in(&self.catalogs, &lib).map_err(e500)?;
                let l2 = lib.clone();
                let text = move |t: &str| crate::collections::text_files(&l2, t, 2000);
                let mut a = crate::find::search(&lib, &cat, q, chrono::Local::now().date_naive(), &text).map_err(e500)?;
                if let Some(v) = roots.videos.clone()
                    && let Ok(vcat) = crate::catalog::Catalog::refresh_in(&self.catalogs, &v)
                {
                    let vl = v.clone();
                    let vtext = move |t: &str| crate::collections::text_files(&vl, t, 2000);
                    let _ = crate::find::also_in(&mut a, &v, &vcat, &vtext);
                }
                // Picks only looks further down the results for picks among them (still bounded).
                let mut found = a.found;
                found.truncate(if picks { SEARCH_MAX * 8 } else { SEARCH_MAX });
                let mut shots = only(found_out(&roots, &signer, &lib, found));
                shots.truncate(SEARCH_MAX);
                Response::json(&serde_json::json!({ "shots": shots }))
            }
            "/api/timeline/days" => {
                let idx = self.timeline(&roots)?;
                let days = idx.days(picks);
                let total: usize = days.iter().map(|(_, n)| n).sum();
                Response::json(&serde_json::json!({ "version": idx.version, "days": days, "total": total }))
            }
            "/api/timeline" => {
                use super::timeline::{PAGE, Start};
                let idx = self.timeline(&roots)?;
                let start = match (req.q("after"), req.q("at")) {
                    (Some(c), _) if !c.is_empty() => Start::After(c.to_string()),
                    (_, Some(d)) if !d.is_empty() => Start::Day(d.to_string()),
                    _ => Start::Top,
                };
                let limit = req.q("limit").and_then(|l| l.parse().ok()).unwrap_or(PAGE);
                let (page, next) = idx.page(picks, &start, limit);
                Response::json(&serde_json::json!({ "version": idx.version, "shots": page_out(&roots, &signer, &page), "next": next }))
            }
            "/api/photo" => {
                let id = need("id")?;
                let p = roots.resolve(id, false).ok_or((404, "no such photo".to_string()))?;
                Response::json(&details(&p))
            }
            _ => Response::error(404, "no such call"),
        })
    }

    // ---------- the timeline ----------

    /// The timeline's index for `roots`: from memory; rebuilt when a flags file changed; from the
    /// saved catalogs the first time (the drive is read now only for a library never catalogued),
    /// then read from the drive again in the background whenever it's older than [`TIMELINE_FRESH`].
    fn timeline(&self, roots: &Roots) -> Result<Arc<super::timeline::Index>, (u16, String)> {
        use crate::catalog::Catalog;
        let list: Vec<(char, PathBuf)> = roots
            .list()
            .into_iter()
            .filter(|(_, r)| r.join(crate::library::STATE_DIR).is_dir())
            .map(|(k, r)| (k, r.to_path_buf()))
            .collect();
        let flags_now: Vec<Option<SystemTime>> = list
            .iter()
            .map(|(_, r)| std::fs::metadata(r.join(crate::library::STATE_DIR).join("flags.json")).and_then(|m| m.modified()).ok())
            .collect();
        let mut c = self.timeline.lock().unwrap_or_else(|p| p.into_inner());
        if c.roots != list {
            *c = TimelineCache { roots: list.clone(), ..Default::default() };
        }
        if c.catalogs.is_empty() && !list.is_empty() {
            let mut all_fresh = true;
            for (k, root) in &list {
                let id = crate::library::library_id(root).map_err(e500)?;
                let mut cat = Catalog::load_in(&self.catalogs, &id);
                if cat.files.is_empty() {
                    cat = Catalog::refresh_in(&self.catalogs, root).map_err(e500)?;
                } else {
                    all_fresh = false;
                }
                c.catalogs.push((*k, Arc::new(cat)));
            }
            c.refreshed = all_fresh.then(Instant::now);
            c.index = None;
        }
        if c.index.is_none() || c.flags_seen != flags_now {
            let flags: Vec<HashMap<String, String>> = list.iter().map(|(_, r)| crate::library::load_flags(r)).collect();
            let libs: Vec<(char, &Catalog, &HashMap<String, String>)> =
                c.catalogs.iter().zip(&flags).map(|((k, cat), f)| (*k, cat.as_ref(), f)).collect();
            let idx = Arc::new(super::timeline::build(&libs));
            c.index = Some(idx);
            c.flags_seen = flags_now;
        }
        if c.refreshed.is_none_or(|t| t.elapsed() > TIMELINE_FRESH) && !c.refreshing && !list.is_empty() {
            c.refreshing = true;
            let (shared, dir) = (self.timeline.clone(), self.catalogs.clone());
            std::thread::spawn(move || {
                let fresh: Vec<(char, Arc<Catalog>)> =
                    list.iter().filter_map(|(k, r)| Catalog::refresh_in(&dir, r).ok().map(|cat| (*k, Arc::new(cat)))).collect();
                let mut c = shared.lock().unwrap_or_else(|p| p.into_inner());
                if c.roots == list && fresh.len() == list.len() {
                    c.catalogs = fresh;
                    c.index = None;
                }
                c.refreshed = Some(Instant::now());
                c.refreshing = false;
            });
        }
        Ok(c.index.clone().unwrap_or_default())
    }

    // ---------- pictures and clips ----------

    fn media(&self, req: &Request, rest: &str) -> Result<Response, (u16, String)> {
        let (kind, id) = rest.split_once('/').ok_or((404, "not found".to_string()))?;
        let (dev, until, sig) = (req.q("d").unwrap_or(""), req.q("x").unwrap_or(""), req.q("s").unwrap_or(""));
        let key = self.devices.media_key().map_err(e500)?;
        let until_n: u64 = until.parse().map_err(|_| (403, "bad address".to_string()))?;
        if !super::devices::same(sig, &sign(&key, dev, until_n, id)) || until_n < now_secs() || !self.devices.is_paired(dev) {
            return Err((403, "this address has expired or isn't this phone's: reload".into()));
        }
        let roots = self.roots();
        let path = roots.resolve(id, false).ok_or((404, "not found".to_string()))?;
        let cache = |r: Response| r.header("Cache-Control", "private, max-age=86400");
        match kind {
            "t" => {
                let w: u32 = req.q("w").and_then(|w| w.parse().ok()).unwrap_or(400).clamp(64, 1280);
                let bytes = (self.thumbs)(&path, w, req.q("e").filter(|e| !e.is_empty())).ok_or((404, "no picture".to_string()))?;
                Ok(cache(Response { status: 200, headers: vec![("Content-Type", "image/jpeg".into())], body: Body::Shared(bytes) }))
            }
            "v" | "s" => {
                if classify(&path) == Some(Kind::Video) {
                    return Err((404, "a clip has no picture to render: use its file".into()));
                }
                let (edge, wm) = if kind == "v" {
                    (Some(SCREEN_EDGE), false)
                } else {
                    (if req.q("size") == Some("full") { None } else { Some(SCREEN_EDGE) }, req.q("wm") == Some("1"))
                };
                let bytes = self.render(&path, edge, wm).map_err(e500)?;
                let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "photo".into());
                let name: String = stem.chars().filter(|c| c.is_ascii_alphanumeric() || "-_ ".contains(*c)).collect();
                Ok(cache(Response { status: 200, headers: vec![("Content-Type", "image/jpeg".into())], body: Body::Shared(bytes) })
                    .header("Content-Disposition", format!("inline; filename=\"{name}.jpg\"")))
            }
            "c" => {
                if classify(&path) != Some(Kind::Video) {
                    return Err((404, "not a clip".into()));
                }
                let file = std::fs::File::open(&path).map_err(e500)?;
                let size = file.metadata().map_err(e500)?.len();
                let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                let ct = if ext == "mov" { "video/quicktime" } else { "video/mp4" };
                match super::http::range(req.header("range"), size) {
                    Err(()) => Ok(Response::error(416, "bad range").header("Content-Range", format!("bytes */{size}"))),
                    Ok(None) => Ok(cache(Response {
                        status: 200,
                        headers: vec![("Content-Type", ct.into())],
                        body: Body::File { file, start: 0, len: size },
                    })
                    .header("Accept-Ranges", "bytes")),
                    Ok(Some((start, len))) => Ok(cache(Response {
                        status: 206,
                        headers: vec![("Content-Type", ct.into())],
                        body: Body::File { file, start, len },
                    })
                    .header("Accept-Ranges", "bytes")
                    .header("Content-Range", format!("bytes {start}-{}/{size}", start + len - 1))),
                }
            }
            _ => Err((404, "not found".into())),
        }
    }

    /// The photo with its edit as a JPEG through the export path (`develop::export::export`: crop,
    /// edit, the colour profile, the camera's details and shot time; never GPS or the place, which
    /// Instagram would publish), at `edge` (None: every pixel), with the owner's active watermarks
    /// when `wm`. Kept in memory by file, edit, size and watermarks.
    fn render(&self, path: &Path, edge: Option<u32>, wm: bool) -> anyhow::Result<Arc<Vec<u8>>> {
        use crate::develop::export::{Include, Options, Size, export, watermark};
        let s = Settings::load_from(&self.config);
        let marks = if wm { watermark::active(&s.watermarks)? } else { vec![] };
        let md = std::fs::metadata(path)?;
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
        let stamp = crate::develop::effective_stamp_of(path).unwrap_or_default();
        let key = blake3::hash(
            format!("{}|{}|{mtime}|{stamp}|{edge:?}|{}|{}", path.display(), md.len(), serde_json::to_string(&marks)?, s.develop_from_raw)
                .as_bytes(),
        )
        .to_hex()
        .to_string();
        if let Some(b) = self.renders.get(&key) {
            return Ok(b);
        }
        let _slot = Slot::take(&self.slots);
        if let Some(b) = self.renders.get(&key) {
            return Ok(b); // made while this one waited
        }
        let opts = Options {
            size: edge.map_or(Size::Full, |px| Size::LongEdge { px }),
            quality: if edge.is_some() { 88 } else { 92 },
            sharpen: edge.is_some(),
            include: Include { camera: true, caption: false, keywords: false, location: false },
            watermarks: marks,
            ..Options::default()
        };
        let tmp = std::env::temp_dir().join(format!("siftshot-phone-{}", uuid::Uuid::new_v4().simple()));
        let r = (|| -> anyhow::Result<Vec<u8>> {
            let edit = crate::develop::effective_edit(path);
            match export(path, &edit, &tmp, &opts, 0)? {
                crate::develop::export::Outcome::Written(f) | crate::develop::export::Outcome::Skipped(f) => Ok(std::fs::read(f)?),
            }
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        let b = Arc::new(r?);
        self.renders.insert(&key, b.clone());
        Ok(b)
    }

    // ---------- the web app's files ----------

    fn shell_file(&self, path: &str) -> Response {
        let page = |p: &str| self.shell.get(p);
        // A route of the app ("/", "/pair", "/day/…") is its page; a file is only ever a file the
        // shell has, by exact name: nothing is listed, nothing is read from disk.
        let (name, found) = match page(path) {
            Some(f) => (path.to_string(), Some(f)),
            None if !path.starts_with("/assets/") && !path.rsplit('/').next().unwrap_or("").contains('.') => {
                ("/index.html".to_string(), page("/index.html"))
            }
            None => (path.to_string(), None),
        };
        let Some((bytes, ct)) = found else { return Response::error(404, "not found") };
        // The policy goes on every file of the app, not only its page: a worker's policy is the one
        // its own script came with, so this is what holds the service worker (`/sw.js`) to it too.
        let r = Response::new(200, ct, bytes.into_owned()).header("Content-Security-Policy", CSP);
        if name.starts_with("/assets/") {
            r.header("Cache-Control", "public, max-age=31536000, immutable")
        } else {
            r.header("Cache-Control", "no-cache")
        }
    }
}

/// The web app's content security policy: its own files only, pictures and clips from itself (and
/// `blob:` for shared files), no frames, no plugins, nowhere else to talk to.
pub const CSP: &str = "default-src 'self'; img-src 'self' blob: data:; media-src 'self' blob:; connect-src 'self'; \
style-src 'self' 'unsafe-inline'; script-src 'self'; worker-src 'self'; manifest-src 'self'; object-src 'none'; \
base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

fn e500(e: impl std::fmt::Display) -> (u16, String) {
    (500, e.to_string())
}

fn now_secs() -> u64 {
    (now_ms() / 1000.0) as u64
}

/// Media addresses work until the end of the day after today (UTC), so they stay the same all
/// day and the phone's cache keeps them.
fn expiry() -> u64 {
    (now_secs() / 86_400 + 2) * 86_400
}

fn sign(key: &[u8; 32], device: &str, until: u64, id: &str) -> String {
    blake3::keyed_hash(key, format!("{device}|{until}|{id}").as_bytes()).to_hex()[..32].to_string()
}

fn b64(s: &str) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, s.as_bytes())
}

struct Signer {
    key: [u8; 32],
    device: String,
    until: u64,
}

impl Signer {
    /// `/m/<kind>/<id>?<extra>&d=…&x=…&s=…`
    fn url(&self, kind: &str, id: &str, extra: &str) -> String {
        let sig = sign(&self.key, &self.device, self.until, id);
        let extra = if extra.is_empty() { String::new() } else { format!("{extra}&") };
        format!("/m/{kind}/{id}?{extra}d={}&x={}&s={sig}", self.device, self.until)
    }
}

/// Counting semaphore for renders.
struct Slot<'a>(&'a (Mutex<usize>, Condvar));
impl<'a> Slot<'a> {
    fn take(s: &'a (Mutex<usize>, Condvar)) -> Slot<'a> {
        let mut n = s.0.lock().unwrap_or_else(|p| p.into_inner());
        while *n >= RENDERS_AT_ONCE {
            n = s.1.wait(n).unwrap_or_else(|p| p.into_inner());
        }
        *n += 1;
        Slot(s)
    }
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self.0.0.lock().unwrap_or_else(|p| p.into_inner()) -= 1;
        self.0.1.notify_one();
    }
}

/// The photo and video libraries (the video one only when it's a folder of its own).
pub struct Roots {
    pub photos: Option<PathBuf>,
    pub videos: Option<PathBuf>,
}

impl Roots {
    pub fn of(s: &Settings) -> Roots {
        let ok = |p: &Option<PathBuf>| p.clone().filter(|p| p.is_dir());
        let photos = ok(&s.photos.dest);
        let videos = ok(&s.videos.dest).filter(|v| Some(v) != photos.as_ref());
        Roots { photos, videos }
    }
    fn list(&self) -> Vec<(char, &Path)> {
        let mut v = vec![];
        if let Some(p) = &self.photos {
            v.push(('p', p.as_path()));
        }
        if let Some(p) = &self.videos {
            v.push(('v', p.as_path()));
        }
        v
    }
    fn root(&self, k: char) -> Option<&Path> {
        self.list().into_iter().find(|(c, _)| *c == k).map(|(_, p)| p)
    }

    /// The id of a file inside one of the libraries.
    pub fn id_of(&self, file: &Path) -> Option<String> {
        self.list()
            .into_iter()
            .find_map(|(k, root)| crate::relpath::RelPath::from_abs(root, file).map(|r| format!("{k}.{}", b64(r.as_str()))))
    }

    /// The file (or day folder, `dir`) an id names, only if it is safely inside its library (see
    /// the module's docs).
    pub fn resolve(&self, id: &str, dir: bool) -> Option<PathBuf> {
        let (k, enc) = id.split_once('.')?;
        let mut kc = k.chars();
        let (Some(k), None) = (kc.next(), kc.next()) else { return None };
        let root = self.root(k)?;
        let rel = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, enc).ok()?;
        let rel = String::from_utf8(rel).ok()?;
        let rel = crate::relpath::RelPath::parse(&rel).ok()?;
        if rel.as_str().split('/').any(|part| part.starts_with('.')) {
            return None;
        }
        let path = root.join(rel.as_str());
        let real = std::fs::canonicalize(&path).ok()?;
        let real_root = std::fs::canonicalize(root).ok()?;
        if !real.starts_with(&real_root) || real == real_root {
            return None;
        }
        if dir {
            real.is_dir().then_some(path)
        } else {
            (real.is_file() && matches!(classify(&real), Some(Kind::Raw | Kind::Jpeg | Kind::Video | Kind::Rendered))).then_some(path)
        }
    }
}

#[derive(serde::Serialize)]
struct DayOut {
    id: String,
    name: String,
    shots: usize,
    cover: Option<String>,
    videos: bool,
}

/// A shot as the phone sees it: names, marks and signed addresses, never a path.
#[derive(serde::Serialize)]
struct ShotOut {
    id: String,
    name: String,
    video: bool,
    taken: String,
    flag: Option<String>,
    rating: u8,
    label: Option<String>,
    edited: bool,
    aspect: f32,
    thumb: String,
    /// The screen picture (photos) or the clip (videos).
    view: String,
    /// The picture to share, without its options (`size`, `wm` are added by the phone).
    share: String,
    /// The file name to share as ("DSC01019.jpg", "C0001.MP4").
    file: String,
    bytes: u64,
}

fn shots_out(roots: &Roots, s: &Signer, shots: Vec<crate::browse::Shot>) -> Vec<ShotOut> {
    shots
        .into_iter()
        .filter_map(|sh| {
            let main = PathBuf::from(&sh.thumb);
            let id = roots.id_of(&main)?;
            let video = sh.kind == "video";
            let stem = sh.name.clone();
            let e = sh.edit_stamp.as_deref().map(|e| format!("&e={}", percent(e))).unwrap_or_default();
            let bytes = if video { std::fs::metadata(&main).map(|m| m.len()).unwrap_or(0) } else { 0 };
            Some(ShotOut {
                thumb: s.url("t", &id, &format!("w=400{e}")),
                view: if video { s.url("c", &id, "") } else { s.url("v", &id, e.trim_start_matches('&')) },
                share: if video { s.url("c", &id, "") } else { s.url("s", &id, e.trim_start_matches('&')) },
                file: if video {
                    main.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(stem.clone())
                } else {
                    format!("{stem}.jpg")
                },
                id,
                name: stem,
                video,
                taken: sh.taken,
                flag: sh.flag,
                rating: sh.rating,
                label: sh.label,
                edited: sh.edited,
                aspect: sh.aspect,
                bytes,
            })
        })
        .collect()
}

fn found_out(roots: &Roots, s: &Signer, lib: &Path, found: Vec<crate::collections::Found>) -> Vec<ShotOut> {
    let mut shots = vec![];
    for f in found {
        let root = f.library.as_deref().unwrap_or(lib);
        let items: Vec<crate::media::Item> = f.files.iter().filter_map(|r| crate::media::Item::from_path(&root.join(r))).collect();
        let Some(first) = items.first() else { continue };
        let refs: Vec<&crate::media::Item> = items.iter().collect();
        shots.push(crate::browse::make_shot(&first.group, &refs));
    }
    crate::browse::fill_marks(&mut shots);
    shots_out(roots, s, shots)
}

/// A page of the timeline as the phone sees it: one entry per position (`null` for a shot whose
/// files have gone since the catalog was read), so the phone's layout never shifts.
fn page_out(roots: &Roots, s: &Signer, page: &[&super::timeline::Entry]) -> Vec<Option<ShotOut>> {
    let mut at = vec![];
    let mut shots = vec![];
    for (i, e) in page.iter().enumerate() {
        let Some(root) = roots.root(e.lib) else { continue };
        let items: Vec<crate::media::Item> = e.files.iter().filter_map(|r| crate::media::Item::from_path(&root.join(r))).collect();
        let Some(first) = items.first() else { continue };
        let refs: Vec<&crate::media::Item> = items.iter().collect();
        shots.push(crate::browse::make_shot(&first.shot_id(), &refs));
        at.push(i);
    }
    crate::browse::fill_marks(&mut shots);
    let mut out: Vec<Option<ShotOut>> = (0..page.len()).map(|_| None).collect();
    for (i, shot) in at.into_iter().zip(shots) {
        out[i] = shots_out(roots, s, vec![shot]).pop();
    }
    out
}

fn percent(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// One photo's details, as the info panel shows them.
fn details(p: &Path) -> HashMap<&'static str, serde_json::Value> {
    use serde_json::json;
    let mut out = HashMap::new();
    out.insert("name", json!(p.file_name().map(|n| n.to_string_lossy().into_owned())));
    if let Some(m) = crate::media::read_meta(p) {
        out.insert("taken", json!(m.taken.map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string())));
        out.insert("camera", json!([m.make, m.model].into_iter().flatten().collect::<Vec<_>>().join(" ")));
        out.insert("lens", json!(m.lens));
        out.insert("iso", json!(m.iso));
        out.insert("aperture", json!(m.aperture));
        out.insert("shutter", json!(m.shutter));
        out.insert("focal", json!(m.focal));
    }
    if let Some(root) = crate::library::root_of(p)
        && let Some(rel) = crate::relpath::RelPath::from_abs(&root, p)
    {
        let i = crate::library::load_iptc(&root).remove(rel.as_str()).unwrap_or_default();
        out.insert("title", json!(i.title));
        out.insert("caption", json!(i.caption));
        out.insert("keywords", json!(crate::library::load_keywords(&root).remove(rel.as_str()).unwrap_or_default()));
    }
    out
}
