//! What takes space (J9-13): each library's photos, clips and other files with the drive's free
//! space, and Siftshot's own caches and downloads. Caches are rebuilt on demand (ADR 0001), so
//! they can be cleared; libraries and components are only reported here.

use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct LibraryUse {
    pub path: String,
    pub photos: u64,
    pub clips: u64,
    /// Everything else in the folder (exports kept inside it, documents…).
    pub other: u64,
    /// Siftshot's records inside it (`.siftshot`: flags, edits, the AI index); never cleared here.
    pub records: u64,
    /// Free space on the library's drive.
    pub free: Option<u64>,
    /// The folder isn't there (drive unplugged).
    pub missing: bool,
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
pub struct CacheUse {
    pub id: String,
    pub name: String,
    pub path: String,
    pub bytes: u64,
    /// Rebuilt on demand, so [`clear`] may remove it.
    pub clearable: bool,
}

/// Bytes used by a library folder, by kind. Walks the folder (reads only).
pub fn library_use(root: &Path) -> LibraryUse {
    let mut u = LibraryUse { path: root.display().to_string(), free: crate::plan::free_space(root), ..Default::default() };
    if !root.is_dir() {
        u.missing = true;
        return u;
    }
    let state = root.join(crate::library::STATE_DIR);
    for e in walkdir::WalkDir::new(root).into_iter().flatten().filter(|e| e.file_type().is_file()) {
        let n = e.metadata().map(|m| m.len()).unwrap_or(0);
        if e.path().starts_with(&state) {
            u.records += n;
            continue;
        }
        match crate::media::classify(e.path()) {
            Some(crate::media::Kind::Raw | crate::media::Kind::Jpeg | crate::media::Kind::Xmp) => u.photos += n,
            Some(crate::media::Kind::Video | crate::media::Kind::Sidecar) => u.clips += n,
            _ => u.other += n,
        }
    }
    u
}

fn dir_bytes(p: &Path) -> u64 {
    if p.is_file() {
        return std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    }
    walkdir::WalkDir::new(p)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// Siftshot's caches and downloads under `cache` (the OS cache folder) and `data` (local app data).
pub fn caches_in(cache: &Path, data: &Path) -> Vec<CacheUse> {
    let c = |id: &str, name: &str, path: PathBuf, clearable: bool| CacheUse {
        id: id.into(),
        name: name.into(),
        bytes: dir_bytes(&path),
        path: path.display().to_string(),
        clearable,
    };
    vec![
        c("thumbs", "Thumbnails", cache.join("siftshot").join("thumbs"), true),
        c("storyboards", "Clip storyboards", cache.join("siftshot").join("storyboards"), true),
        c("cull", "Culling analysis", cache.join("siftshot").join("cull-v5.json"), true),
        c("rawdev", "Raw develop colour matches", cache.join("siftshot").join("rawdev"), true),
        c("heads", "Faces found for keep-outs", cache.join("siftshot").join("heads"), true),
        c("matte", "Person outlines for the subject lift", cache.join("siftshot").join("matte"), true),
        c("components", "Components (ffmpeg, AI runtime and models)", data.join("siftshot").join("components"), false),
        c("models", "Exported AI models", data.join("siftshot").join("models"), false),
    ]
}

/// Siftshot's caches and downloads on this computer.
pub fn caches() -> Vec<CacheUse> {
    let cache = dirs::cache_dir().unwrap_or_else(std::env::temp_dir);
    let data = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    caches_in(&cache, &data)
}

/// Remove one clearable cache (it's rebuilt as it's needed). Returns the bytes freed.
pub fn clear_in(list: &[CacheUse], id: &str) -> Result<u64> {
    let Some(c) = list.iter().find(|c| c.id == id) else { bail!("no cache called {id}") };
    if !c.clearable {
        bail!("{} isn't a cache", c.name);
    }
    let p = Path::new(&c.path);
    if p.is_dir() {
        std::fs::remove_dir_all(p)?;
    } else if p.is_file() {
        std::fs::remove_file(p)?;
    }
    Ok(c.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_by_kind_and_clears_only_caches() {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        let day = lib.join("2026/2026-11-21");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::write(day.join("A.ARW"), vec![0u8; 100]).unwrap();
        std::fs::write(day.join("A.xmp"), vec![0u8; 5]).unwrap();
        std::fs::write(day.join("C0001.MP4"), vec![0u8; 1000]).unwrap();
        std::fs::write(day.join("notes.txt"), vec![0u8; 7]).unwrap();
        std::fs::write(lib.join(".siftshot/flags.json"), vec![0u8; 3]).unwrap();
        let u = library_use(&lib);
        assert_eq!((u.photos, u.clips, u.other, u.records, u.missing), (105, 1000, 7, 3, false));
        assert!(library_use(&t.path().join("Unplugged")).missing);

        let (cache, data) = (t.path().join("cache"), t.path().join("data"));
        std::fs::create_dir_all(cache.join("siftshot/thumbs/ab")).unwrap();
        std::fs::write(cache.join("siftshot/thumbs/ab/x.jpg"), vec![0u8; 50]).unwrap();
        std::fs::create_dir_all(data.join("siftshot/components/ffmpeg")).unwrap();
        std::fs::write(data.join("siftshot/components/ffmpeg/ffmpeg"), vec![0u8; 70]).unwrap();
        let list = caches_in(&cache, &data);
        let get = |id: &str| list.iter().find(|c| c.id == id).unwrap().bytes;
        assert_eq!((get("thumbs"), get("components")), (50, 70));
        assert_eq!(clear_in(&list, "thumbs").unwrap(), 50);
        assert!(!cache.join("siftshot/thumbs").exists());
        assert!(clear_in(&list, "components").is_err(), "downloads aren't caches");
        assert!(data.join("siftshot/components/ffmpeg/ffmpeg").exists());
    }
}
