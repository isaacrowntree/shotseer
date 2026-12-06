//! The same photo in several places (G-X3): exact copies by content (BLAKE3) across libraries,
//! drives, cards and folders, and near-duplicates inside a library (`ml::dupes`: look-alikes taken
//! close together). Shotseer only shows them and suggests which to keep; it never deletes one (a
//! removal is always the user's, through the Trash, `trash`).
//!
//! Files are grouped by size first, so only files that share a size are read and hashed.

use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One photo or clip found in two or more places.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
pub struct ExactGroup {
    #[specta(type = f64)]
    pub size: u64,
    /// Every copy (absolute paths), the suggested keeper first.
    pub files: Vec<String>,
    /// Why the first is the one to keep.
    pub keep: String,
}

/// Exact copies across `places` (libraries, card or folder roots; the first is the main library).
/// `cancel` stops between files (what was found so far is returned).
pub fn exact(places: &[PathBuf], cancel: &(dyn Fn() -> bool + Sync)) -> Result<Vec<ExactGroup>> {
    let mut by_size: HashMap<u64, Vec<(usize, PathBuf)>> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (i, root) in places.iter().enumerate() {
        for e in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_entry(|e| !(e.depth() > 0 && e.file_name().to_string_lossy().starts_with('.')) && !crate::library::skip_dir(e))
            .flatten()
        {
            if !e.file_type().is_file() {
                continue;
            }
            let p = e.into_path();
            if !matches!(
                crate::media::classify(&p),
                Some(crate::media::Kind::Raw | crate::media::Kind::Jpeg | crate::media::Kind::Video | crate::media::Kind::Rendered)
            ) {
                continue;
            }
            // A place inside another (a card folder under a library) lists a file once.
            let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if !seen.insert(canon) {
                continue;
            }
            if let Ok(md) = std::fs::metadata(&p)
                && md.len() > 0
            {
                by_size.entry(md.len()).or_default().push((i, p));
            }
        }
    }
    let candidates: Vec<(u64, Vec<(usize, PathBuf)>)> = by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    use rayon::prelude::*;
    let mut groups: Vec<ExactGroup> = candidates
        .into_par_iter()
        .flat_map_iter(|(size, files)| {
            let mut by_hash: HashMap<String, Vec<(usize, PathBuf)>> = HashMap::new();
            for (i, p) in files {
                if cancel() {
                    break;
                }
                if let Ok(h) = crate::library::hash_file(&p) {
                    by_hash.entry(h).or_default().push((i, p));
                }
            }
            by_hash
                .into_values()
                .filter(|v| v.len() > 1)
                .map(|mut v| {
                    // Keep: the copy in the earliest place (the main library first), then the shortest path.
                    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.as_os_str().len().cmp(&b.1.as_os_str().len())).then(a.1.cmp(&b.1)));
                    let keep = if v[0].0 == 0 { "in your library".to_string() } else { format!("in {}", places[v[0].0].display()) };
                    ExactGroup { size, files: v.into_iter().map(|(_, p)| p.display().to_string()).collect(), keep }
                })
                .collect::<Vec<_>>()
        })
        .collect();
    groups.sort_by(|a, b| b.size.cmp(&a.size).then(a.files.cmp(&b.files)));
    Ok(groups)
}

/// Where to look by default: the photo library, then every other catalogued library that's plugged
/// in, then the given extra places (cards, folders).
pub fn default_places(library: &Path, extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = vec![library.to_path_buf()];
    for c in crate::catalog::Catalog::all_in(&crate::catalog::default_dir()) {
        if c.online() && !v.contains(&c.root) {
            v.push(c.root);
        }
    }
    v.extend(extra.iter().filter(|p| p.is_dir()).cloned());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_copies_across_places_keep_the_librarys_and_never_touch_a_file() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path().join("Photos");
        let card = d.path().join("CARD/DCIM/100MSDCF");
        let old = d.path().join("Old drive");
        for dir in [&lib.join("2026/2026-11-08"), &card, &old] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let a = b"the same photo".repeat(100);
        std::fs::write(lib.join("2026/2026-11-08/DSC00001.JPG"), &a).unwrap();
        std::fs::write(card.join("DSC00001.JPG"), &a).unwrap();
        std::fs::write(old.join("renamed copy.jpg"), &a).unwrap();
        // Same size, other content: not a duplicate.
        let mut b = a.clone();
        b[0] ^= 1;
        std::fs::write(old.join("DSC00002.JPG"), &b).unwrap();
        // Not a photo.
        std::fs::write(old.join("notes.txt"), &a).unwrap();
        // Shotseer's own folder is never looked in.
        std::fs::create_dir_all(lib.join(".shotseer")).unwrap();
        std::fs::write(lib.join(".shotseer/x.jpg"), &a).unwrap();
        let places = vec![lib.clone(), d.path().join("CARD"), old.clone()];
        let g = exact(&places, &|| false).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].files.len(), 3);
        let first = g[0].files[0].replace('\\', "/");
        assert!(first.ends_with("2026-11-08/DSC00001.JPG"), "the library's copy first: {:?}", g[0].files);
        assert_eq!(g[0].keep, "in your library");
        // Overlapping places list a file once.
        let g2 = exact(&[lib.clone(), lib.join("2026"), old.clone()], &|| false).unwrap();
        assert_eq!(g2[0].files.len(), 2);
        for f in &g[0].files {
            assert!(Path::new(f).is_file(), "nothing removed");
        }
    }
}
