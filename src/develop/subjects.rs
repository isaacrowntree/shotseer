//! Subjects marked by hand (stream AIEDIT): the owner pinpoints one to N subjects on a photo in the
//! loupe or Edit view, when the subject isn't obvious to a face detector. Kept per photo in
//! `.siftshot/subjects.json` (a registered store, ADR 0020), in the coordinates of the cropped output
//! at the time they were marked, with that geometry; read back through today's geometry, so they
//! survive crop and straighten changes. Marked subjects win over detected faces in `siftshot look`
//! and `suggest-edit --auto`.

use super::Geometry;
use crate::photo_state::{Moves, PhotoStore, Travels};
use crate::relpath::RelPath;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Subjects kept per photo.
pub const MAX_SUBJECTS: usize = 16;

/// One subject: its centre as fractions of the cropped output's width and height, its radius as a
/// share of the output's long edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Subject {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

impl Subject {
    fn sanitize(&self) -> Option<Subject> {
        [self.x, self.y, self.r].iter().all(|v| v.is_finite()).then(|| Subject {
            x: self.x.clamp(0.0, 1.0),
            y: self.y.clamp(0.0, 1.0),
            r: self.r.clamp(0.005, 1.0),
        })
    }
}

/// What the store holds for a photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marked {
    pub subjects: Vec<Subject>,
    /// The geometry the subjects' coordinates are in.
    pub geometry: Geometry,
    /// The upright photo's width / height (to map through a straighten).
    pub aspect: f32,
    pub at: i64,
}

type Map = BTreeMap<String, Marked>;

fn path(lib: &Path) -> PathBuf {
    lib.join(crate::library::STATE_DIR).join("subjects.json")
}

fn load(lib: &Path) -> Map {
    std::fs::read(path(lib)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(lib: &Path, m: &Map) -> Result<()> {
    crate::photo_state::save(&path(lib), &serde_json::to_vec_pretty(m)?)
}

/// The library and the shot's key (`edit_key`) of a photo.
pub(crate) fn key_of(file: &Path) -> Result<(PathBuf, String)> {
    let root = crate::library::root_of(file).context("not in a Siftshot library")?;
    let key = super::edit_key(file);
    let rel = RelPath::from_abs(&root, &key).context("not inside its library")?;
    Ok((root, rel.as_str().to_string()))
}

/// Subjects in `from`'s output → `to`'s output, for a photo of `aspect` (through the upright photo).
pub fn map(subjects: &[Subject], from: &Geometry, to: &Geometry, aspect: f32) -> Vec<Subject> {
    if from.same(to) {
        return subjects.to_vec();
    }
    let (k_from, l_from) = from.scale(aspect);
    let (k_to, l_to) = to.scale(aspect);
    subjects
        .iter()
        .map(|s| {
            let (sx, sy) = from.to_source(aspect, s.x, s.y);
            let (x, y) = to.from_source(aspect, sx, sy);
            // Radius: output px → photo px (÷ k) → the new output (× k), as shares of each long edge.
            Subject { x, y, r: s.r * l_from / k_from * k_to / l_to }
        })
        .collect()
}

/// The photo's upright aspect (width / height), None when it can't be read.
pub fn aspect_of(file: &Path) -> Option<f32> {
    super::export::source_size(file).map(|(w, h)| w as f32 / h.max(1) as f32)
}

/// The subjects marked on a photo, in the coordinates of its cropped output now (its effective
/// edit's geometry). Empty when none are marked.
pub fn get(file: &Path) -> Vec<Subject> {
    let Ok((root, rel)) = key_of(file) else { return vec![] };
    let Some(m) = load(&root).remove(&rel) else { return vec![] };
    map(&m.subjects, &m.geometry, &super::effective_edit(file).geometry_of(), m.aspect)
}

/// Mark a photo's subjects (in its cropped output now); an empty list clears them. Returns them as
/// kept (in range, at most [`MAX_SUBJECTS`]).
pub fn set(file: &Path, subjects: &[Subject], aspect: Option<f32>) -> Result<Vec<Subject>> {
    let (root, rel) = key_of(file)?;
    let kept: Vec<Subject> = subjects.iter().filter_map(Subject::sanitize).take(MAX_SUBJECTS).collect();
    let mut m = load(&root);
    if kept.is_empty() {
        if m.remove(&rel).is_none() {
            return Ok(kept);
        }
    } else {
        let aspect = aspect.filter(|a| a.is_finite() && *a > 0.0).or_else(|| aspect_of(file)).unwrap_or(1.5);
        let geometry = super::effective_edit(file).geometry_of();
        m.insert(rel, Marked { subjects: kept.clone(), geometry, aspect, at: chrono::Utc::now().timestamp() });
    }
    save(&root, &m)?;
    Ok(kept)
}

/// `subjects.json` in the registry (ADR 0020): the owner's own marks, so they travel.
pub struct Subjects;

impl PhotoStore for Subjects {
    fn name(&self) -> &'static str {
        "subjects"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["subjects.json"]
    }
    fn user_state(&self) -> bool {
        true
    }
    fn travels(&self) -> Travels {
        Travels::Always
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        load(lib).keys().filter_map(|k| RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let m = load(lib);
        let mut changed = false;
        let out: Map = m
            .into_iter()
            .map(|(k, v)| match moves.map_str(&k) {
                Some(n) => {
                    changed = true;
                    (n, v)
                }
                None => (k, v),
            })
            .collect();
        if changed { save(lib, &out) } else { Ok(()) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        let mut m = load(lib);
        let n = m.len();
        for r in rels {
            m.remove(r.as_str());
        }
        if m.len() != n { save(lib, &m) } else { Ok(()) }
    }
    fn export(&self, lib: &Path, rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        let m = load(lib);
        let mut out = BTreeMap::new();
        for r in rels {
            if let Some(v) = m.get(r.as_str()) {
                out.insert(r.clone(), serde_json::to_value(v)?);
            }
        }
        Ok(out)
    }
    fn import(&self, lib: &Path, items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        let mut m = load(lib);
        let mut n = 0;
        for (rel, v) in items {
            if m.contains_key(rel.as_str()) {
                continue; // never replaces what this library has
            }
            let mk: Marked = serde_json::from_value(v.clone()).with_context(|| format!("{rel}: not subjects"))?;
            m.insert(rel.as_str().to_string(), mk);
            n += 1;
        }
        if n > 0 {
            save(lib, &m)?;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A subject marked under one crop is where it was in the photo under another crop and a
    /// straighten (round trip through the upright photo), and its size follows.
    #[test]
    fn subjects_map_through_crop_and_straighten() {
        let aspect = 1.5;
        let none = Geometry::default();
        let crop = Geometry { angle: 0.0, crop: Some([0.25, 0.25, 0.5, 0.5]) };
        // The centre of the whole frame is the centre of a centred half crop; a radius doubles.
        let s = [Subject { x: 0.5, y: 0.5, r: 0.1 }];
        let m = map(&s, &none, &crop, aspect);
        assert!((m[0].x - 0.5).abs() < 1e-5 && (m[0].y - 0.5).abs() < 1e-5 && (m[0].r - 0.2).abs() < 1e-5, "{m:?}");
        // A point at the frame's (0.3, 0.4) is at ((0.3 - 0.25) / 0.5, (0.4 - 0.25) / 0.5) in the crop.
        let m = map(&[Subject { x: 0.3, y: 0.4, r: 0.05 }], &none, &crop, aspect);
        assert!((m[0].x - 0.1).abs() < 1e-5 && (m[0].y - 0.3).abs() < 1e-5, "{m:?}");
        // Through a straighten and back.
        let tilt = Geometry { angle: 4.0, crop: Some([0.1, 0.2, 0.7, 0.6]) };
        let there = map(&[Subject { x: 0.4, y: 0.6, r: 0.07 }], &crop, &tilt, aspect);
        let back = map(&there, &tilt, &crop, aspect);
        assert!((back[0].x - 0.4).abs() < 1e-4 && (back[0].y - 0.6).abs() < 1e-4 && (back[0].r - 0.07).abs() < 1e-4, "{back:?}");
        let (sx, sy) = tilt.to_source(aspect, 0.3, 0.7);
        let (u, v) = tilt.from_source(aspect, sx, sy);
        assert!((u - 0.3).abs() < 1e-5 && (v - 0.7).abs() < 1e-5);
    }

    /// The store: set, read through a crop made since, follow a folder rename, travel, forget.
    #[test]
    fn subjects_are_kept_follow_moves_and_crops() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        let day = lib.join("2026/2026-11-30");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let img = image::RgbImage::from_pixel(600, 400, image::Rgb([90, 90, 90]));
        let jpg = day.join("IMG_0001.JPG");
        std::fs::write(&jpg, crate::preview::encode_jpeg(&img, 90).unwrap()).unwrap();
        let kept = set(&jpg, &[Subject { x: 0.5, y: 0.5, r: 0.1 }, Subject { x: 2.0, y: f32::NAN, r: 0.1 }], None).unwrap();
        assert_eq!(kept.len(), 1, "a damaged subject is dropped");
        assert_eq!(get(&jpg), kept);
        // The owner crops since: the subject stays on the same spot of the photo.
        crate::develop::save_edit(&jpg, &crate::develop::Edit { crop: Some([0.25, 0.25, 0.5, 0.5]), ..Default::default() }).unwrap();
        let now = get(&jpg);
        assert!((now[0].x - 0.5).abs() < 1e-4 && (now[0].r - 0.2).abs() < 1e-4, "{now:?}");
        // A folder rename carries them.
        let moves = Moves::folder(RelPath::parse("2026/2026-11-30").unwrap(), RelPath::parse("2026/2026-11-30 Gig").unwrap());
        Subjects.rekey(&lib, &moves).unwrap();
        assert_eq!(Subjects.keys(&lib).into_iter().map(String::from).collect::<Vec<_>>(), ["2026/2026-11-30 Gig/IMG_0001.JPG"]);
        // They travel to another library, never over what that one has.
        let other = t.path().join("Other");
        std::fs::create_dir_all(other.join(crate::library::STATE_DIR)).unwrap();
        let r = RelPath::parse("2026/2026-11-30 Gig/IMG_0001.JPG").unwrap();
        let out = Subjects.export(&lib, std::slice::from_ref(&r)).unwrap();
        assert_eq!(Subjects.import(&other, &out).unwrap(), 1);
        assert_eq!(Subjects.import(&other, &out).unwrap(), 0);
        Subjects.forget(&lib, &[r]).unwrap();
        assert!(Subjects.keys(&lib).is_empty());
        assert!(crate::photo_state::registry().iter().any(|s| s.name() == "subjects"));
    }
}
