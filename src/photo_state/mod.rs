//! One registry of everything shotseer keeps about a photo, keyed by its path in the library
//! (ADR 0020). Every store under `<library>/.shotseer/` that is keyed by photo path implements
//! [`PhotoStore`] and is listed in [`registry`]; everything else there is declared in
//! [`NOT_PER_PHOTO`] with the reason it needn't follow a photo. `tests::every_state_file_is_registered`
//! fails on a store that is neither.
//!
//! Movers never touch a store directly: a folder rename, Tidy, re-attaching photos moved outside
//! Shotseer ([`reattach`]) re-key through [`rekey`]; sync freeing a copy goes through [`forget`];
//! copying into another library, sync and arrival go through [`export`] / [`import`] (what may
//! travel where is each store's [`Travels`], narrowed by the caller's [`Carry`]).

pub mod reattach;
mod stores;
#[cfg(test)]
mod tests;

pub use stores::{
    AiIndex, ClipFrames, ClipThumbs, CoverageLists, ExportRecord, HashCache, Identity, Ledger, People, Records, Stacks, ToolOutputs,
};

use crate::relpath::RelPath;
use anyhow::Result;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// Where one store's data may go when a photo leaves this library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Travels {
    /// Copied into another library and sent by sync.
    Always,
    /// Faces and person names: copied into another library; sent by sync only when both computers
    /// let names travel (`PeopleSettings::sync_names`, off by default).
    Faces,
    /// Belongs to this library, not the photo (why, for people reading the table).
    Never(&'static str),
}

/// Whether faces go along with this copy or sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Faces {
    Carry,
    Leave,
}

/// What a caller lets travel: everything a store allows, faces only when [`Faces::Carry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Carry {
    pub faces: Faces,
}

impl Carry {
    /// Copying or merging into another library: everything that travels, faces too.
    pub fn everything() -> Carry {
        Carry { faces: Faces::Carry }
    }

    /// Sync between the owner's own libraries: faces only when this computer lets names travel.
    pub fn sync(s: &crate::config::Settings) -> Carry {
        Carry { faces: if s.people.sync_names { Faces::Carry } else { Faces::Leave } }
    }

    fn allows(&self, t: Travels) -> bool {
        match t {
            Travels::Always => true,
            Travels::Faces => self.faces == Faces::Carry,
            Travels::Never(_) => false,
        }
    }
}

/// Moves inside one library: whole folders and single files. A file move wins over its folder's.
#[derive(Debug, Clone, Default)]
pub struct Moves {
    folders: Vec<(RelPath, RelPath)>,
    files: HashMap<RelPath, RelPath>,
}

impl Moves {
    pub fn folder(from: RelPath, to: RelPath) -> Moves {
        Moves { folders: vec![(from, to)], files: HashMap::new() }
    }

    pub fn files(pairs: impl IntoIterator<Item = (RelPath, RelPath)>) -> Moves {
        Moves { folders: vec![], files: pairs.into_iter().collect() }
    }

    pub fn add_folder(&mut self, from: RelPath, to: RelPath) {
        self.folders.push((from, to));
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.files.is_empty()
    }

    /// Where `rel` goes, if it moves.
    pub fn map(&self, rel: &RelPath) -> Option<RelPath> {
        if let Some(t) = self.files.get(rel) {
            return Some(t.clone());
        }
        self.folders.iter().find_map(|(f, t)| rel.moved(f, t))
    }

    /// [`Moves::map`] for a key kept as a string (unparseable keys never move).
    pub fn map_str(&self, rel: &str) -> Option<String> {
        RelPath::parse(rel).ok().and_then(|r| self.map(&r)).map(String::from)
    }
}

/// One photo's portable state: store name → that store's value for it.
pub type Bundle = BTreeMap<String, Value>;

/// A store of per-photo state keyed by library path. Implemented by every such store; listed in
/// [`registry`].
pub trait PhotoStore: Sync {
    /// Short name (also the key in a [`Bundle`]).
    fn name(&self) -> &'static str;
    /// Entries in `.shotseer` this store owns: file names, `dir/` for a folder, `*` as a wildcard.
    fn entries(&self) -> &'static [&'static str];
    /// The user's own work (marks, edits, names): a photo with state here "has shotseer state", so
    /// re-attaching never moves another photo's state onto it.
    fn user_state(&self) -> bool;
    fn travels(&self) -> Travels;
    /// Every photo this store holds something for.
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath>;
    /// Follow moves inside the library.
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()>;
    /// These photos left the library for good (freed after sync confirmed them elsewhere).
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()>;
    /// Each photo's state, portable (only stores that travel export anything).
    fn export(&self, _lib: &Path, _rels: &[RelPath]) -> Result<BTreeMap<RelPath, Value>> {
        Ok(BTreeMap::new())
    }
    /// Take in exported state. Never replaces what this library already has, except records,
    /// where the newest change wins kind by kind. Returns how many photos gained something.
    fn import(&self, _lib: &Path, _items: &BTreeMap<RelPath, Value>) -> Result<usize> {
        Ok(0)
    }
}

/// Every per-photo store, in the order they are carried (records first: the user's work).
pub fn registry() -> &'static [&'static dyn PhotoStore] {
    &[
        &Records,
        &Stacks,
        &People,
        &AiIndex,
        &ClipFrames,
        &ClipThumbs,
        &ExportRecord,
        &ToolOutputs,
        &CoverageLists,
        &crate::develop::history::History,
        &crate::develop::subjects::Subjects,
        &crate::develop::suggest::Suggestions,
        &crate::ocr::TextInPhotos,
        &crate::collections::ListStore,
        &Ledger,
        &HashCache,
        &Identity,
    ]
}

/// Everything else in `.shotseer`, and why it needn't follow a photo.
pub const NOT_PER_PHOTO: &[(&str, &str)] = &[
    ("library-id", "the library's identity, not a photo's"),
    ("name-migration-pending", "a marker: sidecars still to move to the new XMP namespace (old_name)"),
    ("collections.json", "saved queries over the library"),
    ("library-settings.json", "choices for the whole library (keyword suggestions on or off)"),
    ("taste.json", "a model learned from all picks; retrained when they change"),
    ("clocks.json", "each camera body's clock offset (E-A7 timeline): belongs to the bodies, not a photo"),
    ("dust-v*/", "rebuildable cache of each day's dust (by day, not by photo)"),
    ("vectors.f16", "rebuildable flat copy of the AI index, rebuilt when the index changes"),
    ("index.lock", "a lock"),
    ("clips.lock", "a lock"),
    ("people.lock", "a lock"),
    ("incoming/", "sync uploads being staged"),
    ("tether/", "camera uploads being staged"),
    ("replaced-sidecars/", "history: sidecars replaced by sync, kept by the folder they came from"),
    ("sync-log.tsv", "history: what sync replaced or kept"),
    ("merge-*.tsv", "history: a Tidy's moves, for Undo"),
    ("exports-reorg-*.tsv", "history: an exports re-org's moves, for Undo"),
    ("trash-*.tsv", "history: photos sent to the Trash, for Put back"),
    ("*.tmp", "a write in progress"),
];

/// Does `name` (a `.shotseer` entry; folders end in `/`) match `pattern` (one `*` at most)?
pub fn entry_matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((a, b)) => name.len() >= a.len() + b.len() && name.starts_with(a) && name.ends_with(b),
    }
}

/// Is this `.shotseer` entry a registered store's or declared as not per-photo?
pub fn accounted_for(name: &str) -> bool {
    registry().iter().flat_map(|s| s.entries().iter()).chain(NOT_PER_PHOTO.iter().map(|(p, _)| p)).any(|p| entry_matches(p, name))
}

/// Carry every store along `moves`. Each store goes as far as it can; the ones that couldn't are
/// returned (the files have already moved: report, never stop halfway silently).
pub fn rekey(lib: &Path, moves: &Moves) -> Vec<String> {
    if moves.is_empty() {
        return vec![];
    }
    registry().iter().filter_map(|s| s.rekey(lib, moves).err().map(|e| format!("{}: {e:#}", s.name()))).collect()
}

/// These photos have left the library for good: drop what every store holds for them (the
/// import ledger keeps them, so the same card isn't imported twice).
pub fn forget(lib: &Path, rels: &[RelPath]) -> Vec<String> {
    if rels.is_empty() {
        return vec![];
    }
    registry().iter().filter_map(|s| s.forget(lib, rels).err().map(|e| format!("{}: {e:#}", s.name()))).collect()
}

/// The portable state of these photos, from every store `carry` lets travel.
pub fn export(lib: &Path, rels: &[RelPath], carry: Carry) -> (BTreeMap<RelPath, Bundle>, Vec<String>) {
    let mut out: BTreeMap<RelPath, Bundle> = BTreeMap::new();
    let mut errors = vec![];
    for s in registry().iter().filter(|s| carry.allows(s.travels())) {
        match s.export(lib, rels) {
            Ok(m) => {
                for (rel, v) in m {
                    out.entry(rel).or_default().insert(s.name().to_string(), v);
                }
            }
            Err(e) => errors.push(format!("{}: {e:#}", s.name())),
        }
    }
    (out, errors)
}

/// What [`import`] did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Imported {
    /// Store name → photos that gained something from it.
    pub stores: BTreeMap<String, usize>,
    pub errors: Vec<String>,
}

/// Take in bundles for photos of this library (keys already this library's paths), store by
/// store, for the stores `carry` lets in. Unknown stores are ignored (never trusted blindly).
pub fn import(lib: &Path, bundles: &BTreeMap<RelPath, Bundle>, carry: Carry) -> Imported {
    let mut out = Imported::default();
    for s in registry().iter().filter(|s| carry.allows(s.travels())) {
        let items: BTreeMap<RelPath, Value> = bundles.iter().filter_map(|(rel, b)| Some((rel.clone(), b.get(s.name())?.clone()))).collect();
        if items.is_empty() {
            continue;
        }
        match s.import(lib, &items) {
            Ok(n) => {
                out.stores.insert(s.name().to_string(), n);
            }
            Err(e) => out.errors.push(format!("{}: {e:#}", s.name())),
        }
    }
    out
}

/// Copy photos' state from one library into another (`pairs`: path in `from` → path in `to`).
pub fn copy(from: &Path, to: &Path, pairs: &[(RelPath, RelPath)], carry: Carry) -> Imported {
    let rels: Vec<RelPath> = pairs.iter().map(|(a, _)| a.clone()).collect();
    let (bundles, mut errors) = export(from, &rels, carry);
    let renamed: BTreeMap<RelPath, Bundle> = pairs.iter().filter_map(|(a, b)| Some((b.clone(), bundles.get(a)?.clone()))).collect();
    let mut out = import(to, &renamed, carry);
    errors.append(&mut out.errors);
    out.errors = errors;
    out
}

/// Photos with the user's own state (marks, edits, people), from the stores that hold it.
pub fn user_keys(lib: &Path) -> BTreeSet<RelPath> {
    registry().iter().filter(|s| s.user_state()).flat_map(|s| s.keys(lib)).collect()
}

/// The one way a per-photo store writes a file: [`crate::records::write_atomic`] (temp file,
/// fsync, rename, fsync the folder), so a power cut or a pulled drive never leaves one empty.
/// Appends (the import ledger, `identity.tsv`) sync their data before returning.
pub fn save(p: &Path, bytes: &[u8]) -> Result<()> {
    crate::records::write_atomic(p, bytes)
}

/// Serde for byte blobs as base64 text (crops, vectors, thumbnails in a [`Bundle`]).
pub(crate) mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn encode(b: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(b)
    }

    pub fn decode(s: &str) -> Option<Vec<u8>> {
        base64::engine::general_purpose::STANDARD.decode(s).ok()
    }

    pub fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(b))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        decode(&s).ok_or_else(|| serde::de::Error::custom("not base64"))
    }
}

/// Photos that just arrived in this library (imported, tidied in, found by a scan) and have no
/// shotseer state here: take their marks and edit from their sidecar (`xmp::carried`: what
/// Lightroom or another library's shotseer wrote there). Photos with any record are left alone.
/// Returns how many photos gained something.
pub fn arrive(lib: &Path, photos: &[RelPath]) -> Result<usize> {
    let recs = crate::records::Records::load(lib);
    let mut items: BTreeMap<RelPath, Value> = BTreeMap::new();
    for rel in photos {
        let photo = rel.to_abs(lib);
        let Some(key) = RelPath::from_abs(lib, &crate::develop::edit_key(&photo)) else { continue };
        if items.contains_key(&key) || recs.record(key.as_str()).is_some() {
            continue;
        }
        let crate::xmp::Target::Sidecar(sidecar, _) = crate::xmp::target(&key.to_abs(lib)) else { continue };
        let Ok(xml) = std::fs::read_to_string(&sidecar) else { continue };
        let c = crate::xmp::carried(&xml);
        if c.is_empty() {
            continue;
        }
        let mut r = crate::records::Record::default();
        let mut put = |k: &str, v: Value| {
            if !v.is_null() {
                r.values.insert(k.to_string(), v);
            }
        };
        put("flags.json", c.flag.map(Value::from).unwrap_or(Value::Null));
        put("ratings.json", c.rating.map(Value::from).unwrap_or(Value::Null));
        put("labels.json", c.label.map(Value::from).unwrap_or(Value::Null));
        if !c.keywords.is_empty() {
            put("keywords.json", serde_json::to_value(&c.keywords)?);
        }
        if !c.iptc.is_empty() {
            put("iptc.json", serde_json::to_value(&c.iptc)?);
        }
        if let Some(e) = &c.edit {
            put(crate::records::EDITS, serde_json::to_value(e)?);
        }
        if !r.is_empty() {
            items.insert(key, serde_json::to_value(r)?);
        }
    }
    if items.is_empty() {
        return Ok(0);
    }
    Records.import(lib, &items)
}
