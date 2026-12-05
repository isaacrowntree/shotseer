//! The destination library: what is already there, by content.
//!
//! State lives *inside* the library in `.shotseer/` so it travels with the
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
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

pub const STATE_DIR: &str = ".shotseer";

/// A random id for this library's storage (in `.shotseer/library-id`), so two machines can tell
/// whether they're looking at the same drive or synced folder.
pub fn library_id(root: &Path) -> Result<String> {
    crate::old_name::ensure_library(root);
    let p = root.join(STATE_DIR).join("library-id");
    if let Ok(s) = std::fs::read_to_string(&p) {
        let s = s.trim().to_string();
        if !s.is_empty() {
            return Ok(s);
        }
    }
    std::fs::create_dir_all(p.parent().unwrap_or(root))?;
    let id = uuid::Uuid::new_v4().to_string();
    crate::photo_state::save(&p, id.as_bytes())?;
    Ok(id)
}

/// Folders shotseer never walks into: its own state, Windows system folders, macOS app
/// libraries (Apple Photos, Photo Booth, Aperture, Lightroom previews), and another shotseer
/// library nested inside the one being walked (a folder below the walk's root with its own
/// `.shotseer`, e.g. a travel machine's library inside the main one on a shared drive: its files
/// belong to that library, not this one). Reading inside a `.photoslibrary` makes macOS ask for
/// Photos access, which shotseer doesn't need.
pub fn skip_dir(e: &walkdir::DirEntry) -> bool {
    skip_app_dir(e) || is_nested_library(e)
}

/// A folder below the walk's root that is a shotseer library of its own.
pub fn is_nested_library(e: &walkdir::DirEntry) -> bool {
    e.depth() > 0 && e.file_type().is_dir() && (e.path().join(STATE_DIR).is_dir() || e.path().join(crate::old_name::STATE_DIR).is_dir())
}

/// [`skip_dir`] without the nested-library rule: state, system and app-library folders only.
pub fn skip_app_dir(e: &walkdir::DirEntry) -> bool {
    if !e.file_type().is_dir() {
        return false;
    }
    let n = e.file_name().to_string_lossy();
    let l = n.to_ascii_lowercase();
    n == STATE_DIR
        || n == crate::old_name::STATE_DIR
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
        crate::old_name::ensure_library(root);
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
        let ledger = std::fs::read(state.join("imported.tsv")).map(|b| parse_ledger(&b)).unwrap_or_default();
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
    ///
    /// One bad file never fails it: a source that can't be read isn't a known duplicate (its copy
    /// reports its own error), and a library file that can't be read (gone, locked, damaged) is
    /// just not a match.
    pub fn find_duplicate(&mut self, src: &Path, size: u64) -> Result<Option<PathBuf>> {
        if !self.by_size.contains_key(&size) {
            return Ok(None);
        }
        let Ok(src_hash) = hash_file(src) else { return Ok(None) };
        self.find_by_hash(&src_hash, size)
    }

    /// A library file with exactly this content (BLAKE3 hex + size), if there is one.
    /// Library files that can't be read are skipped.
    pub fn find_by_hash(&mut self, hash: &str, size: u64) -> Result<Option<PathBuf>> {
        let Some(cands) = self.by_size.get(&size).cloned() else { return Ok(None) };
        for c in cands {
            if c.is_file() && self.library_hash(&c).is_ok_and(|h| h == hash) {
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
    /// The line goes down in one write and is synced, so a crash can at worst leave one torn last
    /// line, which [`Library::open`] ignores and the next record cuts off before appending.
    pub fn record(&mut self, key: &str, dest: &Path, size: u64) -> Result<()> {
        let state = self.root.join(STATE_DIR);
        std::fs::create_dir_all(&state)?;
        // Read + write (not append): Windows only lets a handle with write access truncate.
        let mut f = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(state.join("imported.tsv"))?;
        let mut len = f.metadata()?.len();
        if len > 0 {
            // A torn last line (a crash mid-write): cut it off, back to the last complete line.
            let tail = len.min(64 * 1024);
            let mut buf = vec![0u8; tail as usize];
            f.seek(SeekFrom::Start(len - tail))?;
            f.read_exact(&mut buf)?;
            if buf.last() != Some(&b'\n') {
                match buf.iter().rposition(|&b| b == b'\n') {
                    Some(i) => len = len - tail + i as u64 + 1,
                    None if tail == len => len = 0,
                    None => {
                        // a 64 KB "line": not ours to cut, just end it
                        f.seek(SeekFrom::Start(len))?;
                        f.write_all(b"\n")?;
                        len += 1;
                    }
                }
                f.set_len(len)?;
            }
        }
        f.seek(SeekFrom::Start(len))?;
        f.write_all(format!("{key}\t{}\n", self.rel(dest)).as_bytes())?;
        f.sync_data()?;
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
        let mut out = String::new();
        for ((rel, s, m), h) in &self.hash_cache {
            out.push_str(&format!("{rel}\t{s}\t{m}\t{h}\n"));
        }
        crate::photo_state::save(&state.join("hashes.tsv"), out.as_bytes())?;
        self.hash_cache_dirty = false;
        Ok(())
    }

    /// The folder for a given day: reuse an existing folder that starts with
    /// the date (so "2026-11-08 Fiesta del Sol" keeps receiving that day's shots).
    pub fn day_dir(&self, rel: &Path) -> PathBuf {
        day_dir_in(&self.root, rel)
    }
}

/// [`Library::day_dir`] without opening the library: reuse an existing folder that starts with the
/// date, else the plain one.
pub fn day_dir_in(root: &Path, rel: &Path) -> PathBuf {
    {
        let want = root.join(rel);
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

/// The import ledger's lines (key → where it went). A last line without its newline is a write a
/// crash cut short: it's ignored (that file is simply imported again, which dedupe makes harmless).
fn parse_ledger(b: &[u8]) -> HashMap<String, String> {
    let text = String::from_utf8_lossy(b);
    let complete = text.rfind('\n').map(|i| &text[..i]).unwrap_or("");
    let mut ledger = HashMap::new();
    for line in complete.lines() {
        let mut cols = line.split('\t');
        if let Some(k) = cols.next().filter(|k| !k.is_empty()) {
            ledger.insert(k.to_string(), cols.next().unwrap_or("").to_string());
        }
    }
    ledger
}

/// Take these keys out of a library's import ledger (an undone merge moved those files back out),
/// so organising or importing them again isn't skipped as "already imported". Atomic: the ledger
/// is rewritten beside itself, synced, then renamed over the old one. Returns how many went.
pub fn forget(root: &Path, keys: &HashSet<String>) -> Result<usize> {
    let p = root.join(STATE_DIR).join("imported.tsv");
    let Ok(b) = std::fs::read(&p) else { return Ok(0) };
    let text = String::from_utf8_lossy(&b);
    let mut out = String::with_capacity(text.len());
    let mut dropped = 0;
    for line in text.split_inclusive('\n') {
        if !line.ends_with('\n') {
            continue; // a torn last line (see parse_ledger)
        }
        if keys.contains(line.trim_end_matches(['\n', '\r']).split('\t').next().unwrap_or("")) {
            dropped += 1;
        } else {
            out.push_str(line);
        }
    }
    if dropped == 0 {
        return Ok(0);
    }
    crate::photo_state::save(&p, out.as_bytes())?;
    Ok(dropped)
}

// ---------- your flags, stars and colour labels, stored with the library ----------

/// The per-photo files in `.shotseer`, each a JSON object keyed by library-relative path (forward
/// slashes): flags ("pick" | "reject"), ratings (1–5 stars; no entry = none) and colour labels
/// (Lightroom's label names), keywords (hierarchical, `Places|Sydney`) and IPTC fields ([`Iptc`]). Folder renames, tidy and sync carry every one of them
/// (through [`crate::records`], which adds the edit and each change's time).
pub const PER_PHOTO: [&str; 5] = ["flags.json", "ratings.json", "labels.json", "keywords.json", "iptc.json"];

/// Lightroom's colour labels (its default label set), as written to `xmp:Label`.
pub const LABELS: [&str; 5] = ["Red", "Yellow", "Green", "Blue", "Purple"];

/// The library root that holds `file` (the nearest ancestor with a `.shotseer` folder).
pub fn root_of(file: &Path) -> Option<PathBuf> {
    let root = file.ancestors().skip(1).find(|a| a.join(STATE_DIR).is_dir() || a.join(crate::old_name::STATE_DIR).is_dir())?;
    crate::old_name::ensure_library(root);
    root.join(STATE_DIR).is_dir().then(|| root.to_path_buf())
}

fn load_map<T: serde::de::DeserializeOwned>(root: &Path, name: &str) -> HashMap<String, T> {
    std::fs::read(root.join(STATE_DIR).join(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// relpath (forward slashes) → "pick" | "reject"
pub fn load_flags(root: &Path) -> HashMap<String, String> {
    load_map(root, "flags.json")
}

/// relpath → stars (1–5)
pub fn load_ratings(root: &Path) -> HashMap<String, u8> {
    let mut m: HashMap<String, u8> = load_map(root, "ratings.json");
    m.retain(|_, v| (1..=5).contains(v));
    m
}

/// relpath → colour label (one of [`LABELS`])
pub fn load_labels(root: &Path) -> HashMap<String, String> {
    load_map(root, "labels.json")
}

/// relpath → keywords (hierarchical, `Places|Sydney`)
pub fn load_keywords(root: &Path) -> HashMap<String, Vec<String>> {
    load_map(root, "keywords.json")
}

/// relpath → IPTC fields
pub fn load_iptc(root: &Path) -> HashMap<String, Iptc> {
    load_map(root, "iptc.json")
}

/// A photo's IPTC fields as Lightroom shows them (Metadata panel, IPTC); empty ones aren't set.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(default)]
pub struct Iptc {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub creator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    /// Sublocation ("Bondi Beach").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// ISO 3166 country code ("AU"; IPTC Country Code).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
}

impl Iptc {
    pub fn is_empty(&self) -> bool {
        *self == Iptc::default()
    }
}

/// Set (or with `None` remove) one photo's entry in a per-photo file.
fn set_entry<T: serde::Serialize + serde::de::DeserializeOwned>(file: &Path, name: &str, value: Option<T>) -> Result<()> {
    let root = root_of(file).ok_or_else(|| anyhow::anyhow!("{} is not in a shotseer library", file.display()))?;
    let rel = file.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
    let mut map: HashMap<String, T> = load_map(&root, name);
    match value {
        Some(v) => map.insert(rel.clone(), v),
        None => map.remove(&rel),
    };
    crate::photo_state::save(&root.join(STATE_DIR).join(name), &serde_json::to_vec_pretty(&map)?)?;
    crate::records::touch(&root, &rel, name)
}

pub fn set_flag(file: &Path, flag: Option<&str>) -> Result<()> {
    set_entry(file, "flags.json", flag.map(str::to_string))?;
    crate::xmp::after_change(file, crate::xmp::Force { flag: true, ..Default::default() });
    Ok(())
}

/// 1–5 stars; 0 removes the rating.
pub fn set_rating(file: &Path, stars: u8) -> Result<()> {
    anyhow::ensure!(stars <= 5, "a rating is 0 to 5 stars");
    set_entry(file, "ratings.json", (stars > 0).then_some(stars))?;
    crate::xmp::after_change(file, crate::xmp::Force { rating: true, ..Default::default() });
    Ok(())
}

/// One of [`LABELS`] (any case), or `None` to remove the label.
pub fn set_label(file: &Path, label: Option<&str>) -> Result<()> {
    let label = match label {
        Some(l) => {
            Some(*LABELS.iter().find(|x| x.eq_ignore_ascii_case(l.trim())).ok_or_else(|| anyhow::anyhow!("unknown colour label {l:?}"))?)
        }
        None => None,
    };
    set_entry(file, "labels.json", label.map(str::to_string))?;
    crate::xmp::after_change(file, crate::xmp::Force { label: true, ..Default::default() });
    Ok(())
}

/// Replace a photo's keywords (hierarchical: `Places|Sydney`); an empty list removes them.
pub fn set_keywords(file: &Path, keywords: &[String]) -> Result<()> {
    let mut seen = HashSet::new();
    let k: Vec<String> = keywords.iter().filter_map(|k| crate::xmp::clean_keyword(k)).filter(|k| seen.insert(k.to_lowercase())).collect();
    set_entry(file, "keywords.json", (!k.is_empty()).then_some(k))?;
    crate::xmp::after_change(file, crate::xmp::Force { keywords: true, ..Default::default() });
    Ok(())
}

/// Add and remove keywords on a photo (removing matches any case).
pub fn edit_keywords(file: &Path, add: &[String], remove: &[String]) -> Result<Vec<String>> {
    let root = root_of(file).ok_or_else(|| anyhow::anyhow!("{} is not in a shotseer library", file.display()))?;
    let rel = file.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
    let gone: HashSet<String> = remove.iter().filter_map(|k| crate::xmp::clean_keyword(k)).map(|k| k.to_lowercase()).collect();
    let mut k: Vec<String> = load_keywords(&root).remove(&rel).unwrap_or_default();
    k.retain(|x| !gone.contains(&x.to_lowercase()));
    k.extend(add.iter().cloned());
    set_keywords(file, &k)?;
    Ok(load_keywords(&root).remove(&rel).unwrap_or_default())
}

/// Replace a photo's IPTC fields (all empty removes them).
pub fn set_iptc(file: &Path, iptc: &Iptc) -> Result<()> {
    set_entry(file, "iptc.json", (!iptc.is_empty()).then(|| iptc.clone()))?;
    crate::xmp::after_change(file, crate::xmp::Force { iptc: true, ..Default::default() });
    Ok(())
}

// ---------- a library that moved (another drive letter, mount point or folder) ----------

/// Where a library with storage id `id`, last seen at `remembered`, is now: its old path's tail
/// on each of `volumes` (`E:\Photos` → `F:\Photos`, `/Volumes/A/Photos` → `/Volumes/B/Photos`), or
/// any folder up to three levels into a volume holding `.shotseer/library-id` = `id`. Every place
/// found, never `remembered` itself.
pub fn find_moved(remembered: &Path, id: &str, volumes: &[PathBuf]) -> Vec<PathBuf> {
    let matches = |p: &Path| std::fs::read_to_string(p.join(STATE_DIR).join("library-id")).is_ok_and(|s| s.trim() == id);
    let parts: Vec<_> = remembered.components().filter(|c| matches!(c, std::path::Component::Normal(_))).collect();
    let mut found: Vec<PathBuf> = vec![];
    let mut add = |p: PathBuf| {
        if p != remembered && !found.contains(&p) {
            found.push(p);
        }
    };
    for v in volumes {
        for k in 0..parts.len() {
            let p = parts[k..].iter().fold(v.clone(), |p, c| p.join(c));
            if matches(&p) {
                add(p);
            }
        }
        let walk = WalkDir::new(v).max_depth(3).into_iter().filter_entry(|e| {
            e.depth() == 0 || (e.file_type().is_dir() && !e.file_name().to_string_lossy().starts_with(['.', '$']) && !skip_app_dir(e))
        });
        for e in walk.flatten() {
            if e.file_type().is_dir() && matches(e.path()) {
                add(e.into_path());
            }
        }
    }
    found
}

/// The mounted volumes a moved library could be on (and the home folder).
pub fn mounted_volumes() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    let dirs_of = |p: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(p).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
    };
    if cfg!(windows) {
        v.extend((b'A'..=b'Z').map(|d| PathBuf::from(format!("{}:\\", d as char))).filter(|p| p.is_dir()));
    } else if cfg!(target_os = "macos") {
        v.extend(dirs_of(Path::new("/Volumes")));
    } else {
        for base in ["/media", "/run/media"] {
            for user in dirs_of(Path::new(base)) {
                v.extend(dirs_of(&user));
            }
        }
        v.extend(dirs_of(Path::new("/mnt")));
    }
    v.extend(dirs::home_dir());
    v
}

/// Settings whose photo or video library folder is gone, pointed at where that library is now
/// (found by its storage id, remembered in the catalogs in `catalogs`), when exactly one place
/// has it. Returns a sentence for each library followed (and each found in several places).
pub fn follow_moved(s: &mut crate::config::Settings, catalogs: &Path, volumes: &[PathBuf]) -> Vec<String> {
    let known = crate::catalog::Catalog::all_in(catalogs);
    let mut notes = vec![];
    for (what, preset) in [("photo", &mut s.photos), ("video", &mut s.videos)] {
        let Some(dest) = preset.dest.clone().filter(|d| !d.exists()) else { continue };
        let Some(c) = known.iter().find(|c| c.root == dest) else { continue };
        match find_moved(&dest, &c.id, volumes).as_slice() {
            [] => {}
            [one] => {
                notes.push(format!("Your {what} library is now at {} (it was at {}). Shotseer follows it.", one.display(), dest.display()));
                preset.dest = Some(one.clone());
            }
            many => notes.push(format!(
                "Your {what} library isn't at {} any more, and is in {} places ({}). Choose one in Settings.",
                dest.display(),
                many.len(),
                many.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
            )),
        }
    }
    notes
}
