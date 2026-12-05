//! Photos moved or renamed outside Shotseer (Finder, Explorer) get their state back (ADR 0020).
//!
//! Shotseer notes each photo's content identity when it first gets state: its size and a quick
//! hash of its first and last 64 KB (the thumbnail cache's content key), in `identity.tsv`. When a
//! scan finds state for paths that no longer exist ("orphans") and files with none, it matches
//! them by that identity, confirmed by the full BLAKE3 in `hashes.tsv` when the library knows it,
//! and re-keys every registered store ([`super::rekey`]).
//!
//! Exact matches only: an orphan with no known identity, two files with the same content, or two
//! orphans claiming one file are left alone and reported. Photos in the Trash (logged for Put
//! back) aren't orphans.

use super::{Moves, rekey, user_keys};
use crate::library::{STATE_DIR, hash_file, skip_dir};
use crate::relpath::RelPath;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};

/// `<rel>\t<size>\t<quick hash>` per photo.
pub const IDENTITY: &str = "identity.tsv";
/// Held while re-attaching (the indexer and People may both start a run).
pub const LOCK: &str = "reattach.lock";

/// A file's size and quick content hash.
pub fn quick_identity(p: &Path) -> Option<(u64, String)> {
    let len = std::fs::metadata(p).ok()?.len();
    Some((len, crate::thumbs::content_key(p, len)?))
}

fn identities(lib: &Path) -> HashMap<String, (u64, String)> {
    let text = std::fs::read_to_string(lib.join(STATE_DIR).join(IDENTITY)).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            let (rel, size, q) = (c.next()?, c.next()?.parse().ok()?, c.next()?);
            Some((rel.to_string(), (size, q.to_string())))
        })
        .collect()
}

/// Note these photos' identities where they aren't known yet (or the file changed size since).
pub fn note(lib: &Path, rels: &[RelPath]) -> Result<usize> {
    let known = identities(lib);
    let mut lines = String::new();
    let mut n = 0;
    for r in rels {
        let p = r.to_abs(lib);
        let Ok(md) = std::fs::metadata(&p) else { continue };
        if known.get(r.as_str()).is_some_and(|(s, _)| *s == md.len()) {
            continue;
        }
        if let Some((size, q)) = quick_identity(&p) {
            lines.push_str(&format!("{r}\t{size}\t{q}\n"));
            n += 1;
        }
    }
    if !lines.is_empty() {
        let state = lib.join(STATE_DIR);
        std::fs::create_dir_all(&state)?;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(state.join(IDENTITY))?;
        f.write_all(lines.as_bytes())?;
        f.sync_data()?;
    }
    Ok(n)
}

/// What to do with the matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Apply,
    /// Report only.
    DryRun,
}

/// What a re-attach found and did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reattached {
    /// State carried from the old path to the new one.
    pub moved: Vec<(RelPath, RelPath)>,
    /// Orphans left alone: their content is in more than one file, or another orphan has the same.
    pub ambiguous: Vec<RelPath>,
    /// Orphans whose content identity was never noted (nothing to match on).
    pub unknown: Vec<RelPath>,
    /// Photos without state here that took their marks and edit from their own sidecar.
    pub from_sidecars: usize,
    /// Stores that couldn't follow (the rest did).
    pub errors: Vec<String>,
}

impl Reattached {
    /// The quiet note people see ("Reattached edits for 3 photos moved outside Shotseer").
    pub fn note(&self) -> Option<String> {
        match self.moved.len() {
            0 => None,
            1 => Some("Reattached edits for 1 photo moved outside Shotseer".into()),
            n => Some(format!("Reattached edits for {n} photos moved outside Shotseer")),
        }
    }
}

/// Photos sent to the Trash from this library (their state stays for Put back).
fn trashed(lib: &Path) -> BTreeSet<RelPath> {
    std::fs::read_dir(lib.join(STATE_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| super::entry_matches("trash-*.tsv", &e.file_name().to_string_lossy()))
        .flat_map(|e| std::fs::read_to_string(e.path()).unwrap_or_default().lines().map(str::to_string).collect::<Vec<_>>())
        .filter_map(|l| RelPath::from_abs(lib, Path::new(l.split('\t').next()?)))
        .collect()
}

/// The newest BLAKE3 the hash cache knows for each path: (size, hash).
fn blake3s(lib: &Path) -> HashMap<String, (u64, String)> {
    let text = std::fs::read_to_string(lib.join(STATE_DIR).join("hashes.tsv")).unwrap_or_default();
    let mut out: HashMap<String, (u64, u64, String)> = HashMap::new();
    for l in text.lines() {
        let c: Vec<&str> = l.split('\t').collect();
        if let [rel, size, mt, h] = c[..]
            && let (Ok(s), Ok(m)) = (size.parse::<u64>(), mt.parse::<u64>())
            && out.get(rel).is_none_or(|(_, om, _)| m >= *om)
        {
            out.insert(rel.to_string(), (s, m, h.to_string()));
        }
    }
    out.into_iter().map(|(k, (s, _, h))| (k, (s, h))).collect()
}

/// Find photos moved outside Shotseer and carry their state to where they are now.
pub fn run(lib: &Path, mode: Mode) -> Result<Reattached> {
    let state = lib.join(STATE_DIR);
    if !state.is_dir() {
        return Ok(Reattached::default()); // not a library (or its drive is gone): never touch it
    }
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(state.join(LOCK))?;
    lock.lock().context("waiting for another re-attach")?;
    // The last run's time: sidecars written since belong to photos that arrived since.
    let last = lock.metadata().and_then(|m| m.modified()).ok().filter(|_| lock.metadata().is_ok_and(|m| m.len() > 0));
    let mut out = Reattached::default();
    let with_state = user_keys(lib);
    let trash = trashed(lib);
    let orphans: Vec<RelPath> = with_state.iter().filter(|r| !trash.contains(*r) && !r.to_abs(lib).exists()).cloned().collect();
    // Every media file without state: candidates for an orphan's state, or for their own sidecar's.
    let mut stateless: Vec<(RelPath, PathBuf, u64)> = vec![];
    for e in walkdir::WalkDir::new(lib).into_iter().filter_entry(|e| !skip_dir(e)).flatten() {
        if !e.file_type().is_file() || crate::media::classify(e.path()).is_none() {
            continue;
        }
        let Some(rel) = RelPath::from_abs(lib, e.path()) else { continue };
        if !with_state.contains(&rel)
            && let Ok(md) = e.metadata()
        {
            stateless.push((rel, e.into_path(), md.len()));
        }
    }
    if !orphans.is_empty() {
        let ids = identities(lib);
        let full = blake3s(lib);
        // Each orphan's identity: size, and the quick hash and/or BLAKE3 known for it.
        let mut wanted: Vec<(RelPath, u64, Option<String>, Option<String>)> = vec![];
        for o in orphans {
            let quick = ids.get(o.as_str());
            let size = quick.map(|q| q.0).or_else(|| full.get(o.as_str()).map(|f| f.0));
            let Some(size) = size else {
                out.unknown.push(o);
                continue;
            };
            let blake = full.get(o.as_str()).filter(|f| f.0 == size).map(|f| f.1.clone());
            wanted.push((o, size, quick.map(|q| q.1.clone()), blake));
        }
        let sizes: BTreeSet<u64> = wanted.iter().map(|w| w.1).collect();
        // Files without state of a size some orphan had.
        let mut by_size: HashMap<u64, Vec<(RelPath, PathBuf)>> = HashMap::new();
        for (rel, p, size) in &stateless {
            if sizes.contains(size) {
                by_size.entry(*size).or_default().push((rel.clone(), p.clone()));
            }
        }
        let mut quick_of: HashMap<PathBuf, Option<String>> = HashMap::new();
        let mut blake_of: HashMap<PathBuf, Option<String>> = HashMap::new();
        let mut matches: BTreeMap<RelPath, Vec<RelPath>> = BTreeMap::new();
        for (o, size, quick, blake) in &wanted {
            let mut hits = vec![];
            for (rel, p) in by_size.get(size).map(Vec::as_slice).unwrap_or_default() {
                if let Some(q) = quick
                    && quick_of.entry(p.clone()).or_insert_with(|| quick_identity(p).map(|x| x.1)).as_deref() != Some(q.as_str())
                {
                    continue;
                }
                if let Some(b) = blake
                    && blake_of.entry(p.clone()).or_insert_with(|| hash_file(p).ok()).as_deref() != Some(b.as_str())
                {
                    continue;
                }
                hits.push(rel.clone());
            }
            matches.insert(o.clone(), hits);
        }
        let mut claims: HashMap<&RelPath, usize> = HashMap::new();
        for hits in matches.values() {
            for h in hits {
                *claims.entry(h).or_default() += 1;
            }
        }
        for (o, hits) in &matches {
            match hits.as_slice() {
                [one] if claims.get(one) == Some(&1) => out.moved.push((o.clone(), one.clone())),
                [] => {}
                _ => out.ambiguous.push(o.clone()),
            }
        }
        // An orphan claiming the same file as an unmatched-elsewhere one is ambiguous too.
        for (o, hits) in &matches {
            if hits.len() == 1 && claims.get(&hits[0]).is_some_and(|n| *n > 1) && !out.ambiguous.contains(o) {
                out.ambiguous.push(o.clone());
            }
        }
        if mode == Mode::Apply && !out.moved.is_empty() {
            out.errors = rekey(lib, &Moves::files(out.moved.clone()));
        }
    }
    // Photos that arrived since the last run with a sidecar of their own (copied in by hand from
    // another library, or with Lightroom's work): their marks and edit come back from it.
    let moved_to: BTreeSet<&RelPath> = out.moved.iter().map(|(_, t)| t).collect();
    let fresh = |p: &Path| -> bool {
        let crate::xmp::Target::Sidecar(sc, _) = crate::xmp::target(p) else { return false };
        let Ok(t) = std::fs::metadata(&sc).and_then(|m| m.modified()) else { return false };
        last.is_none_or(|l| t > l)
    };
    let arrivals: Vec<RelPath> =
        stateless.iter().filter(|(r, p, _)| !moved_to.contains(r) && fresh(p)).map(|(r, _, _)| r.clone()).collect();
    if mode == Mode::Apply {
        match super::arrive(lib, &arrivals) {
            Ok(n) => out.from_sidecars = n,
            Err(e) => out.errors.push(format!("reading sidecars: {e:#}")),
        }
        // Stamp this run (the lock file's time and a non-empty body mark it).
        let _ = lock.set_len(0).and_then(|_| (&lock).write_all(chrono::Local::now().to_rfc3339().as_bytes()));
        let now: Vec<RelPath> = user_keys(lib).into_iter().collect();
        if let Err(e) = note(lib, &now) {
            out.errors.push(format!("noting identities: {e:#}"));
        }
    }
    Ok(out)
}
