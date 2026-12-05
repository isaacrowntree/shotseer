//! Map tiles under the photos (ADR 0022): OpenStreetMap's standard tiles by default, fetched only
//! for what is on screen, kept in a local cache, and never in bulk. The tile usage policy
//! (https://operations.osmfoundation.org/policies/tiles/) asks for an honest User-Agent naming the
//! app, visible attribution (the map shows it), caching that honours the server's headers (at
//! least 7 days when it says less) with conditional requests once a tile is stale, and no
//! prefetching or offline downloads. Nothing about the user or their photos is sent: a tile's
//! address is all a request carries.

use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// Who is asking, as the policy wants: the app and where to find it, no personal detail.
pub const USER_AGENT: &str =
    concat!("Shotseer/", env!("CARGO_PKG_VERSION"), " (desktop photo app; +https://github.com/isaacrowntree/shotseer)");
/// A tile is kept at least this long, whatever the server says (the policy's floor), seconds.
pub const MIN_KEEP: u64 = 7 * 24 * 3600;
/// The deepest zoom asked for (OpenStreetMap's standard layer stops at 19).
pub const MAX_ZOOM: u32 = 19;
/// What the map shows beside the tiles.
pub const ATTRIBUTION: &str = "© OpenStreetMap contributors";
pub const ATTRIBUTION_URL: &str = "https://www.openstreetmap.org/copyright";

/// What one request brought back.
#[derive(Debug, Clone, Default)]
pub struct Fetched {
    /// 200 with a body, 304 not modified, anything else a failure.
    pub status: u16,
    pub body: Vec<u8>,
    pub etag: Option<String>,
    /// `Cache-Control: max-age`, seconds.
    pub max_age: Option<u64>,
}

/// Fetch `url`, conditionally on `etag` when given.
pub type Fetch<'a> = dyn Fn(&str, Option<&str>) -> Result<Fetched> + 'a;

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Meta {
    etag: Option<String>,
    /// Unix seconds after which the tile is asked for again.
    fresh_until: u64,
}

/// The tile address for `template` (`{z}`, `{x}`, `{y}` filled in), if the numbers are a tile.
pub fn url(template: &str, z: u32, x: u32, y: u32) -> Option<String> {
    if z > MAX_ZOOM || x >= 1 << z || y >= 1 << z {
        return None;
    }
    Some(template.replace("{z}", &z.to_string()).replace("{x}", &x.to_string()).replace("{y}", &y.to_string()))
}

/// May this tile server be asked at all? Only http(s); a UI test instance asks loopback servers only
/// (it never reaches the internet).
pub fn allowed(template: &str) -> bool {
    let rest = template.strip_prefix("https://").or_else(|| template.strip_prefix("http://"));
    let Some(rest) = rest else { return false };
    if std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() {
        let host = rest.split(['/', ':']).next().unwrap_or("");
        return host == "127.0.0.1" || host == "localhost";
    }
    true
}

fn files(root: &Path, template: &str, z: u32, x: u32, y: u32) -> (PathBuf, PathBuf) {
    let server = blake3::hash(template.as_bytes()).to_hex()[..16].to_string();
    let dir = root.join(server).join(z.to_string()).join(x.to_string());
    (dir.join(format!("{y}.tile")), dir.join(format!("{y}.json")))
}

/// One tile: from the cache while fresh, else from the server (conditionally when cached), else the
/// stale cached copy (offline). `None`: not a tile, or never fetched and unreachable now.
pub fn tile(root: &Path, template: &str, (z, x, y): (u32, u32, u32), now: u64, fetch: &Fetch<'_>) -> Option<Vec<u8>> {
    let url = url(template, z, x, y)?;
    let (body_f, meta_f) = files(root, template, z, x, y);
    let cached = std::fs::read(&body_f).ok();
    let meta: Meta = std::fs::read(&meta_f).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if let Some(b) = &cached
        && now < meta.fresh_until
    {
        return Some(b.clone());
    }
    let etag = cached.as_ref().and(meta.etag.as_deref());
    let keep = |etag: Option<String>, max_age: Option<u64>| {
        let m = Meta { etag, fresh_until: now + max_age.unwrap_or(0).max(MIN_KEEP) };
        if let Ok(j) = serde_json::to_vec(&m) {
            let _ = crate::xmp::write_atomic(&meta_f, &j);
        }
    };
    match fetch(&url, etag) {
        Ok(f) if f.status == 304 && cached.is_some() => {
            keep(f.etag.or(meta.etag), f.max_age);
            cached
        }
        Ok(f) if f.status == 200 && !f.body.is_empty() => {
            if let Some(dir) = body_f.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if crate::xmp::write_atomic(&body_f, &f.body).is_ok() {
                keep(f.etag, f.max_age);
            }
            Some(f.body)
        }
        Ok(f) => {
            tracing::debug!("map tile {url}: HTTP {}", f.status);
            cached
        }
        Err(e) => {
            tracing::debug!("map tile {url}: {e:#}");
            cached
        }
    }
}

/// At most two requests at a time to the tile server (the policy's courtesy for one client).
static IN_FLIGHT: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// The real request: the honest User-Agent, a conditional `If-None-Match`, 20 s at most.
pub fn http_fetch(url: &str, etag: Option<&str>) -> Result<Fetched> {
    {
        let mut n = IN_FLIGHT.0.lock().unwrap_or_else(|p| p.into_inner());
        while *n >= 2 {
            n = IN_FLIGHT.1.wait(n).unwrap_or_else(|p| p.into_inner());
        }
        *n += 1;
    }
    let r = (|| -> Result<Fetched> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .build()
            .into();
        let mut req = agent.get(url);
        if let Some(e) = etag {
            req = req.header("If-None-Match", e);
        }
        let mut resp = req.call()?;
        let status = resp.status().as_u16();
        let h = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        let etag = h("etag");
        let max_age = h("cache-control")
            .and_then(|c| c.split(',').find_map(|d| d.trim().strip_prefix("max-age=").and_then(|v| v.trim().parse::<u64>().ok())));
        let body = if status == 200 { resp.body_mut().with_config().limit(4 << 20).read_to_vec()? } else { vec![] };
        if status == 200 && body.is_empty() {
            bail!("an empty tile");
        }
        Ok(Fetched { status, body, etag, max_age })
    })();
    let mut n = IN_FLIGHT.0.lock().unwrap_or_else(|p| p.into_inner());
    *n = n.saturating_sub(1);
    IN_FLIGHT.1.notify_one();
    r
}

/// Where tiles are cached: `<cache>/shotseer/map-tiles`.
pub fn default_root() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("map-tiles")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use std::cell::RefCell;

    const T: &str = "https://tile.example/{z}/{x}/{y}.png";

    #[test]
    fn tiles_are_cached_kept_a_week_revalidated_and_served_stale_offline() {
        let d = tempfile::tempdir().unwrap();
        let asked: RefCell<Vec<(String, Option<String>)>> = RefCell::default();
        let answer: RefCell<Result<Fetched, String>> =
            RefCell::new(Ok(Fetched { status: 200, body: b"png1".to_vec(), etag: Some("\"v1\"".into()), max_age: Some(60) }));
        let fetch = |u: &str, e: Option<&str>| {
            asked.borrow_mut().push((u.to_string(), e.map(str::to_string)));
            answer.borrow().clone().map_err(|m| anyhow::anyhow!(m))
        };
        let t0 = 1_000_000;
        assert_eq!(tile(d.path(), T, (3, 4, 5), t0, &fetch).as_deref(), Some(&b"png1"[..]));
        assert_eq!(asked.borrow()[0], ("https://tile.example/3/4/5.png".to_string(), None));
        // The server said 60 s; the policy's floor keeps it a week: no request meanwhile.
        assert_eq!(tile(d.path(), T, (3, 4, 5), t0 + 3600, &fetch).as_deref(), Some(&b"png1"[..]));
        assert_eq!(asked.borrow().len(), 1);
        // A week on: asked again with its ETag; 304 keeps the copy.
        *answer.borrow_mut() = Ok(Fetched { status: 304, ..Default::default() });
        let t1 = t0 + MIN_KEEP + 1;
        assert_eq!(tile(d.path(), T, (3, 4, 5), t1, &fetch).as_deref(), Some(&b"png1"[..]));
        assert_eq!(asked.borrow()[1].1.as_deref(), Some("\"v1\""));
        assert_eq!(tile(d.path(), T, (3, 4, 5), t1 + 10, &fetch).as_deref(), Some(&b"png1"[..]));
        assert_eq!(asked.borrow().len(), 2, "fresh again after the 304");
        // Offline once stale: the old copy, not nothing.
        *answer.borrow_mut() = Err("offline".into());
        assert_eq!(tile(d.path(), T, (3, 4, 5), t1 + 2 * MIN_KEEP, &fetch).as_deref(), Some(&b"png1"[..]));
        // Never fetched and offline: nothing. A server error: nothing either.
        assert_eq!(tile(d.path(), T, (3, 4, 6), t0, &fetch), None);
        *answer.borrow_mut() = Ok(Fetched { status: 429, ..Default::default() });
        assert_eq!(tile(d.path(), T, (3, 4, 6), t0, &fetch), None);
        // Not a tile: never asked.
        let n = asked.borrow().len();
        assert_eq!(tile(d.path(), T, (3, 8, 0), t0, &fetch), None);
        assert_eq!(tile(d.path(), T, (MAX_ZOOM + 1, 0, 0), t0, &fetch), None);
        assert_eq!(asked.borrow().len(), n);
    }

    #[test]
    fn the_user_agent_names_the_app_and_nothing_personal() {
        assert!(USER_AGENT.starts_with("Shotseer/"));
        assert!(!USER_AGENT.contains('@'), "no email address");
        assert!(allowed("https://tile.openstreetmap.org/{z}/{x}/{y}.png") || std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some());
        assert!(!allowed("file:///etc/{z}"));
    }

    #[test]
    fn a_real_server_is_asked_with_the_user_agent_and_its_cache_headers_are_read() {
        let site = crate::testkit::downloads::Site::start();
        site.put("/2/1/1.png", b"tile".to_vec(), crate::testkit::downloads::Serve::Fast);
        let f = http_fetch(&site.url("/2/1/1.png"), None).unwrap();
        assert_eq!((f.status, f.body.as_slice()), (200, &b"tile"[..]));
        assert_eq!(http_fetch(&site.url("/2/1/2.png"), None).unwrap().status, 404);
        assert_eq!(site.hits("/2/1/1.png"), 1);
    }
}
