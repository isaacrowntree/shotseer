//! Segments: optional numbered sub-folders of a day, so one day can hold several parts of a shoot
//! (or several shoots) without inventing more day folders:
//!
//! ```text
//! 2026/2026-11-26 Smith Wedding/
//!   DSC00001.ARW            ← shots from before any segment (a day without segments is just this)
//!   01 Ceremony/
//!   02/                     ← started without a name ("name it later")
//!   03 Reception - Town Hall/
//! ```
//!
//! A segment is found by its number, the way a day is found by its date: `02` renamed to
//! `02 Portraits` still receives segment 2's shots. The folder name is `NN[ name][ - place]`, the
//! same "Event - Place" shape as video day folders. Renaming a segment (or any library folder)
//! goes through [`rename_folder`], which carries siftshot's own state (flags, edits, AI index,
//! import ledger, hash cache, export record) and a Lightroom Classic catalog along with the files.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// One segment of a day: its number, and the optional name and place in its folder name.
/// Serialised with its [`Segment::folder_name`] (as `folder`), so the UI never rebuilds it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, into = "SegmentWire")]
pub struct Segment {
    pub number: u32,
    pub name: Option<String>,
    pub place: Option<String>,
}

/// How a [`Segment`] is sent: its fields plus its folder name.
#[derive(Serialize, specta::Type)]
#[serde(rename = "Segment")]
pub struct SegmentWire {
    pub number: u32,
    pub name: Option<String>,
    pub place: Option<String>,
    /// The folder name, as [`Segment::folder_name`] makes it.
    pub folder: String,
}

impl specta::Type for Segment {
    fn definition(types: &mut specta::Types) -> specta::datatype::DataType {
        SegmentWire::definition(types)
    }
}

impl From<Segment> for SegmentWire {
    fn from(s: Segment) -> Self {
        let folder = s.folder_name();
        SegmentWire { number: s.number, name: s.name, place: s.place, folder }
    }
}

impl Segment {
    /// `02`, `02 Portraits`, `02 Portraits - Botanic Garden`, or `02 Botanic Garden` (place only).
    pub fn folder_name(&self) -> String {
        let clean = |s: &Option<String>| s.as_deref().map(folder_safe).filter(|s| !s.is_empty());
        let mut n = format!("{:02}", self.number);
        match (clean(&self.name), clean(&self.place)) {
            (Some(a), Some(b)) => n.push_str(&format!(" {a} - {b}")),
            (Some(a), None) | (None, Some(a)) => n.push_str(&format!(" {a}")),
            (None, None) => {}
        }
        n
    }

    /// Read a segment back from its folder name (`None` if the folder isn't one). A name with
    /// " - " is split into name and place at the last one.
    pub fn parse(folder: &str) -> Option<Segment> {
        let digits: String = folder.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() < 2 || digits.len() > 3 {
            return None;
        }
        let rest = &folder[digits.len()..];
        if !(rest.is_empty() || rest.starts_with(' ')) {
            return None;
        }
        let rest = rest.trim();
        let (name, place) = match rest.rsplit_once(" - ") {
            Some((a, b)) => (Some(a.trim().to_string()), Some(b.trim().to_string())),
            None if rest.is_empty() => (None, None),
            None => (Some(rest.to_string()), None),
        };
        Some(Segment { number: digits.parse().ok()?, name, place })
    }
}

/// The segment folders of a day, in number order.
pub fn list(day: &Path) -> Vec<(Segment, PathBuf)> {
    let mut v: Vec<(Segment, PathBuf)> = std::fs::read_dir(day)
        .map(|r| {
            r.flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| Segment::parse(&e.file_name().to_string_lossy()).map(|s| (s, e.path())))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|(s, _)| s.number);
    v
}

/// Segment `n`'s folder in a day, if it exists (whatever it has been renamed to).
pub fn find(day: &Path, n: u32) -> Option<PathBuf> {
    list(day).into_iter().find(|(s, _)| s.number == n).map(|(_, p)| p)
}

/// Where segment `seg` of a day lives: its existing folder, or the one to create.
pub fn dir_for(day: &Path, seg: &Segment) -> PathBuf {
    find(day, seg.number).unwrap_or_else(|| day.join(seg.folder_name()))
}

/// The number the next new segment of a day gets.
pub fn next_number(day: &Path) -> u32 {
    list(day).last().map(|(s, _)| s.number + 1).unwrap_or(1)
}

/// Is this folder a segment of a day folder (a `NN…` folder inside a `YYYY-MM-DD…` folder)?
pub fn is_segment_dir(dir: &Path) -> bool {
    let day_like = |n: &str| {
        let b = n.as_bytes();
        b.len() >= 10 && b[4] == b'-' && b[7] == b'-' && b[..4].iter().chain(&b[5..7]).chain(&b[8..10]).all(u8::is_ascii_digit)
    };
    dir.file_name().is_some_and(|n| Segment::parse(&n.to_string_lossy()).is_some())
        && dir.parent().and_then(Path::file_name).is_some_and(|p| day_like(&p.to_string_lossy()))
}

/// Rename segment `n` of `day` to carry `name` and `place`. Returns the new folder.
pub fn rename(library: &Path, day: &Path, n: u32, name: Option<String>, place: Option<String>, catalog: Option<&Path>) -> Result<PathBuf> {
    let from = find(day, n).with_context(|| format!("segment {n:02} has no folder in {}", day.display()))?;
    let to = day.join(Segment { number: n, name, place }.folder_name());
    if to == from {
        return Ok(to);
    }
    rename_folder(library, &from, &to, catalog)?;
    Ok(to)
}

/// Rename a day folder (`2026-11-21 Beach`) to `<its date> <name>` (no name: just the date),
/// carrying everything through [`rename_folder`]. Returns the new folder.
pub fn rename_day(library: &Path, day: &Path, name: Option<&str>, catalog: Option<&Path>) -> Result<PathBuf> {
    let folder = day.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let b = folder.as_bytes();
    let dated = b.len() >= 10 && b[4] == b'-' && b[7] == b'-' && b[..4].iter().chain(&b[5..7]).chain(&b[8..10]).all(u8::is_ascii_digit);
    if !dated {
        bail!("{} isn't a day folder (its name doesn't start with a date)", day.display());
    }
    let name = name.map(folder_safe).filter(|n| !n.is_empty());
    let new = match name {
        Some(n) => format!("{} {n}", &folder[..10]),
        None => folder[..10].to_string(),
    };
    let to = day.with_file_name(new);
    if to == day {
        return Ok(to);
    }
    // Only the case changed: rename through a temporary name (case-insensitive drives see one folder).
    if to.to_string_lossy().to_lowercase() == day.to_string_lossy().to_lowercase() {
        let tmp = day.with_file_name(format!("{folder}.siftshot-rename"));
        rename_folder(library, day, &tmp, catalog)?;
        rename_folder(library, &tmp, &to, catalog)?;
        return Ok(to);
    }
    rename_folder(library, day, &to, catalog)?;
    Ok(to)
}

/// Rename a folder inside a library and carry everything that refers to its files along: flags,
/// edits, the AI index, the import ledger, the hash cache, thumbnails, the export record, and the
/// Lightroom Classic catalog (refused while Lightroom has it open; backed up first). XMP sidecars
/// move with their photos.
pub fn rename_folder(library: &Path, from: &Path, to: &Path, catalog: Option<&Path>) -> Result<()> {
    use crate::library::STATE_DIR;
    if to.exists() {
        bail!("{} already exists", to.display());
    }
    if !from.is_dir() {
        bail!("{} is not a folder", from.display());
    }
    let rel = |p: &Path| p.strip_prefix(library).map(|r| r.to_string_lossy().replace('\\', "/")).ok();
    let (Some(from_rel), Some(to_rel)) = (rel(from), rel(to)) else { bail!("both folders must be inside {}", library.display()) };
    let files: Vec<PathBuf> =
        walkdir::WalkDir::new(from).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();

    // Lightroom first: if it knows these photos, it must be closed, and gets a backup.
    let catalog = catalog.filter(|c| c.is_file());
    let mut lr = None;
    if let Some(c) = catalog {
        let cat = crate::lightroom::Catalog::open_read_only(c)?;
        if files.iter().any(|f| cat.contains(f)) {
            if crate::lightroom::lock_file(c).exists() {
                bail!("Lightroom has these photos in its catalog and is open. Quit Lightroom, then rename again.");
            }
            lr = Some((c.to_path_buf(), crate::lightroom::backup(c)?));
        }
    }

    std::fs::rename(from, to).with_context(|| format!("renaming {} to {}", from.display(), to.display()))?;
    let moves: Vec<(PathBuf, PathBuf)> = files.iter().map(|f| (f.clone(), to.join(f.strip_prefix(from).unwrap()))).collect();

    // siftshot's own state, keyed by path inside the library. The folder has already moved, so
    // each part is carried as far as it goes; a failure is reported, not left half-done silently.
    let state = library.join(STATE_DIR);
    let moved = |r: &str| -> Option<String> {
        (r == from_rel || r.starts_with(&format!("{from_rel}/"))).then(|| format!("{to_rel}{}", &r[from_rel.len()..]))
    };
    let mut errors: Vec<String> = vec![];
    errors.extend(crate::records::rekey(library, moved));
    for (name, col) in [("imported.tsv", 1usize), ("hashes.tsv", 0usize)] {
        let p = state.join(name);
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches(['\n', '\r']);
            let mut cols: Vec<String> = body.split('\t').map(str::to_string).collect();
            if let Some(m) = cols.get(col).and_then(|c| moved(c)) {
                cols[col] = m;
            }
            out.push_str(&cols.join("\t"));
            out.push_str(&line[body.len()..]);
        }
        if let Err(e) = write_atomic(&p, out.as_bytes()) {
            errors.push(format!("{}: {e}", p.display()));
        }
    }
    if let Ok(st) = crate::ml::Store::open(library)
        && let Err(e) = st.rename_prefix(&from_rel, &to_rel)
    {
        errors.push(format!("AI index: {e:#}"));
    }
    for (f, t) in &moves {
        let (a, b) = (crate::library::Library::thumb_path(library, f), crate::library::Library::thumb_path(library, t));
        if a.exists() {
            let _ = std::fs::rename(a, b);
        }
    }
    if let Err(e) = crate::picks::update_record(library, &moves) {
        errors.push(format!("export record: {e:#}"));
    }
    if let Some((c, backup)) = lr {
        let mut cat = crate::lightroom::Catalog::open_for_relink(&c)?;
        crate::lightroom::relink(&mut cat, &moves, &[library.to_path_buf()])
            .with_context(|| format!("relinking Lightroom (backup: {})", backup.display()))?;
    }
    if !errors.is_empty() {
        bail!("renamed, but some of siftshot's records didn't follow: {}", errors.join("; "));
    }
    Ok(())
}

fn write_atomic(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = p.with_extension("rename.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, p)
}

/// The characters a folder name can't have on Windows or macOS, removed.
pub fn folder_safe(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control())
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .to_string()
}

#[cfg(test)]
mod tests;
