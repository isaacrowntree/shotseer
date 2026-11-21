//! The destination library: what is already there, by content.
//!
//! State lives *inside* the library in `.siftshot/` so it travels with the
//! drive (Windows, macOS and Linux all see the same ledger):
//!
//! * `imported.tsv` — ledger of every file ever imported (name|size|time key).
//!   Deleting a reject from the library does not bring it back on re-import.
//! * `hashes.tsv`   — cache of content hashes of library files (relpath, size, mtime, blake3).
//!
//! Dedupe is content-based, so it still works after you move or rename
//! folders, and for files copied in by hand before this tool existed.

use crate::media::classify;
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

pub const STATE_DIR: &str = ".siftshot";

/// A random id for this library's storage (in `.siftshot/library-id`), so two machines can tell
/// whether they're looking at the same drive or synced folder.
pub fn library_id(root: &Path) -> Result<String> {
    let p = root.join(STATE_DIR).join("library-id");
    if let Ok(s) = std::fs::read_to_string(&p) {
        let s = s.trim().to_string();
        if !s.is_empty() {
            return Ok(s);
        }
    }
    std::fs::create_dir_all(p.parent().unwrap_or(root))?;
    let id = uuid::Uuid::new_v4().to_string();
    std::fs::write(&p, &id)?;
    Ok(id)
}

/// Folders siftshot never walks into: its own state, Windows system folders, and macOS app
/// libraries (Apple Photos, Photo Booth, Aperture, Lightroom previews). Reading inside a
/// `.photoslibrary` makes macOS ask for Photos access, which siftshot doesn't need.
pub fn skip_dir(e: &walkdir::DirEntry) -> bool {
    if !e.file_type().is_dir() {
        return false;
    }
    let n = e.file_name().to_string_lossy();
    let l = n.to_ascii_lowercase();
    n == STATE_DIR
        || n == "$RECYCLE.BIN"
        || n == "System Volume Information"
        || n == "Photo Booth Library"
        || [".photoslibrary", ".photolibrary", ".migratedphotolibrary", ".aplibrary", ".lrdata", ".lrlibrary"]
            .iter()
            .any(|x| l.ends_with(x))
}

pub struct Library {
    pub root: PathBuf,
    /// size → library files of that size (only these can be duplicates).
    by_size: HashMap<u64, Vec<PathBuf>>,
    /// (relpath, size, mtime_secs) → hash
    hash_cache: HashMap<(String, u64, i64), String>,
    hash_cache_dirty: bool,
    /// Import ledger: key → where the file went (relative to the library).
    ledger: HashMap<String, String>,
    /// Every existing file path (lowercased) for collision checks.
    existing: HashSet<String>,
}

fn mtime_secs(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn hash_file(p: &Path) -> Result<String> {
    let mut h = blake3::Hasher::new();
    let mut f = File::open(p)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().to_hex().to_string())
}

pub fn key_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

impl Library {
    /// Index a library. Folders listed in `exclude` (e.g. a folder being
    /// reorganised into the library) are not counted as "already there".
    pub fn open(root: &Path, exclude: &[PathBuf]) -> Result<Library> {
        let state = root.join(STATE_DIR);
        let excl: Vec<PathBuf> = exclude.iter().map(|p| p.canonicalize().unwrap_or(p.clone())).collect();
        let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        let mut existing = HashSet::new();
        let walker = WalkDir::new(root).into_iter().filter_entry(|e| {
            if skip_dir(e) {
                return false;
            }
            let p = e.path();
            !excl.iter().any(|x| p.canonicalize().map(|c| c.starts_with(x)).unwrap_or(false))
        });
        for e in walker.flatten() {
            if !e.file_type().is_file() {
                continue;
            }
            existing.insert(key_path(e.path()));
            if classify(e.path()).is_some()
                && let Ok(md) = e.metadata()
            {
                by_size.entry(md.len()).or_default().push(e.path().to_path_buf());
            }
        }
        let mut hash_cache = HashMap::new();
        if let Ok(f) = File::open(state.join("hashes.tsv")) {
            for line in BufReader::new(f).lines().map_while(Result::ok) {
                let c: Vec<&str> = line.split('\t').collect();
                if let [rel, size, mt, h] = c[..]
                    && let (Ok(s), Ok(m)) = (size.parse(), mt.parse())
                {
                    hash_cache.insert((rel.to_string(), s, m), h.to_string());
                }
            }
        }
        let mut ledger = HashMap::new();
        if let Ok(f) = File::open(state.join("imported.tsv")) {
            for line in BufReader::new(f).lines().map_while(Result::ok) {
                let mut cols = line.split('\t');
                if let Some(k) = cols.next() {
                    ledger.insert(k.to_string(), cols.next().unwrap_or("").to_string());
                }
            }
        }
        Ok(Library { root: root.to_path_buf(), by_size, hash_cache, hash_cache_dirty: false, ledger, existing })
    }

    pub fn file_count(&self) -> usize {
        self.by_size.values().map(Vec::len).sum()
    }

    pub fn in_ledger(&self, key: &str) -> bool {
        self.ledger.contains_key(key)
    }

    /// Where an imported file went (absolute), if the ledger knows.
    pub fn ledger_path(&self, key: &str) -> Option<PathBuf> {
        self.ledger.get(key).filter(|r| !r.is_empty()).map(|r| self.root.join(r))
    }

    pub fn exists(&self, p: &Path) -> bool {
        self.existing.contains(&key_path(p))
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }

    /// Cached content hash of a library file.
    pub fn library_hash(&mut self, p: &Path) -> Result<String> {
        let size = std::fs::metadata(p)?.len();
        let k = (self.rel(p), size, mtime_secs(p));
        if let Some(h) = self.hash_cache.get(&k) {
            return Ok(h.clone());
        }
        let h = hash_file(p)?;
        self.hash_cache.insert(k, h.clone());
        self.hash_cache_dirty = true;
        Ok(h)
    }

    /// Is a file with identical content already in the library? Returns its path.
    /// Only hashes when a same-size file exists, so the common case costs nothing.
    pub fn find_duplicate(&mut self, src: &Path, size: u64) -> Result<Option<PathBuf>> {
        let Some(cands) = self.by_size.get(&size).cloned() else { return Ok(None) };
        let src_hash = hash_file(src)?;
        for c in cands {
            if self.library_hash(&c)? == src_hash {
                return Ok(Some(c));
            }
        }
        Ok(None)
    }

    /// A library file with exactly this content (BLAKE3 hex + size), if there is one.
    pub fn find_by_hash(&mut self, hash: &str, size: u64) -> Result<Option<PathBuf>> {
        let Some(cands) = self.by_size.get(&size).cloned() else { return Ok(None) };
        for c in cands {
            if c.is_file() && self.library_hash(&c)? == hash {
                return Ok(Some(c));
            }
        }
        Ok(None)
    }

    /// Note a file's hash we already know (it was just verified), so it's never re-read for it.
    pub fn remember_hash(&mut self, p: &Path, hash: &str) -> Result<()> {
        let size = std::fs::metadata(p)?.len();
        self.hash_cache.insert((self.rel(p), size, mtime_secs(p)), hash.to_string());
        self.hash_cache_dirty = true;
        Ok(())
    }

    /// Record a file as imported (appends immediately, so an interrupted import resumes cleanly).
    pub fn record(&mut self, key: &str, dest: &Path, size: u64) -> Result<()> {
        let state = self.root.join(STATE_DIR);
        std::fs::create_dir_all(&state)?;
        let mut f = OpenOptions::new().create(true).append(true).open(state.join("imported.tsv"))?;
        writeln!(f, "{key}\t{}", self.rel(dest))?;
        self.ledger.insert(key.to_string(), self.rel(dest));
        self.existing.insert(key_path(dest));
        self.by_size.entry(size).or_default().push(dest.to_path_buf());
        Ok(())
    }

    /// Where a library file's thumbnail is kept (used for video clips, whose
    /// Sony card thumbnail is copied in at import time).
    pub fn thumb_path(root: &Path, file: &Path) -> PathBuf {
        let rel = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace(['/', '\\'], "__");
        root.join(STATE_DIR).join("thumbs").join(format!("{rel}.jpg"))
    }

    pub fn save_hash_cache(&mut self) -> Result<()> {
        if !self.hash_cache_dirty {
            return Ok(());
        }
        let state = self.root.join(STATE_DIR);
        std::fs::create_dir_all(&state)?;
        let tmp = state.join("hashes.tsv.tmp");
        let mut f = std::io::BufWriter::new(File::create(&tmp)?);
        for ((rel, s, m), h) in &self.hash_cache {
            writeln!(f, "{rel}\t{s}\t{m}\t{h}")?;
        }
        drop(f);
        std::fs::rename(tmp, state.join("hashes.tsv"))?;
        self.hash_cache_dirty = false;
        Ok(())
    }

    /// The folder for a given day: reuse an existing folder that starts with
    /// the date (so "2026-11-08 Fiesta del Sol" keeps receiving that day's shots).
    pub fn day_dir(&self, rel: &Path) -> PathBuf {
        let want = self.root.join(rel);
        if want.is_dir() {
            return want;
        }
        let (Some(parent), Some(name)) = (want.parent(), want.file_name()) else { return want };
        let name = name.to_string_lossy().to_string();
        if let Ok(rd) = std::fs::read_dir(parent) {
            let mut hits: Vec<PathBuf> = rd
                .flatten()
                .filter(|e| e.path().is_dir())
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.starts_with(&name) && n[name.len()..].chars().next().is_some_and(|c| " _-".contains(c))
                })
                .map(|e| e.path())
                .collect();
            hits.sort();
            if let Some(h) = hits.into_iter().next() {
                return h;
            }
        }
        want
    }
}

// ---------- your flags (pick / reject), stored with the library ----------

/// The library root that holds `file` (the nearest ancestor with a `.siftshot` folder).
pub fn root_of(file: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).find(|a| a.join(STATE_DIR).is_dir()).map(Path::to_path_buf)
}

/// relpath (forward slashes) → "pick" | "reject"
pub fn load_flags(root: &Path) -> HashMap<String, String> {
    std::fs::read(root.join(STATE_DIR).join("flags.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn set_flag(file: &Path, flag: Option<&str>) -> Result<()> {
    let root = root_of(file).ok_or_else(|| anyhow::anyhow!("{} is not in a siftshot library", file.display()))?;
    let rel = file.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
    let mut flags = load_flags(&root);
    match flag {
        Some(f) => flags.insert(rel, f.to_string()),
        None => flags.remove(&rel),
    };
    let p = root.join(STATE_DIR).join("flags.json");
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&flags)?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}
