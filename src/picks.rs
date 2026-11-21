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
        .filter_entry(|e| !crate::library::skip_dir(e))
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
        .filter_entry(|e| !crate::library::skip_dir(e))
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
            let shoot =
                p.parent().and_then(|d| d.strip_prefix(exports).ok()).map(|d| d.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            Pick { export: p.clone(), original, taken, shoot }
        })
        .collect()
}

// ---------- the export record: which export came from which original ----------

/// `<library>/.siftshot/exports.tsv`: export path, original (relative to the library), shoot folder, shot time.
pub fn record_path(library: &Path) -> PathBuf {
    library.join(crate::library::STATE_DIR).join("exports.tsv")
}

pub fn save_record(library: &Path, picks: &[Pick]) -> anyhow::Result<()> {
    use std::io::Write;
    let p = record_path(library);
    std::fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("tmp");
    let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    writeln!(f, "# export\toriginal (relative to the library)\tshoot\tshot time")?;
    for k in picks {
        let orig = k
            .original
            .as_ref()
            .and_then(|o| o.strip_prefix(library).ok())
            .map(|o| o.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let t = k.taken.map(|t| t.to_string()).unwrap_or_default();
        writeln!(f, "{}\t{}\t{}\t{}", k.export.display(), orig, k.shoot, t)?;
    }
    f.into_inner().map_err(|e| e.into_error())?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

/// Originals (relative paths) that have at least one export.
pub fn exported_originals(library: &Path) -> std::collections::HashSet<String> {
    std::fs::read_to_string(record_path(library))
        .map(|s| {
            s.lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| l.split('\t').nth(1))
                .filter(|o| !o.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Rewrite the record after files moved (exports and/or originals).
pub fn update_record(library: &Path, moves: &[(PathBuf, PathBuf)]) -> anyhow::Result<()> {
    let Ok(text) = std::fs::read_to_string(record_path(library)) else { return Ok(()) };
    let key = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    let map: HashMap<String, &PathBuf> = moves.iter().map(|(f, t)| (key(f), t)).collect();
    let rel = |p: &Path| p.strip_prefix(library).ok().map(|r| r.to_string_lossy().replace('\\', "/"));
    let mut out = String::new();
    for line in text.lines() {
        if line.starts_with('#') {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let mut cols: Vec<String> = line.split('\t').map(String::from).collect();
        if let Some(t) = cols.first().and_then(|e| map.get(&key(Path::new(e)))) {
            cols[0] = t.display().to_string();
        }
        if let Some(o) = cols.get(1).filter(|o| !o.is_empty()).cloned()
            && let Some(t) = map.get(&key(&library.join(&o))).and_then(|t| rel(t))
        {
            cols[1] = t;
        }
        out.push_str(&cols.join("\t"));
        out.push('\n');
    }
    std::fs::write(record_path(library), out)?;
    Ok(())
}

/// Add one export to the record (used when siftshot itself exports).
pub fn append_record(library: &Path, export: &Path, original: &Path, shoot: &str, taken: Option<NaiveDateTime>) -> anyhow::Result<()> {
    use std::io::Write;
    let p = record_path(library);
    let new = !p.exists();
    std::fs::create_dir_all(p.parent().unwrap())?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p)?;
    if new {
        writeln!(f, "# export\toriginal (relative to the library)\tshoot\tshot time")?;
    }
    let orig = original.strip_prefix(library).map(|o| o.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    writeln!(f, "{}\t{}\t{}\t{}", export.display(), orig, shoot, taken.map(|t| t.to_string()).unwrap_or_default())?;
    Ok(())
}
