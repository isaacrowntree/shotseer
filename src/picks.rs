//! Your exports are your picks. Every export keeps the camera's file name
//! (DSC09309.jpg, DSC09309-Edit.jpg, DSC09309-Enhanced-NR.dng) and the shot
//! time in EXIF, so each one can be traced back to its original. That gives
//! ground truth for culling ("which frame of this burst did I choose?") and
//! the training labels for a personal taste model.

use crate::media::{Kind, classify, read_meta};
use chrono::NaiveDateTime;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// "DSC09309-Enhanced-NR-Edit" → "dsc09309"; "_DSC9685-Pano" → "_dsc9685"; "DSC00012_1" → "dsc00012_1".
pub fn camera_stem(name: &str) -> String {
    let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let cut = stem.find(['-', ' ', '(']).unwrap_or(stem.len());
    stem[..cut].to_lowercase()
}

#[derive(Debug, Clone, Serialize)]
pub struct Original {
    pub path: PathBuf,
    pub taken: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pick {
    pub export: PathBuf,
    pub original: Option<PathBuf>,
    pub taken: Option<NaiveDateTime>,
    /// The export's folder relative to the exports root (its shoot).
    pub shoot: String,
}

/// Index a library's originals by (camera stem, shot second).
pub fn index_originals(library: &Path) -> HashMap<(String, NaiveDateTime), Vec<PathBuf>> {
    let files: Vec<PathBuf> = WalkDir::new(library)
        .into_iter()
        .filter_entry(|e| e.file_name() != crate::library::STATE_DIR)
        .flatten()
        .filter(|e| e.file_type().is_file() && matches!(classify(e.path()), Some(Kind::Raw | Kind::Jpeg)))
        .map(|e| e.into_path())
        .collect();
    let rows: Vec<_> = files
        .par_iter()
        .filter_map(|p| {
            let t = read_meta(p)?.taken?;
            Some(((camera_stem(&p.file_name()?.to_string_lossy()), t), p.clone()))
        })
        .collect();
    let mut idx: HashMap<(String, NaiveDateTime), Vec<PathBuf>> = HashMap::new();
    for (k, p) in rows {
        idx.entry(k).or_default().push(p);
    }
    idx
}

/// Match every export under `exports` to its original in the index.
pub fn match_exports(exports: &Path, idx: &HashMap<(String, NaiveDateTime), Vec<PathBuf>>) -> Vec<Pick> {
    let files: Vec<PathBuf> = WalkDir::new(exports)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && classify(e.path()).is_some_and(|k| !k.is_video() && k != Kind::Xmp))
        .map(|e| e.into_path())
        .collect();
    files
        .par_iter()
        .map(|p| {
            let taken = read_meta(p).and_then(|m| m.taken);
            let stem = camera_stem(&p.file_name().unwrap_or_default().to_string_lossy());
            let original = taken.and_then(|t| idx.get(&(stem, t))).and_then(|v| {
                // Prefer the RAW when a RAW + JPEG pair matched.
                v.iter().find(|o| classify(o) == Some(Kind::Raw)).or(v.first()).cloned()
            });
            let shoot = p
                .parent()
                .and_then(|d| d.strip_prefix(exports).ok())
                .map(|d| d.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            Pick { export: p.clone(), original, taken, shoot }
        })
        .collect()
}
