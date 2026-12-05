//! What a library holds, remembered off the drive: one record per shot (path, size, time,
//! camera, lens), kept in the data folder under the library's id.
//!
//! It serves two things. Smart collections ([`crate::collections`]) filter it instead of reading
//! every photo's EXIF on each query. And an unplugged library can still be browsed: its days and
//! shots come from here, their thumbnails from the thumbnail cache, all marked offline
//! ([`offline_days`], [`offline_shots`]).
//!
//! Refreshing is incremental: a file whose size and modification time are unchanged keeps its
//! record, so only new or changed photos are read. A library that isn't there is never refreshed
//! (its catalog stays as it was last seen).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Bump when the record changes: catalogs are rebuilt (ADR 0001), the library itself is untouched.
const VERSION: u32 = 3; // 2: focal length; 3: where it was taken

/// One file of a shot as the catalog remembers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Library-relative path, `/` separators.
    pub rel: String,
    pub size: u64,
    /// Modification time, seconds since 1970 (with `size`, finds the cached thumbnail offline).
    pub mtime: u64,
    /// "raw" | "jpeg" | "rendered" | "video"
    pub kind: String,
    /// Shot time (camera-local, `YYYY-MM-DDTHH:MM:SS`), from EXIF, else the file's time.
    pub taken: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
    /// Focal length in mm, as shot (EXIF FocalLength).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal: Option<f32>,
    /// Where it was taken, [latitude, longitude]: its sidecar's location (Lightroom's Map module),
    /// else its own EXIF / clip metadata ([`crate::places::gps_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gps: Option<[f64; 2]>,
    /// Its sidecar's modification time when read (a location set in Lightroom later re-reads it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    /// The library's id (`.shotseer/library-id`).
    pub id: String,
    /// Where the library was last seen.
    pub root: PathBuf,
    /// When it was last refreshed (RFC 3339).
    pub seen: String,
    /// By `rel`.
    pub files: BTreeMap<String, Record>,
}

/// Where catalogs live: `SHOTSEER_CATALOGS`, else `<data>/shotseer/libraries`.
pub fn default_dir() -> PathBuf {
    std::env::var_os("SHOTSEER_CATALOGS")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("shotseer").join("libraries"))
}

fn file_in(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn kind_name(k: crate::media::Kind) -> Option<&'static str> {
    use crate::media::Kind::*;
    match k {
        Raw => Some("raw"),
        Jpeg => Some("jpeg"),
        Rendered => Some("rendered"),
        Video => Some("video"),
        _ => None,
    }
}

impl Catalog {
    /// The catalog last saved for this library id (empty if none).
    pub fn load_in(dir: &Path, id: &str) -> Catalog {
        std::fs::read(file_in(dir, id))
            .ok()
            .and_then(|b| serde_json::from_slice::<Catalog>(&b).ok())
            .filter(|c| c.version == VERSION)
            .unwrap_or_else(|| Catalog { version: VERSION, id: id.to_string(), ..Default::default() })
    }

    /// Every saved catalog (for libraries that may be offline).
    pub fn all_in(dir: &Path) -> Vec<Catalog> {
        let mut v: Vec<Catalog> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_slice::<Catalog>(&std::fs::read(e.path()).ok()?).ok())
            .filter(|c| c.version == VERSION)
            .collect();
        v.sort_by(|a, b| a.root.cmp(&b.root));
        v
    }

    pub fn save_in(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        crate::xmp::write_atomic(&file_in(dir, &self.id), &serde_json::to_vec(self)?)
    }

    /// Re-read the library at `root` (only new and changed files) and save. Errors if it isn't there.
    pub fn refresh_in(dir: &Path, root: &Path) -> Result<Catalog> {
        anyhow::ensure!(root.join(crate::library::STATE_DIR).is_dir(), "{} isn't a shotseer library (or isn't plugged in)", root.display());
        let id = crate::library::library_id(root)?;
        let old = Self::load_in(dir, &id);
        let all: Vec<PathBuf> = walkdir::WalkDir::new(root)
            .min_depth(1)
            .into_iter()
            .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !crate::library::skip_dir(e))
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .collect();
        // Sidecars by folder + stem (any case): a location Lightroom sets there changes the record.
        let stem_key = |p: &Path| p.with_extension("").to_string_lossy().to_lowercase();
        let sidecars: HashMap<String, u64> = all
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp")))
            .filter_map(|p| {
                let t = std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
                Some((stem_key(p), t))
            })
            .collect();
        let files: Vec<PathBuf> = all.into_iter().filter(|p| crate::media::classify(p).and_then(kind_name).is_some()).collect();
        use rayon::prelude::*;
        let recs: Vec<Record> = files
            .par_iter()
            .filter_map(|p| {
                let rel = p.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
                let md = std::fs::metadata(p).ok()?;
                let mtime = md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
                let side = sidecars.get(&stem_key(p)).copied();
                if let Some(r) = old.files.get(&rel).filter(|r| r.size == md.len() && r.mtime == mtime && r.side == side) {
                    return Some(r.clone());
                }
                let kind = crate::media::classify(p).and_then(kind_name)?;
                let item = crate::media::Item::from_path(p)?;
                let (camera, lens, focal) = if kind == "video" {
                    (None, None, None)
                } else {
                    let l = crate::lens::exif::read(p);
                    (
                        l.as_ref().and_then(|l| l.model.clone()),
                        l.as_ref().and_then(|l| l.lens_model.clone()),
                        l.and_then(|l| l.focal).map(|f| f as f32),
                    )
                };
                Some(Record {
                    rel,
                    size: md.len(),
                    mtime,
                    kind: kind.into(),
                    taken: item.taken.format("%Y-%m-%dT%H:%M:%S").to_string(),
                    camera,
                    lens,
                    focal,
                    gps: crate::places::gps_of(p),
                    side,
                })
            })
            .collect();
        let c = Catalog {
            version: VERSION,
            id,
            root: root.to_path_buf(),
            seen: chrono::Local::now().to_rfc3339(),
            files: recs.into_iter().map(|r| (r.rel.clone(), r)).collect(),
        };
        c.save_in(dir).context("saving the library catalog")?;
        Ok(c)
    }

    /// Shots: files grouped as the library shows them (same folder and name stem), keyed by the
    /// first file's path without extension. Raw before JPEG within a shot.
    pub fn shots(&self) -> Vec<(String, Vec<&Record>)> {
        let mut by: BTreeMap<String, Vec<&Record>> = BTreeMap::new();
        for r in self.files.values() {
            let stem = match r.rel.rsplit_once('.') {
                Some((s, _)) => s.to_lowercase(),
                None => r.rel.to_lowercase(),
            };
            by.entry(stem).or_default().push(r);
        }
        let rank = |k: &str| match k {
            "raw" => 0,
            "jpeg" => 1,
            "rendered" => 2,
            _ => 3,
        };
        by.into_iter()
            .map(|(k, mut v)| {
                v.sort_by_key(|r| rank(&r.kind));
                (k, v)
            })
            .collect()
    }

    /// Is the library plugged in right now?
    pub fn online(&self) -> bool {
        self.root.join(crate::library::STATE_DIR).is_dir() && crate::library::library_id(&self.root).is_ok_and(|id| id == self.id)
    }
}

// ---------- browsing an unplugged library ----------

/// A day of an offline library (like [`crate::browse::Day`], from the catalog).
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct OfflineDay {
    pub name: String,
    pub rel: String,
    /// Where it was (not reachable now).
    pub path: String,
    pub year: String,
    pub shots: usize,
    /// The cover's file (`rel`), for [`thumb_key`].
    pub cover: Option<String>,
}

/// A shot of an offline library: its files' records and the thumbnail cache key of the first.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct OfflineShot {
    pub id: String,
    pub files: Vec<String>,
    pub kind: String,
    pub taken: String,
    pub camera: Option<String>,
    pub lens: Option<String>,
    /// Where the thumbnail was (absolute path when last seen), with size and mtime: the thumbnail
    /// server finds its cached JPEG from these without touching the drive.
    pub thumb_path: String,
    #[specta(type = f64)]
    pub thumb_size: u64,
    #[specta(type = f64)]
    pub thumb_mtime: u64,
}

/// The day folder of a file: its folder, or the folder above a numbered segment (`01 Ceremony`).
fn day_of(rel: &str) -> &str {
    let dir = rel.rsplit_once('/').map_or("", |(d, _)| d);
    match dir.rsplit_once('/') {
        Some((parent, last)) if crate::segments::Segment::parse(last).is_some() => parent,
        _ => dir,
    }
}

/// The days of a catalogued library, newest first.
pub fn offline_days(c: &Catalog) -> Vec<OfflineDay> {
    let mut by: BTreeMap<&str, Vec<(String, Vec<&Record>)>> = BTreeMap::new();
    for (id, files) in c.shots() {
        let day = day_of(&files[0].rel);
        if day.is_empty() {
            continue;
        }
        by.entry(day).or_default().push((id, files));
    }
    let mut out: Vec<OfflineDay> = by
        .into_iter()
        .map(|(rel, shots)| {
            let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
            let year =
                rel.split('/').next().filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit())).unwrap_or("Other").to_string();
            let cover = shots.get(shots.len() / 2).map(|(_, f)| f[0].rel.clone());
            OfflineDay { name, rel: rel.to_string(), path: c.root.join(rel).display().to_string(), year, shots: shots.len(), cover }
        })
        .collect();
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

/// The shots of one day (`day_rel` from [`offline_days`]), in shot order.
pub fn offline_shots(c: &Catalog, day_rel: &str) -> Vec<OfflineShot> {
    let mut v: Vec<OfflineShot> = c
        .shots()
        .into_iter()
        .filter(|(_, f)| day_of(&f[0].rel) == day_rel)
        .map(|(id, files)| {
            // The thumbnail is made from the JPEG when there is one (as the online grid does).
            let t = files.iter().find(|r| r.kind == "jpeg").unwrap_or(&files[0]);
            OfflineShot {
                id,
                files: files.iter().map(|r| r.rel.clone()).collect(),
                kind: files[0].kind.clone(),
                taken: files[0].taken.clone(),
                camera: files.iter().find_map(|r| r.camera.clone()),
                lens: files.iter().find_map(|r| r.lens.clone()),
                thumb_path: c.root.join(&t.rel).display().to_string(),
                thumb_size: t.size,
                thumb_mtime: t.mtime,
            }
        })
        .collect();
    v.sort_by(|a, b| a.taken.cmp(&b.taken).then(a.id.cmp(&b.id)));
    v
}

/// Catalogued libraries that aren't plugged in now: (catalog, days).
pub fn offline_libraries_in(dir: &Path) -> Vec<Catalog> {
    Catalog::all_in(dir).into_iter().filter(|c| !c.online()).collect()
}

/// Records by rel, for quick lookups.
pub fn index(c: &Catalog) -> HashMap<&str, &Record> {
    c.files.iter().map(|(k, v)| (k.as_str(), v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("Photos");
        let cats = d.path().join("catalogs");
        std::fs::create_dir_all(root.join(".shotseer")).unwrap();
        for f in [
            "2026/2026-11-08 Fiesta/DSC00001.ARW",
            "2026/2026-11-08 Fiesta/DSC00001.JPG",
            "2026/2026-11-08 Fiesta/01 Ceremony/DSC00002.JPG",
            "2026/2026-11-09/C0001.MP4",
        ] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, f.as_bytes()).unwrap();
        }
        (d, root, cats)
    }

    #[test]
    fn refresh_records_every_file_and_keeps_unchanged_ones() {
        let (_d, root, cats) = lib();
        let c = Catalog::refresh_in(&cats, &root).unwrap();
        assert_eq!(c.files.len(), 4);
        assert_eq!(c.files["2026/2026-11-08 Fiesta/DSC00001.ARW"].kind, "raw");
        assert_eq!(c.shots().len(), 3); // ARW + JPG are one shot
        // A record is reused while its file is unchanged (marked here to tell), re-read when it changes.
        let mut c2 = c.clone();
        c2.files.get_mut("2026/2026-11-09/C0001.MP4").unwrap().camera = Some("kept".into());
        c2.files.get_mut("2026/2026-11-08 Fiesta/DSC00001.JPG").unwrap().camera = Some("stale".into());
        c2.save_in(&cats).unwrap();
        std::fs::write(root.join("2026/2026-11-08 Fiesta/DSC00001.JPG"), b"changed and longer").unwrap();
        let c3 = Catalog::refresh_in(&cats, &root).unwrap();
        assert_eq!(c3.files["2026/2026-11-09/C0001.MP4"].camera.as_deref(), Some("kept"));
        assert_eq!(c3.files["2026/2026-11-08 Fiesta/DSC00001.JPG"].camera, None);
        // Deleted files leave the catalog.
        std::fs::remove_file(root.join("2026/2026-11-09/C0001.MP4")).unwrap();
        assert_eq!(Catalog::refresh_in(&cats, &root).unwrap().files.len(), 3);
    }

    #[test]
    fn an_unplugged_library_is_browsed_from_its_catalog() {
        let (d, root, cats) = lib();
        Catalog::refresh_in(&cats, &root).unwrap();
        assert!(offline_libraries_in(&cats).is_empty(), "plugged in: not offline");
        // Unplug: the folder goes away (a drive's mount point disappears).
        std::fs::rename(&root, d.path().join("elsewhere")).unwrap();
        assert!(Catalog::refresh_in(&cats, &root).is_err(), "never refreshed while away");
        let off = offline_libraries_in(&cats);
        assert_eq!(off.len(), 1);
        let days = offline_days(&off[0]);
        assert_eq!(days.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["2026-11-09", "2026-11-08 Fiesta"]);
        assert_eq!(days[1].shots, 2, "a segment's shots belong to its day");
        let shots = offline_shots(&off[0], "2026/2026-11-08 Fiesta");
        assert_eq!(shots.len(), 2);
        let raw = shots.iter().find(|s| s.files.len() == 2).unwrap();
        assert_eq!(raw.kind, "raw");
        assert!(raw.thumb_path.ends_with("DSC00001.JPG"), "thumbnail from the JPEG");
        assert_eq!(raw.thumb_size, "2026/2026-11-08 Fiesta/DSC00001.JPG".len() as u64);
    }

    #[test]
    fn a_different_library_at_the_same_place_is_not_this_one() {
        let (_d, root, cats) = lib();
        Catalog::refresh_in(&cats, &root).unwrap();
        // Another drive mounted at the same path.
        std::fs::write(root.join(".shotseer/library-id"), "another-library").unwrap();
        assert_eq!(offline_libraries_in(&cats).len(), 1);
    }
}
