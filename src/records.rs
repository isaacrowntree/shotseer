//! Everything siftshot keeps about one photo, as one record: the per-photo files
//! ([`library::PER_PHOTO`]: flags, stars, labels, keywords, IPTC) plus its edit (crop, straighten,
//! tone, lens, dust spots), each with the time it last changed (`.siftshot/changed.json`).
//!
//! The record is built from that list, so a new per-photo kind travels, renames and is protected
//! without anyone remembering to add it. Sync sends records whole ([`crate::sync`]), with explicit
//! clears (a removed flag is `null` with its time) and the newest change winning on each side; a
//! travel copy is freed only once the main library holds the same record or a newer one
//! ([`Records::confirms`]).

use crate::library::{self, STATE_DIR};
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// When each part of each photo's record last changed: relpath → kind → unix milliseconds.
pub const CHANGED: &str = "changed.json";
/// A photo's edit lives in `edits.json` beside the per-photo files.
pub const EDITS: &str = "edits.json";

/// The kinds a record holds (file names in `.siftshot`).
pub fn kinds() -> impl Iterator<Item = &'static str> {
    library::PER_PHOTO.into_iter().chain([EDITS])
}

/// Every `.siftshot` file keyed by photo path that must follow a photo (renames, sync freeing,
/// tidy): the record kinds and their change times.
pub fn files() -> impl Iterator<Item = &'static str> {
    kinds().chain([CHANGED])
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// One photo's record. A kind with no value and no change time isn't listed at all (never set, so
/// nothing to carry); `null` with a time means it was cleared then.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub values: BTreeMap<String, Value>,
    /// kind → unix ms of the last change (0 or missing: unknown, from before change times).
    #[serde(default)]
    pub changed: BTreeMap<String, i64>,
}

impl Record {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    fn time(&self, kind: &str) -> i64 {
        self.changed.get(kind).copied().unwrap_or(0)
    }
}

/// A value as siftshot stores it, checked (a value from another machine is never trusted as is):
/// `null` means none. Unknown kinds and malformed values are refused.
pub fn normalize(kind: &str, v: &Value) -> Result<Value> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let bad = || anyhow!("{kind}: not a valid value");
    Ok(match kind {
        "flags.json" => match v.as_str() {
            Some(f @ ("pick" | "reject")) => Value::from(f),
            _ => bail!(bad()),
        },
        "ratings.json" => match v.as_u64() {
            Some(0) => Value::Null,
            Some(n @ 1..=5) => Value::from(n),
            _ => bail!(bad()),
        },
        "labels.json" => {
            let l = v.as_str().ok_or_else(bad)?;
            Value::from(*library::LABELS.iter().find(|x| x.eq_ignore_ascii_case(l.trim())).ok_or_else(bad)?)
        }
        "keywords.json" => {
            let k: Vec<String> = serde_json::from_value(v.clone()).map_err(|_| bad())?;
            let mut seen = std::collections::HashSet::new();
            let k: Vec<String> = k.iter().filter_map(|k| crate::xmp::clean_keyword(k)).filter(|k| seen.insert(k.to_lowercase())).collect();
            if k.is_empty() { Value::Null } else { serde_json::to_value(k)? }
        }
        "iptc.json" => {
            let i: library::Iptc = serde_json::from_value(v.clone()).map_err(|_| bad())?;
            if i.is_empty() { Value::Null } else { serde_json::to_value(i)? }
        }
        EDITS => {
            let e: crate::develop::Edit = serde_json::from_value(v.clone()).map_err(|_| bad())?;
            let e = e.sanitize();
            if e.is_identity() { Value::Null } else { serde_json::to_value(e)? }
        }
        _ => bail!("unknown kind of photo record {kind:?}"),
    })
}

fn state(root: &Path, name: &str) -> PathBuf {
    root.join(STATE_DIR).join(name)
}

fn read_map(p: &Path) -> Map<String, Value> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Write a file so a crash, a power cut or a pulled drive leaves either the old or the new content:
/// a temporary file beside it, synced, renamed over it, and the folder synced (so the rename itself
/// is on the disk). The one write path of every per-photo store ([`crate::photo_state::save`]).
pub fn write_atomic(p: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = p.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let r = (|| -> Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, p)?;
        #[cfg(unix)]
        if let Some(d) = p.parent()
            && let Ok(d) = std::fs::File::open(if d.as_os_str().is_empty() { Path::new(".") } else { d })
        {
            d.sync_all()?;
        }
        Ok(())
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Note that `kind` of the photo at `rel` changed now (called by every writer of a record).
pub fn touch(root: &Path, rel: &str, kind: &str) -> Result<()> {
    touch_at(root, rel, kind, now_ms())?;
    // The photo now has state: note what it is, so a move outside Siftshot can be re-attached.
    if let Ok(r) = crate::relpath::RelPath::parse(rel) {
        let _ = crate::photo_state::reattach::note(root, &[r]);
    }
    Ok(())
}

fn touch_at(root: &Path, rel: &str, kind: &str, ms: i64) -> Result<()> {
    let p = state(root, CHANGED);
    let mut m = read_map(&p);
    let e = m.entry(rel.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if !e.is_object() {
        *e = Value::Object(Map::new());
    }
    if let Value::Object(o) = e {
        o.insert(kind.to_string(), Value::from(ms));
    }
    write_atomic(&p, &serde_json::to_vec_pretty(&m)?)
}

/// What one side holds for a kind of a photo, compared with the other side's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The same value on both sides.
    Same,
    /// The incoming value is newer (or neither side knows when): it replaced this side's.
    Applied,
    /// This side changed it more recently: kept, and recorded.
    KeptMine,
}

fn decide(mine: &Value, mine_t: i64, theirs: &Value, theirs_t: i64) -> Outcome {
    if mine == theirs {
        Outcome::Same
    } else if theirs_t > mine_t || (theirs_t == 0 && mine_t == 0) {
        Outcome::Applied
    } else {
        Outcome::KeptMine
    }
}

/// A library's records, loaded once for many photos.
pub struct Records {
    pub root: PathBuf,
    maps: BTreeMap<&'static str, Map<String, Value>>,
    changed: Map<String, Value>,
}

impl Records {
    pub fn load(root: &Path) -> Records {
        Records {
            root: root.to_path_buf(),
            maps: kinds().map(|k| (k, read_map(&state(root, k)))).collect(),
            changed: read_map(&state(root, CHANGED)),
        }
    }

    fn time(&self, rel: &str, kind: &str) -> Option<i64> {
        self.changed.get(rel)?.get(kind)?.as_i64()
    }

    fn value(&self, rel: &str, kind: &str) -> Value {
        self.maps.get(kind).and_then(|m| m.get(rel)).and_then(|v| normalize(kind, v).ok()).unwrap_or(Value::Null)
    }

    /// The photo's record (`None`: nothing was ever set for it).
    pub fn record(&self, rel: &str) -> Option<Record> {
        let mut r = Record::default();
        for k in kinds() {
            let v = self.value(rel, k);
            let t = self.time(rel, k);
            if v.is_null() && t.is_none() {
                continue;
            }
            r.values.insert(k.to_string(), v);
            if let Some(t) = t {
                r.changed.insert(k.to_string(), t);
            }
        }
        (!r.is_empty()).then_some(r)
    }

    /// Does this side hold `theirs` (the same values, or a newer change of its own) for `rel`?
    pub fn confirms(&self, rel: &str, theirs: &Record) -> bool {
        theirs.values.iter().all(|(k, v)| {
            let Ok(v) = normalize(k, v) else { return false };
            decide(&self.value(rel, k), self.time(rel, k).unwrap_or(0), &v, theirs.time(k)) != Outcome::Applied
        })
    }

    /// Take in another side's record for `rel`, kind by kind: newest change wins. Returns what
    /// happened to each kind. Saved with [`Records::save`].
    pub fn merge(&mut self, rel: &str, theirs: &Record) -> Result<Vec<(String, Outcome, Value, Value)>> {
        let mut out = vec![];
        for (k, v) in &theirs.values {
            let kind = kinds().find(|x| x == k).ok_or_else(|| anyhow!("unknown kind of photo record {k:?}"))?;
            let v = normalize(kind, v)?;
            let (mine, mine_t, theirs_t) = (self.value(rel, kind), self.time(rel, kind).unwrap_or(0), theirs.time(kind));
            let o = decide(&mine, mine_t, &v, theirs_t);
            match o {
                Outcome::Applied => {
                    let m = self.maps.entry(kind).or_default();
                    if v.is_null() {
                        m.remove(rel);
                    } else {
                        m.insert(rel.to_string(), v.clone());
                    }
                    self.set_time(rel, kind, theirs_t.max(1));
                }
                Outcome::Same if mine_t < theirs_t => self.set_time(rel, kind, theirs_t),
                _ => {}
            }
            out.push((kind.to_string(), o, mine, v));
        }
        Ok(out)
    }

    fn set_time(&mut self, rel: &str, kind: &str, ms: i64) {
        let e = self.changed.entry(rel.to_string()).or_insert_with(|| Value::Object(Map::new()));
        if !e.is_object() {
            *e = Value::Object(Map::new());
        }
        if let Value::Object(o) = e {
            o.insert(kind.to_string(), Value::from(ms));
        }
    }

    /// Write every record file back (atomically, each).
    pub fn save(&self) -> Result<()> {
        for (k, m) in &self.maps {
            let p = state(&self.root, k);
            if m.is_empty() && !p.exists() {
                continue;
            }
            write_atomic(&p, &serde_json::to_vec_pretty(m)?)?;
        }
        write_atomic(&state(&self.root, CHANGED), &serde_json::to_vec_pretty(&self.changed)?)
    }
}

/// Drop every record of these photos (they are no longer in this library: freed after the main
/// library confirmed holding them). Each file is re-read just before it's written.
pub fn forget(root: &Path, rels: &[String]) -> Result<()> {
    for name in files() {
        let p = state(root, name);
        if !p.exists() {
            continue;
        }
        let mut map = read_map(&p);
        if rels.iter().filter(|r| map.remove(r.as_str()).is_some()).count() > 0 {
            write_atomic(&p, &serde_json::to_vec_pretty(&map)?)?;
        }
    }
    Ok(())
}

/// Move records from old paths to new ones in every record file (`moves`: old rel → new rel).
/// Returns the files that couldn't be written.
pub fn rekey(root: &Path, moved: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut errors = vec![];
    for name in files() {
        let p = state(root, name);
        let Ok(b) = std::fs::read(&p) else { continue };
        let Ok(map) = serde_json::from_slice::<Map<String, Value>>(&b) else { continue };
        let out: Map<String, Value> = map.into_iter().map(|(k, v)| (moved(&k).unwrap_or(k), v)).collect();
        if let Err(e) = write_atomic(&p, &serde_json::to_vec_pretty(&out).unwrap_or_default()) {
            errors.push(format!("{}: {e}", p.display()));
        }
    }
    errors
}

/// Every photo path any record file mentions.
pub fn keys(root: &Path) -> std::collections::BTreeSet<String> {
    files().flat_map(|n| read_map(&state(root, n)).into_iter().map(|(k, _)| k)).collect()
}

/// Kind names as people read them.
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "flags.json" => "flag",
        "ratings.json" => "stars",
        "labels.json" => "colour label",
        "keywords.json" => "keywords",
        "iptc.json" => "caption and IPTC",
        EDITS => "edit",
        _ => "record",
    }
}

/// The `xmp::Force` for kinds that were just changed (the change is newer than Lightroom's).
pub fn force_for<'a>(kinds: impl IntoIterator<Item = &'a str>) -> crate::xmp::Force {
    let mut f = crate::xmp::Force::default();
    for k in kinds {
        match k {
            "flags.json" => f.flag = true,
            "ratings.json" => f.rating = true,
            "labels.json" => f.label = true,
            "keywords.json" => f.keywords = true,
            "iptc.json" => f.iptc = true,
            EDITS => f.develop = true,
            _ => {}
        }
    }
    f
}

#[doc(hidden)]
pub fn touch_at_for_tests(root: &Path, rel: &str, kind: &str, ms: i64) -> Result<()> {
    touch_at(root, rel, kind, ms)
}

/// relpath → kind → ms (for display and tests).
pub fn changed(root: &Path) -> HashMap<String, BTreeMap<String, i64>> {
    serde_json::from_value(Value::Object(read_map(&state(root, CHANGED)))).unwrap_or_default()
}
