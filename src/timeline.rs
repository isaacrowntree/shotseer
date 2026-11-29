//! One timeline across camera bodies (E-A7): a second body or a second shooter whose clock
//! disagrees is lined up from one moment seen by both. Each body's offset (milliseconds to add to
//! its shot times) is kept in `<library>/.siftshot/clocks.json`, by the body's name
//! ([`crate::media::Meta::body`]: make, model, serial). The library's day lists, bursts and culling
//! then use the corrected times; files and their EXIF are never changed.
//!
//! The offsets belong to the bodies, not to any photo (declared in `photo_state::NOT_PER_PHOTO`).

use crate::library::STATE_DIR;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FILE: &str = "clocks.json";

pub fn path(lib: &Path) -> PathBuf {
    lib.join(STATE_DIR).join(FILE)
}

/// Every body's offset in milliseconds (bodies not listed: 0).
pub type Offsets = BTreeMap<String, i64>;

pub fn load(lib: &Path) -> Offsets {
    std::fs::read(path(lib)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(lib: &Path, o: &Offsets) -> Result<()> {
    std::fs::create_dir_all(lib.join(STATE_DIR))?;
    crate::photo_state::save(&path(lib), &serde_json::to_vec_pretty(o)?)
}

/// A shot time in milliseconds since the epoch (camera-local wall clock), with its sub-seconds.
pub fn millis(taken: chrono::NaiveDateTime, subsec_ms: Option<u32>) -> i64 {
    taken.and_utc().timestamp_millis() + subsec_ms.unwrap_or(0) as i64
}

/// `item`'s time on the library's timeline.
pub fn corrected(item: &crate::media::Item, o: &Offsets) -> i64 {
    millis(item.taken, item.subsec_ms) + item.body.as_ref().and_then(|b| o.get(b)).copied().unwrap_or(0)
}

/// What [`line_up`] did.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
pub struct LinedUp {
    /// The body whose clock moved.
    pub body: String,
    /// Its offset now (ms, added to its times; f64 on the wire).
    pub offset_ms: f64,
    /// The body it was lined up with.
    pub with: String,
    /// Its offset before (ms; None: it had none), for Undo ([`restore`]).
    pub before_ms: Option<f64>,
}

/// `reference` and `other` show the same moment: move `other`'s body clock so both read the same
/// time. The reference body's own offset stays (so several bodies can be lined up to one).
pub fn line_up(lib: &Path, reference: &Path, other: &Path) -> Result<LinedUp> {
    let (l, o) = work_out(lib, reference, other)?;
    save(lib, &o)?;
    Ok(l)
}

/// What [`line_up`] would do, changing nothing.
pub fn line_up_preview(lib: &Path, reference: &Path, other: &Path) -> Result<LinedUp> {
    work_out(lib, reference, other).map(|(l, _)| l)
}

/// The line-up and the offsets it leaves.
fn work_out(lib: &Path, reference: &Path, other: &Path) -> Result<(LinedUp, Offsets)> {
    let item = |p: &Path| crate::media::Item::from_path(p).with_context(|| format!("{} isn't a photo", p.display()));
    let (a, b) = (item(reference)?, item(other)?);
    let body = |i: &crate::media::Item| i.body.clone().with_context(|| format!("{} doesn't say which camera took it", i.path.display()));
    let (ba, bb) = (body(&a)?, body(&b)?);
    anyhow::ensure!(ba != bb, "Both photos are from the same camera ({ba}): pick one from each.");
    let mut o = load(lib);
    let want = corrected(&a, &o);
    let raw = millis(b.taken, b.subsec_ms);
    let off = want - raw;
    let before = o.get(&bb).map(|b| *b as f64);
    o.entry(ba.clone()).or_insert(0);
    o.insert(bb.clone(), off);
    Ok((LinedUp { body: bb, offset_ms: off as f64, with: ba, before_ms: before }, o))
}

/// Put one body's offset back as it was (Undo of a [`line_up`]): `offset` None forgets it.
pub fn restore(lib: &Path, body: &str, offset: Option<i64>) -> Result<()> {
    let mut o = load(lib);
    match offset {
        Some(v) => o.insert(body.to_string(), v),
        None => o.remove(body),
    };
    save(lib, &o)
}

/// Forget every body's offset.
pub fn reset(lib: &Path) -> Result<()> {
    save(lib, &Offsets::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Exif, photo_in, picture};

    #[test]
    fn a_second_body_is_lined_up_from_one_moment_and_the_day_interleaves() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        crate::library::library_id(root).unwrap();
        let day = root.join("2026/2026-11-08");
        // Body A is right; body B's clock is 1 h 3 min 20.5 s slow.
        let a = |n: &str, t: &str, ms: u32| photo_in(&day, n, &picture(1, 64, 48), &Exif::at(t).ms(ms).body("ILCE-7M5", "111"));
        let b = |n: &str, t: &str, ms: u32| photo_in(&day, n, &picture(2, 64, 48), &Exif::at(t).ms(ms).body("ILCE-7M4", "222"));
        a("A001", "2026:11:08 14:00:00", 0);
        a("A002", "2026:11:08 14:05:00", 0); // the kiss, from A
        a("A003", "2026:11:08 14:10:00", 0);
        b("B001", "2026:11:08 13:01:39", 500); // the kiss, from B (B is 1:03:20.5 slow)
        b("B002", "2026:11:08 13:04:00", 0); // 14:07:20.5 really
        let names = || crate::browse::shots_in(&day).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(), ["B001", "B002", "A001", "A002", "A003"], "before: B's slow clock puts its shots first");
        let l = line_up(root, &day.join("A002.ARW"), &day.join("B001.ARW")).unwrap();
        assert_eq!(l.body, "SONY ILCE-7M4 #222");
        assert_eq!(l.offset_ms, 3_800_500.0);
        assert_eq!(names(), ["A001", "B001", "A002", "B002", "A003"], "after: one timeline (B001 and A002 are the same moment)");
        assert_eq!(l.before_ms, None, "B had no offset before");
        // Undo puts B's clock back; lining up again from a second moment remembers the first.
        restore(root, &l.body, l.before_ms.map(|v| v as i64)).unwrap();
        assert_eq!(names()[0], "B001", "undone: B's slow clock again");
        let l = line_up(root, &day.join("A002.ARW"), &day.join("B001.ARW")).unwrap();
        let again = line_up(root, &day.join("A003.ARW"), &day.join("B002.ARW")).unwrap();
        assert_eq!(again.before_ms, Some(l.offset_ms));
        restore(root, &again.body, again.before_ms.map(|v| v as i64)).unwrap();
        // The same moment from both bodies is one burst now.
        let shots = crate::browse::shots_in(&day);
        let stack = |n: &str| shots.iter().find(|s| s.name == n).unwrap().stack.clone().map(|s| s.id);
        assert!(
            stack("A002").is_some() && stack("A002") == stack("B001"),
            "{:?}",
            shots.iter().map(|s| (&s.name, &s.stack)).collect::<Vec<_>>()
        );
        reset(root).unwrap();
        assert_eq!(names()[0], "B001");
        assert!(line_up(root, &day.join("A001.ARW"), &day.join("A002.ARW")).is_err(), "two photos of one body can't line it up");
    }
}
