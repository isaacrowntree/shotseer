//! Places and the map (ADR 0022): where the library's photos were taken, their place names
//! (offline, the "Place names" component), tagging them, and the `tile://` protocol that serves
//! map tiles from the local cache (fetched from OpenStreetMap only for what is on screen, while
//! Settings › Map tiles is on).
//!
//! URL: tile://localhost/<z>/<x>/<y>

use crate::prelude::*;
use siftshot::places::{self, tiles};
use tauri::UriSchemeResponder;
use tauri::http::{Request, Response};

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! places_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            places::map_points,
            places::map_shots,
            places::tag_places,
            places::open_map_credit,
        ] $($rest)*)
    };
}
pub(crate) use places_commands;

/// A shot with a location.
#[derive(Serialize, specta::Type)]
pub(crate) struct MapPoint {
    /// The shot's files (absolute; raw first): `map_shots` turns a selection into shots.
    files: Vec<String>,
    lat: f64,
    lon: f64,
    /// `YYYY-MM-DDTHH:MM:SS`.
    taken: String,
    /// "Bondi Beach, New South Wales, Australia" when place names are installed.
    place: Option<String>,
}

/// The library on the map.
#[derive(Serialize, specta::Type)]
pub(crate) struct MapPoints {
    points: Vec<MapPoint>,
    /// Shots in the library, with or without a location.
    shots: u32,
    /// Place names are installed (else none are named, and tagging asks for the download).
    names: bool,
    /// Settings › Map tiles is on (else the offline outline only).
    tiles: bool,
    /// What the map must show beside the tiles (the tile server's licence), and where it links.
    attribution: String,
    attribution_url: String,
    /// GeoNames' credit, shown while names are in use.
    names_attribution: String,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn map_points() -> Res<MapPoints> {
    tauri::async_runtime::spawn_blocking(|| {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let cat = siftshot::catalog::Catalog::refresh_in(&siftshot::catalog::default_dir(), &lib).map_err(err)?;
        let g = places::gazetteer();
        let shots = cat.shots();
        let points = shots
            .iter()
            .filter_map(|(_, files)| {
                let r = files.iter().find(|r| r.gps.is_some())?;
                let [lat, lon] = r.gps?;
                Some(MapPoint {
                    files: files.iter().map(|f| lib.join(&f.rel).display().to_string()).collect(),
                    lat,
                    lon,
                    taken: r.taken.clone(),
                    place: g.as_ref().and_then(|g| g.nearest([lat, lon], places::TAG_KM)).map(|p| p.label()),
                })
            })
            .collect();
        let s = Settings::load().map;
        Ok(MapPoints {
            points,
            shots: shots.len() as u32,
            names: g.is_some(),
            tiles: s.tiles && tiles::allowed(&s.tile_url),
            attribution: tiles::ATTRIBUTION.into(),
            attribution_url: tiles::ATTRIBUTION_URL.into(),
            names_attribution: "Place names: GeoNames (CC BY 4.0)".into(),
        })
    })
    .await
    .map_err(err)?
}

/// Shots for map points (their `files`), in the given order, with your marks.
#[tauri::command]
#[specta::specta]
pub(crate) async fn map_shots(groups: Vec<Vec<String>>) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut shots: Vec<Shot> = groups
            .iter()
            .filter_map(|g| {
                let items: Vec<Item> = g.iter().filter_map(|f| local_path(f)).filter_map(|p| Item::from_path(&p)).collect();
                let first = items.first()?;
                let refs: Vec<&Item> = items.iter().collect();
                Some(make_shot(&first.group, &refs))
            })
            .collect();
        siftshot::browse::fill_marks(&mut shots);
        Ok(shots)
    })
    .await
    .map_err(err)?
}

/// What tagging places did.
#[derive(Serialize, specta::Type)]
pub(crate) struct TagSummary {
    tagged: u32,
    kept: u32,
    no_gps: u32,
    no_place_near: u32,
    photos: Vec<places::Tagging>,
}

/// Name the places of these photos from their GPS (never over a place they have).
#[tauri::command]
#[specta::specta]
pub(crate) async fn tag_places(paths: Vec<String>, dry_run: bool) -> Res<TagSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let g = places::gazetteer().ok_or("Place names aren't installed: get them in Settings › Updates & components.")?;
        let photos: Vec<PathBuf> = paths.iter().filter_map(|p| local_path(p)).collect();
        let done = places::tag_many(&photos, &g, dry_run).map_err(err)?;
        let n = |o: &[places::Outcome]| done.iter().filter(|t| o.contains(&t.outcome)).count() as u32;
        use places::Outcome::*;
        Ok(TagSummary {
            tagged: n(&[Tagged, WouldTag]),
            kept: n(&[HasPlace]),
            no_gps: n(&[NoGps]),
            no_place_near: n(&[NoPlaceNear]),
            photos: done,
        })
    })
    .await
    .map_err(err)?
}

/// Open a credit's page in the browser: "tiles" (OpenStreetMap's copyright) or "names" (GeoNames).
/// Only these two addresses: the page never names one.
#[tauri::command]
#[specta::specta]
pub(crate) fn open_map_credit(app: AppHandle, which: String) -> Res<()> {
    let url = match which.as_str() {
        "tiles" => tiles::ATTRIBUTION_URL,
        "names" => "https://www.geonames.org",
        _ => return Err("unknown credit".into()),
    };
    if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() {
        return Ok(()); // a UI test never opens a browser
    }
    app.opener().open_url(url, None::<&str>).map_err(err)
}

// ---------- tile:// ----------

fn respond(resp: UriSchemeResponder, status: u16, body: Vec<u8>) {
    let ty = if body.starts_with(b"\x89PNG") {
        "image/png"
    } else if body.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else {
        "application/octet-stream"
    };
    let r = Response::builder()
        .status(status)
        .header("Content-Type", ty)
        .header("Cache-Control", if status == 200 { "max-age=86400" } else { "no-store" })
        .header("Access-Control-Allow-Origin", "*")
        .body(body)
        .unwrap_or_else(|_| Response::new(vec![]));
    resp.respond(r);
}

/// Serve one map tile: off (Settings) or not a tile → 404; else from the cache or the server, on a
/// thread of its own (the server allows two requests at a time; the rest wait their turn).
pub(crate) fn serve_tile(req: Request<Vec<u8>>, resp: UriSchemeResponder) {
    // `convertFileSrc("z/x/y", "tile")` sends the slashes percent-encoded.
    let path = percent_encoding::percent_decode_str(req.uri().path()).decode_utf8_lossy().into_owned();
    let nums: Vec<u32> = path.trim_matches('/').split('/').filter_map(|n| n.trim_end_matches(".png").parse().ok()).collect();
    let s = Settings::load().map;
    let [z, x, y] = nums[..] else { return respond(resp, 404, vec![]) };
    if !s.tiles || !tiles::allowed(&s.tile_url) {
        return respond(resp, 404, vec![]);
    }
    std::thread::spawn(move || {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        match tiles::tile(&tiles::default_root(), &s.tile_url, (z, x, y), now, &tiles::http_fetch) {
            Some(b) => respond(resp, 200, b),
            None => respond(resp, 404, vec![]),
        }
    });
}
