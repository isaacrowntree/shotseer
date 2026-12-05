//! Places (ADR 0019 "Map / GPS", ADR 0022): where photos and clips were taken, the place names
//! that go with it, and tagging photos with them.
//!
//! - **Where:** a sidecar's `exif:GPSLatitude`/`GPSLongitude` (what Lightroom's Map module writes)
//!   wins; else the photo's EXIF GPS block ([`crate::media::Meta::gps`]); for clips, the Sony
//!   `<clip>M01.XML` `ExifGPS` group, else the MP4's ISO 6709 location (`©xyz`, phones and DJI).
//! - **Names:** [`index::Gazetteer`], built from GeoNames (CC BY 4.0) when the "Place names"
//!   component is installed. Lookups never touch the network; without the component there are no
//!   names and everything else (the map, GPS search by coordinates) still works.
//! - **Tagging:** [`tag_many`] fills IPTC Sublocation / City / State / Country / Country Code
//!   (`Iptc4xmpCore:Location`, `photoshop:City`, `photoshop:State`, `photoshop:Country`,
//!   `Iptc4xmpCore:CountryCode` in the sidecar, through the
//!   library's `iptc.json` store) for photos that have GPS and no place yet. A place set by another
//!   app (a sidecar, a JPEG's own XMP) or by the user is never replaced.

pub mod index;
pub mod tiles;

use crate::media::{Kind, classify};
use anyhow::Result;
use index::Gazetteer;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub use index::{Place, distance_km};

/// The component id (see `components.rs`).
pub const COMPONENT: &str = "place-names";
/// What GeoNames' licence asks for, kept beside the index and shown in the app.
pub const ATTRIBUTION: &str =
    "Place names from GeoNames (https://www.geonames.org), licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/).\n";
/// A photo is named after a place only this close to it (km): further out (at sea, in a desert) it
/// stays unnamed rather than take a town it wasn't in.
pub const TAG_KM: f64 = 30.0;

/// A usable [latitude, longitude]: finite, in range, and not exactly 0,0 (what a camera writes
/// without a fix).
pub fn valid(p: [f64; 2]) -> Option<[f64; 2]> {
    let ok = p[0].is_finite() && p[1].is_finite() && p[0].abs() <= 90.0 && p[1].abs() <= 180.0 && !(p[0] == 0.0 && p[1] == 0.0);
    ok.then_some(p)
}

// ---------- where a file was taken ----------

/// The sidecar Lightroom keeps for this file, if there is one and it exists.
fn sidecar_xml(path: &Path) -> Option<String> {
    match crate::xmp::target(path) {
        crate::xmp::Target::Sidecar(p, _) => std::fs::read_to_string(p).ok(),
        crate::xmp::Target::Skip(_) => None,
    }
}

/// Where a photo or clip was taken: its sidecar's location first (set in Lightroom), then its own.
pub fn gps_of(path: &Path) -> Option<[f64; 2]> {
    if let Some(p) = sidecar_xml(path).and_then(|x| crate::xmp::gps(&x)) {
        return Some(p);
    }
    match classify(path)? {
        Kind::Video => clip_gps(path),
        Kind::Raw | Kind::Jpeg | Kind::Rendered => crate::media::read_meta(path).and_then(|m| m.gps),
        _ => None,
    }
}

/// A clip's location: Sony's XML (`ExifGPS` group), else the MP4's ISO 6709 string.
pub fn clip_gps(path: &Path) -> Option<[f64; 2]> {
    if let Some(p) = crate::media::sidecar_for(path).and_then(|x| std::fs::read_to_string(x).ok()).and_then(|s| sony_xml_gps(&s)) {
        return Some(p);
    }
    mp4_gps(path)
}

/// Sony's `<Group name="ExifGPS">` items: `Latitude` "35:39:51.632" with `LatitudeRef` "N" and the
/// same for longitude.
pub fn sony_xml_gps(xml: &str) -> Option<[f64; 2]> {
    let g = xml.find("name=\"ExifGPS\"")?;
    let end = xml[g..].find("</Group>").map_or(xml.len(), |e| g + e);
    let group = &xml[g..end];
    let item = |name: &str| -> Option<String> {
        let at = group.find(&format!("name=\"{name}\""))?;
        let rest = &group[at..];
        let tag_end = rest.find('>')?;
        let v = rest[..tag_end].find("value=\"")? + 7;
        let len = rest[v..].find('"')?;
        Some(rest[v..v + len].trim().to_string())
    };
    let dms = |s: &str| -> Option<f64> {
        let p: Vec<f64> = s.split(':').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().ok()?;
        match p.as_slice() {
            [d] => Some(*d),
            [d, m] => Some(d + m / 60.0),
            [d, m, s] => Some(d + m / 60.0 + s / 3600.0),
            _ => None,
        }
    };
    let lat = dms(&item("Latitude")?)?;
    let lon = dms(&item("Longitude")?)?;
    let lat = if item("LatitudeRef").is_some_and(|r| r.eq_ignore_ascii_case("S")) { -lat } else { lat };
    let lon = if item("LongitudeRef").is_some_and(|r| r.eq_ignore_ascii_case("W")) { -lon } else { lon };
    valid([lat, lon])
}

/// An ISO 6709 point as phones, DJI and QuickTime write it: "+33.8688+151.2093/" (altitude and a
/// trailing "/" optional).
pub fn parse_iso6709(s: &str) -> Option<[f64; 2]> {
    let s = s.trim().trim_end_matches('/');
    let b = s.as_bytes();
    if b.first().is_none_or(|c| *c != b'+' && *c != b'-') {
        return None;
    }
    let second = b.iter().skip(1).position(|c| *c == b'+' || *c == b'-')? + 1;
    let third = b.iter().skip(second + 1).position(|c| *c == b'+' || *c == b'-').map_or(b.len(), |p| p + second + 1);
    let lat: f64 = s[..second].parse().ok()?;
    let lon: f64 = s[second..third].parse().ok()?;
    valid([lat, lon])
}

/// The MP4's `moov/udta/©xyz` (phones, DJI, GoPro), else an ISO 6709 string anywhere in `moov/meta`
/// (QuickTime's `com.apple.quicktime.location.ISO6709` item).
pub fn mp4_gps(path: &Path) -> Option<[f64; 2]> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let (moov, moov_len) = find_box(&mut f, 0, len, b"moov")?;
    let moov_end = moov.checked_add(moov_len)?;
    if let Some((udta, udta_len)) = find_box(&mut f, moov, moov_end, b"udta")
        && let Some((xyz, xyz_len)) = find_box(&mut f, udta, udta + udta_len, b"\xA9xyz")
        && xyz_len > 4
        && xyz_len < 256
    {
        // u16 length, u16 language, then the text.
        let mut b = vec![0u8; xyz_len as usize];
        f.seek(SeekFrom::Start(xyz)).ok()?;
        f.read_exact(&mut b).ok()?;
        if let Some(p) = parse_iso6709(&String::from_utf8_lossy(&b[4..])) {
            return Some(p);
        }
    }
    let (meta, meta_len) = find_box(&mut f, moov, moov_end, b"meta")?;
    if meta_len > 1 << 20 {
        return None;
    }
    let mut b = vec![0u8; meta_len as usize];
    f.seek(SeekFrom::Start(meta)).ok()?;
    f.read_exact(&mut b).ok()?;
    let text = String::from_utf8_lossy(&b);
    if !text.contains("location.ISO6709") {
        return None;
    }
    // Each `data` atom's text; the first one that is a point is the location.
    text.match_indices("data").find_map(|(i, _)| {
        let rest = text.get(i + 12..)?;
        let end = rest.find(|c: char| !(c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | '/'))).unwrap_or(rest.len());
        parse_iso6709(&rest[..end])
    })
}

/// A child box between `start` and `end`: (payload offset, payload length).
fn find_box(f: &mut std::fs::File, start: u64, end: u64, want: &[u8; 4]) -> Option<(u64, u64)> {
    let mut at = start;
    for _ in 0..4096 {
        if at.checked_add(8)? > end {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let mut head = 8;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes([h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]]);
            head = 16;
        } else if size == 0 {
            size = end - at;
        }
        let next = at.checked_add(size)?;
        if size < head || next > end {
            return None;
        }
        if &h[4..8] == want {
            return Some((at + head, size - head));
        }
        at = next;
    }
    None
}

// ---------- the place-name index ----------

static SHARED: Mutex<Option<(PathBuf, std::time::SystemTime, Arc<Gazetteer>)>> = Mutex::new(None);

/// The installed index's file, if the component is there.
pub fn index_file() -> Option<PathBuf> {
    crate::components::installed(COMPONENT)?;
    let f = crate::components::dir(COMPONENT).join(index::FILE);
    f.is_file().then_some(f)
}

/// The installed place-name index, read once and kept (re-read when the component is reinstalled).
/// `None` without the component, or with a damaged one (said once in the log).
pub fn gazetteer() -> Option<Arc<Gazetteer>> {
    let f = index_file()?;
    let mtime = std::fs::metadata(&f).and_then(|m| m.modified()).ok()?;
    let mut g = SHARED.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((p, t, gz)) = g.as_ref()
        && *p == f
        && *t == mtime
    {
        return Some(gz.clone());
    }
    match Gazetteer::load(&f) {
        Ok(gz) => {
            let gz = Arc::new(gz);
            *g = Some((f, mtime, gz.clone()));
            Some(gz)
        }
        Err(e) => {
            tracing::warn!("place names unavailable: {e:#}");
            None
        }
    }
}

// ---------- tagging ----------

/// What tagging did (or would do) to one photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Its place was written.
    Tagged,
    /// A dry run: it would be written.
    WouldTag,
    /// It already has a place (yours, Lightroom's or another app's): left as it is.
    HasPlace,
    /// No location in the file or its sidecar.
    NoGps,
    /// No named place within [`TAG_KM`].
    NoPlaceNear,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
pub struct Tagging {
    pub path: String,
    pub outcome: Outcome,
    /// The place found from its GPS.
    pub place: Option<Place>,
    /// The place it already had ("Sydney, Australia") and who set it ("Shotseer", "its sidecar",
    /// "the photo itself").
    pub existing: Option<String>,
    pub existing_from: Option<String>,
}

fn has_place(i: &crate::library::Iptc) -> Option<String> {
    let parts: Vec<&str> =
        [&i.location, &i.city, &i.state, &i.country].into_iter().flatten().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// A place another app set: in the sidecar, or (JPEG, HEIC, TIFF) in the file's own XMP.
fn others_place(path: &Path) -> Option<(String, &'static str)> {
    if let Some(x) = sidecar_xml(path)
        && let Some(p) = has_place(&crate::xmp::carried(&x).iptc)
    {
        return Some((p, "its sidecar"));
    }
    if matches!(classify(path), Some(Kind::Jpeg)) {
        let b = std::fs::read(path).ok()?;
        let x = crate::tools::jpeg::xmp(&b)?;
        return has_place(&crate::xmp::carried(&x).iptc).map(|p| (p, "the photo itself"));
    }
    None
}

/// Name each photo's place from its GPS, never over a place it has (yours or another app's).
/// `dry_run` writes nothing. Photos outside a Shotseer library are reported, not written.
pub fn tag_many(photos: &[PathBuf], gaz: &Gazetteer, dry_run: bool) -> Result<Vec<Tagging>> {
    let mut iptc_of: HashMap<PathBuf, HashMap<String, crate::library::Iptc>> = HashMap::new();
    let mut out = Vec::with_capacity(photos.len());
    for photo in photos {
        let root = crate::library::root_of(photo);
        let rel = root.as_ref().and_then(|r| photo.strip_prefix(r).ok()).map(|r| r.to_string_lossy().replace('\\', "/"));
        let mine = match (&root, &rel) {
            (Some(r), Some(rel)) => iptc_of.entry(r.clone()).or_insert_with(|| crate::library::load_iptc(r)).get(rel).cloned(),
            _ => None,
        }
        .unwrap_or_default();
        let mut t =
            Tagging { path: photo.display().to_string(), outcome: Outcome::NoGps, place: None, existing: None, existing_from: None };
        let existing = has_place(&mine).map(|p| (p, "Shotseer")).or_else(|| others_place(photo));
        let place = gps_of(photo).map(|g| gaz.locate(g, TAG_KM));
        t.outcome = match (&existing, &place) {
            (Some(_), _) => Outcome::HasPlace,
            (None, None) => Outcome::NoGps,
            (None, Some(None)) => Outcome::NoPlaceNear,
            (None, Some(Some(_))) if dry_run || root.is_none() => Outcome::WouldTag,
            (None, Some(Some(p))) => {
                let mut i = mine.clone();
                i.location = p.sublocation.clone();
                i.city = Some(p.name.clone());
                i.state = p.state.clone();
                i.country = Some(p.country.clone()).filter(|c| !c.is_empty());
                i.country_code = Some(p.country_code.clone()).filter(|c| !c.trim().is_empty());
                crate::library::set_iptc(photo, &i)?;
                if let (Some(r), Some(rel)) = (&root, &rel) {
                    iptc_of.entry(r.clone()).or_default().insert(rel.clone(), i);
                }
                Outcome::Tagged
            }
        };
        if let Some((p, from)) = existing {
            t.existing = Some(p);
            t.existing_from = Some(from.to_string());
        }
        t.place = place.flatten();
        out.push(t);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests;
