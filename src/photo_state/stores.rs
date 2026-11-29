//! The registered stores (see [`super::registry`]).

use super::{Moves, PhotoStore, Travels, b64};
use crate::library::STATE_DIR;
use crate::records;
use crate::relpath::RelPath;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn state(lib: &Path, name: &str) -> PathBuf {
    lib.join(STATE_DIR).join(name)
}

fn strings(rels: &[RelPath]) -> Vec<String> {
    rels.iter().map(|r| r.as_str().to_string()).collect()
}

// ---------- TSV files keyed by a column ----------

fn tsv_keys(lib: &Path, name: &str, col: usize) -> BTreeSet<RelPath> {
    std::fs::read_to_string(state(lib, name))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| RelPath::parse(l.split('\t').nth(col)?).ok())
        .collect()
}

/// Rewrite each line through `f` (None drops it). Comment lines and line endings stay as they are.
fn tsv_rewrite(lib: &Path, name: &str, col: usize, f: impl Fn(&str) -> Option<Option<String>>) -> Result<()> {
    let p = state(lib, name);
    let Ok(text) = std::fs::read_to_string(&p) else { return Ok(()) };
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let mut cols: Vec<String> = body.split('\t').map(str::to_string).collect();
        if !body.starts_with('#')
            && let Some(what) = cols.get(col).and_then(|c| f(c))
        {
            changed = true;
            match what {
                None => continue,
                Some(new) => cols[col] = new,
            }
        }
        out.push_str(&cols.join("\t"));
        out.push_str(&line[body.len()..]);
    }
    if changed {
        super::save(&p, out.as_bytes()).with_context(|| format!("writing {}", p.display()))?;
    }
    Ok(())
}

fn tsv_rekey(lib: &Path, name: &str, col: usize, moves: &Moves) -> Result<()> {
    tsv_rewrite(lib, name, col, |c| moves.map_str(c).map(Some))
}

fn tsv_forget(lib: &Path, name: &str, col: usize, rels: &[RelPath]) -> Result<()> {
    let gone: BTreeSet<&str> = rels.iter().map(RelPath::as_str).collect();
    tsv_rewrite(lib, name, col, |c| gone.contains(c).then_some(None))
}

// ---------- records: marks, keywords, IPTC, the edit, and when each changed ----------

/// Flags, stars, labels, keywords, IPTC and the edit (with each change's time): [`crate::records`].
pub struct Records;

impl PhotoStore for Records {
    fn name(&self) -> &'static str {
        "records"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["flags.json", "ratings.json", "labels.json", "keywords.json", "iptc.json", "edits.json", "changed.json"]
    }
    fn user_state(&self) -> bool {
        true
    }
    fn travels(&self) -> Travels {
        Travels::Always
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        records::keys(lib).iter().filter_map(|k| RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let errors = records::rekey(lib, |k| moves.map_str(k));
        if errors.is_empty() { Ok(()) } else { anyhow::bail!("{}", errors.join("; ")) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        records::forget(lib, &strings(rels))
    }
    fn export(&self, lib: &Path, rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        let recs = records::Records::load(lib);
        let mut out = BTreeMap::new();
        for r in rels {
            if let Some(rec) = recs.record(r.as_str()) {
                out.insert(r.clone(), serde_json::to_value(rec)?);
            }
        }
        Ok(out)
    }
    fn import(&self, lib: &Path, items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        let mut recs = records::Records::load(lib);
        let mut changed: Vec<(PathBuf, Vec<String>)> = vec![];
        for (rel, v) in items {
            let rec: records::Record = serde_json::from_value(v.clone()).with_context(|| format!("{rel}: not a photo record"))?;
            let applied: Vec<String> = recs
                .merge(rel.as_str(), &rec)?
                .into_iter()
                .filter(|(_, o, _, _)| *o == records::Outcome::Applied)
                .map(|(k, ..)| k)
                .collect();
            if !applied.is_empty() {
                changed.push((rel.to_abs(lib), applied));
            }
        }
        recs.save()?;
        // Sidecars follow, under the usual rules (setting on, Lightroom's photos held: J6-02).
        for (p, kinds) in &changed {
            if p.is_file() {
                crate::xmp::after_change(p, records::force_for(kinds.iter().map(String::as_str)));
            }
        }
        Ok(changed.len())
    }
}

// ---------- People: faces, crops, vectors, names ----------

/// Faces found in each photo, their crops and vectors, and the persons they belong to
/// (`people.db`, ADR 0018).
pub struct People;

fn people_store(lib: &Path) -> Option<crate::people::Store> {
    crate::people::Store::path(lib).is_file().then(|| crate::people::Store::open(lib).ok()).flatten()
}

impl PhotoStore for People {
    fn name(&self) -> &'static str {
        "people"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["people.db", "people.db-wal", "people.db-shm", "people.db-journal"]
    }
    fn user_state(&self) -> bool {
        true // names and corrections
    }
    fn travels(&self) -> Travels {
        Travels::Faces
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        people_store(lib).and_then(|s| s.face_rels().ok()).unwrap_or_default().iter().filter_map(|k| RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let Some(s) = people_store(lib) else { return Ok(()) };
        let pairs: Vec<(String, String)> = s.rels()?.into_iter().filter_map(|r| moves.map_str(&r).map(|n| (r, n))).collect();
        if pairs.is_empty() { Ok(()) } else { s.rekey(&pairs) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        match people_store(lib) {
            Some(s) => s.forget(&strings(rels)),
            None => Ok(()),
        }
    }
    fn export(&self, lib: &Path, rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        let Some(s) = people_store(lib) else { return Ok(BTreeMap::new()) };
        let mut out = BTreeMap::new();
        for r in rels {
            if let Some(p) = s.export_photo(r.as_str())? {
                out.insert(r.clone(), serde_json::to_value(p)?);
            }
        }
        Ok(out)
    }
    fn import(&self, lib: &Path, items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        let s = crate::people::Store::open(lib)?;
        let mut n = 0;
        for (rel, v) in items {
            let p: crate::people::PhotoFaces = serde_json::from_value(v.clone()).with_context(|| format!("{rel}: not faces"))?;
            n += s.import_photo(rel.as_str(), &p)? as usize;
        }
        Ok(n)
    }
}

// ---------- the AI index ----------

/// Each photo's SigLIP embedding (`index.db`).
pub struct AiIndex;

fn ai_store(lib: &Path) -> Option<crate::ml::Store> {
    state(lib, "index.db").is_file().then(|| crate::ml::Store::open(lib).ok()).flatten()
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Embedding {
    model: String,
    #[serde(with = "b64")]
    vec: Vec<u8>,
}

impl PhotoStore for AiIndex {
    fn name(&self) -> &'static str {
        "ai-index"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["index.db", "index.db-wal", "index.db-shm", "index.db-journal"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Always
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        ai_store(lib).and_then(|s| s.rels().ok()).unwrap_or_default().iter().filter_map(|k| RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let Some(s) = ai_store(lib) else { return Ok(()) };
        let pairs: Vec<(String, String)> = s.rels()?.into_iter().filter_map(|r| moves.map_str(&r).map(|n| (r, n))).collect();
        if pairs.is_empty() { Ok(()) } else { s.rekey(&pairs) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        match ai_store(lib) {
            Some(s) => s.forget(&strings(rels)),
            None => Ok(()),
        }
    }
    fn export(&self, lib: &Path, rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        let Some(s) = ai_store(lib) else { return Ok(BTreeMap::new()) };
        let mut out = BTreeMap::new();
        for r in rels {
            if let Some((model, vec)) = s.export_row(r.as_str()) {
                out.insert(r.clone(), serde_json::to_value(Embedding { model, vec })?);
            }
        }
        Ok(out)
    }
    fn import(&self, lib: &Path, items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        let s = crate::ml::Store::open(lib)?;
        let mut n = 0;
        for (rel, v) in items {
            let e: Embedding = serde_json::from_value(v.clone()).with_context(|| format!("{rel}: not an embedding"))?;
            n += s.import_row(rel.as_str(), &e.model, &e.vec)? as usize;
        }
        Ok(n)
    }
}

// ---------- the clip index (G-X5) ----------

/// Each clip's sampled frames, embedded (`clips.db`, `ml::clips`): search finds clips by what's in them.
pub struct ClipFrames;

impl PhotoStore for ClipFrames {
    fn name(&self) -> &'static str {
        "clip-index"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["clips.db", "clips.db-wal", "clips.db-shm", "clips.db-journal"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Always
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        crate::ml::ClipIndex::existing(lib)
            .and_then(|s| s.rels().ok())
            .unwrap_or_default()
            .iter()
            .filter_map(|k| RelPath::parse(k).ok())
            .collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let Some(s) = crate::ml::ClipIndex::existing(lib) else { return Ok(()) };
        let pairs: Vec<(String, String)> = s.rels()?.into_iter().filter_map(|r| moves.map_str(&r).map(|n| (r, n))).collect();
        if pairs.is_empty() { Ok(()) } else { s.rekey(&pairs) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        match crate::ml::ClipIndex::existing(lib) {
            Some(s) => s.forget(&strings(rels)),
            None => Ok(()),
        }
    }
    fn export(&self, lib: &Path, rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        let Some(s) = crate::ml::ClipIndex::existing(lib) else { return Ok(BTreeMap::new()) };
        let mut out = BTreeMap::new();
        for r in rels {
            if let Some(e) = s.export_clip(r.as_str()) {
                out.insert(r.clone(), serde_json::to_value(e)?);
            }
        }
        Ok(out)
    }
    fn import(&self, lib: &Path, items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        let s = crate::ml::ClipIndex::open(lib)?;
        let mut n = 0;
        for (rel, v) in items {
            let e: crate::ml::clips::Exported = serde_json::from_value(v.clone()).with_context(|| format!("{rel}: not clip frames"))?;
            n += s.import_clip(rel.as_str(), &e)? as usize;
        }
        Ok(n)
    }
}

// ---------- clip thumbnails copied from the card ----------

/// The card's own thumbnail of each clip, copied in at import (`thumbs/<rel with __>.jpg`).
pub struct ClipThumbs;

fn flat(rel: &str) -> String {
    rel.replace('/', "__")
}

impl PhotoStore for ClipThumbs {
    fn name(&self) -> &'static str {
        "clip-thumbs"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["thumbs/"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Always
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        // Best effort (a name with "__" in it reads back split): only used for display.
        std::fs::read_dir(state(lib, "thumbs"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| RelPath::parse(&e.file_name().to_string_lossy().strip_suffix(".jpg")?.replace("__", "/")).ok())
            .collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let dir = state(lib, "thumbs");
        let Ok(rd) = std::fs::read_dir(&dir) else { return Ok(()) };
        let names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let mut renames = vec![];
        for (from, to) in &moves.folders {
            let (f, t) = (format!("{}__", flat(from.as_str())), format!("{}__", flat(to.as_str())));
            renames.extend(names.iter().filter_map(|n| Some((n.clone(), format!("{t}{}", n.strip_prefix(&f)?)))));
        }
        for (from, to) in &moves.files {
            let f = format!("{}.jpg", flat(from.as_str()));
            if names.contains(&f) {
                renames.push((f, format!("{}.jpg", flat(to.as_str()))));
            }
        }
        // Two steps, so swaps work.
        for (i, (f, _)) in renames.iter().enumerate() {
            let _ = std::fs::rename(dir.join(f), dir.join(format!(".move-{i}"))); // a rename: no new bytes
        }
        for (i, (_, t)) in renames.iter().enumerate() {
            std::fs::rename(dir.join(format!(".move-{i}")), dir.join(t)).with_context(|| format!("thumbnail {t}"))?; // a rename: no new bytes
        }
        Ok(())
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        for r in rels {
            let _ = std::fs::remove_file(state(lib, "thumbs").join(format!("{}.jpg", flat(r.as_str()))));
        }
        Ok(())
    }
    fn export(&self, lib: &Path, rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        let mut out = BTreeMap::new();
        for r in rels {
            if let Ok(b) = std::fs::read(state(lib, "thumbs").join(format!("{}.jpg", flat(r.as_str())))) {
                out.insert(r.clone(), Value::from(b64::encode(&b)));
            }
        }
        Ok(out)
    }
    fn import(&self, lib: &Path, items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        let dir = state(lib, "thumbs");
        let mut n = 0;
        for (rel, v) in items {
            let p = dir.join(format!("{}.jpg", flat(rel.as_str())));
            let Some(b) = v.as_str().and_then(b64::decode) else { continue };
            if p.exists() || !b.starts_with(&[0xFF, 0xD8]) {
                continue; // only a JPEG, never over the library's own
            }
            std::fs::create_dir_all(&dir)?;
            super::save(&p, &b)?;
            n += 1;
        }
        Ok(n)
    }
}

// ---------- library-bound stores: follow moves, never travel ----------

/// Which export came from which original (`exports.tsv`, column 2).
pub struct ExportRecord;

impl PhotoStore for ExportRecord {
    fn name(&self) -> &'static str {
        "export-record"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["exports.tsv"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Never("names this library's exports folder")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        tsv_keys(lib, "exports.tsv", 1)
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        tsv_rekey(lib, "exports.tsv", 1, moves)
    }
    fn forget(&self, _lib: &Path, _rels: &[RelPath]) -> Result<()> {
        Ok(()) // history: the export still came from that photo
    }
}

/// Every file ever imported (`imported.tsv`, column 2: where it went).
pub struct Ledger;

impl PhotoStore for Ledger {
    fn name(&self) -> &'static str {
        "ledger"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["imported.tsv"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Never("this library's import history (another library dedupes by content)")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        tsv_keys(lib, "imported.tsv", 1)
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        tsv_rekey(lib, "imported.tsv", 1, moves)
    }
    fn forget(&self, _lib: &Path, _rels: &[RelPath]) -> Result<()> {
        Ok(()) // kept, so the same card is never imported twice
    }
}

/// Content hashes of library files (`hashes.tsv`, column 1), a cache.
pub struct HashCache;

impl PhotoStore for HashCache {
    fn name(&self) -> &'static str {
        "hashes"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["hashes.tsv"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Never("a cache: worked out again from the file")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        tsv_keys(lib, "hashes.tsv", 0)
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        tsv_rekey(lib, "hashes.tsv", 0, moves)
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        tsv_forget(lib, "hashes.tsv", 0, rels)
    }
}

/// Each photo's content identity for re-attaching (`identity.tsv`: path, size, quick hash).
pub struct Identity;

impl PhotoStore for Identity {
    fn name(&self) -> &'static str {
        "identity"
    }
    fn entries(&self) -> &'static [&'static str] {
        &[super::reattach::IDENTITY, super::reattach::LOCK]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Never("worked out again from the file")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        tsv_keys(lib, super::reattach::IDENTITY, 0)
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        tsv_rekey(lib, super::reattach::IDENTITY, 0, moves)
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        tsv_forget(lib, super::reattach::IDENTITY, 0, rels)
    }
}

// ---------- tool outputs: which photo a tool made from which ----------

/// Outputs of external tools and the photos they came from (`tool-outputs.tsv`,
/// [`crate::tools::outputs`]): the output and every original follow moves.
pub struct ToolOutputs;

impl PhotoStore for ToolOutputs {
    fn name(&self) -> &'static str {
        "tool-outputs"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["tool-outputs.tsv"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Never("links two paths in this library; the tool and its settings travel in the output's own XMP")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        tsv_keys(lib, crate::tools::outputs::FILE, 0)
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        tsv_rekey(lib, crate::tools::outputs::FILE, 0, moves)?;
        tsv_rekey(lib, crate::tools::outputs::FILE, 1, moves)?;
        crate::tools::outputs::rekey_also(lib, |r| moves.map_str(r))
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        // An output that left drops its line; an original that left keeps it (history).
        tsv_forget(lib, crate::tools::outputs::FILE, 0, rels)
    }
}

// ---------- stacks: your stacks and unstacks (ADR 0019) ----------

/// Your stacks and the photos you took out of automatic ones (`stacks.tsv`, column 0: the photo).
pub struct Stacks;

impl PhotoStore for Stacks {
    fn name(&self) -> &'static str {
        "stacks"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["stacks.tsv"]
    }
    fn user_state(&self) -> bool {
        true
    }
    fn travels(&self) -> Travels {
        Travels::Always
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        tsv_keys(lib, crate::stacks::FILE, 0)
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        tsv_rekey(lib, crate::stacks::FILE, 0, moves)
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        tsv_forget(lib, crate::stacks::FILE, 0, rels)
    }
    fn export(&self, lib: &Path, rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        let m = crate::stacks::load(lib);
        Ok(rels
            .iter()
            .filter_map(|r| m.get(r.as_str()).map(|(id, top)| (r.clone(), serde_json::json!({ "stack": id, "top": top }))))
            .collect())
    }
    fn import(&self, lib: &Path, items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        let mut m = crate::stacks::load(lib);
        let mut n = 0;
        for (r, v) in items {
            let Some(id) = v.get("stack").and_then(Value::as_str).filter(|s| !s.is_empty() && !s.contains(['\t', '\n'])) else { continue };
            if m.contains_key(r.as_str()) {
                continue; // never replaces what this library has
            }
            m.insert(r.as_str().to_string(), (id.to_string(), v.get("top").and_then(Value::as_bool).unwrap_or(false)));
            n += 1;
        }
        if n > 0 {
            crate::stacks::save(lib, &m)?;
        }
        Ok(n)
    }
}

// ---------- coverage lists: who must appear, per day folder (E-A2) ----------

/// Each day's coverage list (`coverage.json`, keyed by the day folder): follows renames of its day.
pub struct CoverageLists;

impl PhotoStore for CoverageLists {
    fn name(&self) -> &'static str {
        "coverage-lists"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["coverage.json"]
    }
    fn user_state(&self) -> bool {
        false
    }
    fn travels(&self) -> Travels {
        Travels::Never("a shoot's list, kept by its day folder (not by any photo)")
    }
    fn keys(&self, _lib: &Path) -> BTreeSet<RelPath> {
        BTreeSet::new() // folders, not photos: nothing for re-attaching to look for
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let m = crate::coverage::load(lib);
        let mut changed = false;
        let out: BTreeMap<String, Vec<String>> = m
            .into_iter()
            .map(|(k, v)| match moves.map_str(&k) {
                Some(to) => {
                    changed = true;
                    (to, v)
                }
                None => (k, v),
            })
            .collect();
        if changed { crate::coverage::save(lib, &out) } else { Ok(()) }
    }
    fn forget(&self, _lib: &Path, _rels: &[RelPath]) -> Result<()> {
        Ok(()) // photos leaving don't change who must appear
    }
}
