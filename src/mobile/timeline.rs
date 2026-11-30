//! The phone library's timeline: every shot of the photo and video libraries in one list, newest
//! first, as the phone's Library tab shows it (like Apple Photos or Google Photos), with picks only
//! as a filter the server applies.
//!
//! It is built from the libraries' catalogs ([`crate::catalog`]: one record per file, kept off the
//! drive) and the flags (`flags.json`), never by walking the library per request: an [`Index`] is
//! a sorted list of shots, newest first, with the picks as a second list of positions into it.
//! [`super::api::Api`] keeps one in memory, rebuilt when a flags file changes and refreshed from the
//! drive (incrementally, in the background) every few minutes while the phone is browsing.
//!
//! The phone lays the whole timeline out from [`Index::days`] (each day and how many shots it has),
//! so its scroll bar and month scrubber are right before a single picture loads, then asks for the
//! shots it scrolls to a page at a time: from the start of a day (`at=YYYY-MM-DD`) or after the last
//! one it has (`after=<cursor>`). A cursor is a position (shot time and id), never an offset, so a
//! page asked for after new photos arrive still continues where the last one ended. Every answer
//! carries the index's `version`; the phone lays out again when it changes.

use crate::catalog::{Catalog, Record};
use std::collections::HashMap;

/// A shot on the timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// `p` (photo library) or `v` (video library).
    pub lib: char,
    /// Its files, library-relative; the first is the one its marks and thumbnail are keyed by
    /// (the RAW, else the clip, else the JPEG: as [`crate::browse::make_shot`] picks).
    pub files: Vec<String>,
    /// Shot time, `YYYY-MM-DDTHH:MM:SS` (camera-local).
    pub taken: String,
    pub pick: bool,
}

impl Entry {
    /// The day it was taken, `YYYY-MM-DD` (`0000-00-00` when the time can't be read).
    pub fn day(&self) -> &str {
        self.taken.get(..10).filter(|d| d.as_bytes().get(4) == Some(&b'-')).unwrap_or("0000-00-00")
    }
    /// Unique within the index: library and first file.
    pub fn key(&self) -> String {
        format!("{}/{}", self.lib, self.files[0])
    }
    fn order(&self) -> (&str, &str) {
        (&self.taken, &self.files[0])
    }
}

/// Every shot, newest first, with the picks.
#[derive(Debug, Default)]
pub struct Index {
    pub entries: Vec<Entry>,
    /// Positions in `entries` of the picks, in the same order.
    pub picks: Vec<usize>,
    /// Changes whenever the list does (a new import, a pick made or taken back).
    pub version: String,
}

/// Where a page starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// The newest shot.
    Top,
    /// The newest shot taken on this day (`YYYY-MM-DD`) or before it.
    Day(String),
    /// The shot after this cursor's.
    After(String),
}

/// Pages hold this many shots unless asked for fewer, and never more than [`MAX_PAGE`].
pub const PAGE: usize = 120;
pub const MAX_PAGE: usize = 300;

/// The shots of each library's catalog, keyed by its library letter, with its flags.
pub fn build(libs: &[(char, &Catalog, &HashMap<String, String>)]) -> Index {
    let mut entries = vec![];
    for (lib, cat, flags) in libs {
        for (_, files) in cat.shots() {
            // A photo and a clip with one name are two shots (as the library shows them).
            let (clips, photos): (Vec<&Record>, Vec<&Record>) = files.into_iter().partition(|r| r.kind == "video");
            for group in [photos, clips] {
                if group.is_empty() {
                    continue;
                }
                let rank = |r: &&Record| match r.kind.as_str() {
                    "raw" => 0,
                    "video" => 1,
                    "jpeg" => 2,
                    _ => 3,
                };
                let mut group = group;
                group.sort_by_key(rank);
                let first = &group[0].rel;
                entries.push(Entry {
                    lib: *lib,
                    files: group.iter().map(|r| r.rel.clone()).collect(),
                    taken: group[0].taken.clone(),
                    pick: flags.get(first).is_some_and(|f| f == "pick"),
                });
            }
        }
    }
    entries.sort_by(|a, b| b.order().cmp(&a.order()));
    let picks = entries.iter().enumerate().filter(|(_, e)| e.pick).map(|(i, _)| i).collect();
    let mut h = blake3::Hasher::new();
    for e in &entries {
        h.update(e.key().as_bytes());
        h.update(if e.pick { b"\x01" } else { b"\x00" });
    }
    Index { entries, picks, version: h.finalize().to_hex()[..16].to_string() }
}

impl Index {
    /// The shots shown: all of them, or the picks only.
    fn view(&self, picks: bool) -> Vec<&Entry> {
        if picks { self.picks.iter().map(|&i| &self.entries[i]).collect() } else { self.entries.iter().collect() }
    }

    /// Each day with shots and how many, newest first (what the phone lays the timeline out from).
    pub fn days(&self, picks: bool) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = vec![];
        for e in self.view(picks) {
            match out.last_mut() {
                Some((d, n)) if d == e.day() => *n += 1,
                _ => out.push((e.day().to_string(), 1)),
            }
        }
        out
    }

    /// Up to `limit` shots from `start`, and the cursor after the last one (`None`: the end).
    pub fn page(&self, picks: bool, start: &Start, limit: usize) -> (Vec<&Entry>, Option<String>) {
        let view = self.view(picks);
        let from = match start {
            Start::Top => 0,
            Start::Day(d) => view.partition_point(|e| e.day() > d.as_str()),
            Start::After(c) => match decode(c) {
                Some((taken, first)) => view.partition_point(|e| e.order() >= (taken.as_str(), first.as_str())),
                None => view.len(),
            },
        };
        let limit = limit.clamp(1, MAX_PAGE);
        let page: Vec<&Entry> = view.iter().skip(from).take(limit).copied().collect();
        let next = (from + page.len() < view.len()).then(|| page.last().map(|e| encode(e))).flatten();
        (page, next)
    }
}

/// A cursor: the position of a shot (its time and first file), opaque to the phone.
pub fn encode(e: &Entry) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, format!("{}\n{}", e.taken, e.files[0]))
}

fn decode(c: &str) -> Option<(String, String)> {
    let b = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, c).ok()?;
    let s = String::from_utf8(b).ok()?;
    let (t, f) = s.split_once('\n')?;
    Some((t.to_string(), f.to_string()))
}

/// The day folder of a library file (its folder, or the folder above a numbered segment), as
/// [`crate::browse::days`] names days: for the Days tab's pick counts.
pub fn day_folder(rel: &str) -> &str {
    let dir = rel.rsplit_once('/').map_or("", |(d, _)| d);
    match dir.rsplit_once('/') {
        Some((parent, last)) if crate::segments::Segment::parse(last).is_some() => parent,
        _ => dir,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(rel: &str, kind: &str, taken: &str) -> Record {
        Record {
            rel: rel.into(),
            size: 1,
            mtime: 1,
            kind: kind.into(),
            taken: taken.into(),
            camera: None,
            lens: None,
            focal: None,
            gps: None,
            side: None,
        }
    }

    fn catalog(recs: Vec<Record>) -> Catalog {
        Catalog { files: recs.into_iter().map(|r| (r.rel.clone(), r)).collect(), ..Default::default() }
    }

    fn sample() -> Index {
        let photos = catalog(vec![
            rec("2026/2026-11-08 Fiesta/DSC00001.ARW", "raw", "2026-11-08T20:00:00"),
            rec("2026/2026-11-08 Fiesta/DSC00001.JPG", "jpeg", "2026-11-08T20:00:00"),
            rec("2026/2026-11-08 Fiesta/DSC00002.JPG", "jpeg", "2026-11-08T20:00:05"),
            rec("2026/2026-11-08 Fiesta/01 Ceremony/DSC00003.JPG", "jpeg", "2026-11-08T21:00:00"),
            rec("2026/2026-10-01/IMG_1.JPG", "jpeg", "2026-10-01T09:00:00"),
            rec("2025/2025-12-31/IMG_9.JPG", "jpeg", "2025-12-31T23:59:59"),
        ]);
        let videos = catalog(vec![rec("2026/2026-11-08/C0001.MP4", "video", "2026-11-08T20:30:00")]);
        let flags: HashMap<String, String> = [
            ("2026/2026-11-08 Fiesta/DSC00001.ARW".to_string(), "pick".to_string()),
            ("2026/2026-11-08 Fiesta/DSC00001.JPG".to_string(), "reject".to_string()),
            ("2025/2025-12-31/IMG_9.JPG".to_string(), "pick".to_string()),
        ]
        .into();
        let none = HashMap::new();
        build(&[('p', &photos, &flags), ('v', &videos, &none)])
    }

    #[test]
    fn newest_first_across_libraries_one_entry_per_shot() {
        let i = sample();
        let names: Vec<&str> = i.entries.iter().map(|e| e.files[0].rsplit('/').next().unwrap()).collect();
        assert_eq!(names, ["DSC00003.JPG", "C0001.MP4", "DSC00002.JPG", "DSC00001.ARW", "IMG_1.JPG", "IMG_9.JPG"]);
        let pair = i.entries.iter().find(|e| e.files[0].ends_with("DSC00001.ARW")).unwrap();
        assert_eq!(pair.files.len(), 2, "RAW and JPEG twin are one shot, keyed by the RAW");
        assert!(pair.pick, "the flag is the RAW's");
        assert_eq!(i.entries[1].lib, 'v');
    }

    #[test]
    fn days_count_all_or_picks() {
        let i = sample();
        assert_eq!(i.days(false), [("2026-11-08".into(), 4), ("2026-10-01".into(), 1), ("2025-12-31".into(), 1)]);
        assert_eq!(i.days(true), [("2026-11-08".into(), 1), ("2025-12-31".into(), 1)]);
    }

    #[test]
    fn pages_follow_cursors_and_start_at_days() {
        let i = sample();
        let (p, next) = i.page(false, &Start::Top, 4);
        assert_eq!(p.len(), 4);
        let (p2, end) = i.page(false, &Start::After(next.clone().unwrap()), 4);
        assert_eq!(p2.iter().map(|e| e.day()).collect::<Vec<_>>(), ["2026-10-01", "2025-12-31"]);
        assert_eq!(end, None, "no cursor after the last page");
        // A day with nothing on it starts at the next older one.
        let (p, _) = i.page(false, &Start::Day("2026-10-15".into()), 10);
        assert_eq!(p[0].day(), "2026-10-01");
        // Picks only: the server filters, the cursor moves through picks.
        let (p, next) = i.page(true, &Start::Top, 1);
        assert!(p[0].files[0].ends_with("DSC00001.ARW"));
        let (p, end) = i.page(true, &Start::After(next.unwrap()), 1);
        assert!(p[0].files[0].ends_with("IMG_9.JPG"));
        assert_eq!(end, None);
        // A cursor still continues after new shots arrive above it (a position, not an offset).
        let (_, c) = i.page(false, &Start::Top, 2);
        let mut more = sample();
        more.entries.insert(0, Entry { lib: 'p', files: vec!["2026/x/NEW.JPG".into()], taken: "2026-11-30T10:00:00".into(), pick: false });
        let (p, _) = more.page(false, &Start::After(c.unwrap()), 1);
        assert!(p[0].files[0].ends_with("DSC00002.JPG"));
        // Nonsense cursors are the end, never a panic; limits are clamped.
        assert!(i.page(false, &Start::After("!!".into()), 10).0.is_empty());
        assert_eq!(i.page(false, &Start::Top, 0).0.len(), 1);
    }

    #[test]
    fn version_changes_with_picks_and_shots() {
        let a = sample();
        let photos = catalog(vec![rec("2026/a/IMG_1.JPG", "jpeg", "2026-01-01T00:00:00")]);
        let none = HashMap::new();
        let pick: HashMap<String, String> = [("2026/a/IMG_1.JPG".to_string(), "pick".to_string())].into();
        let b = build(&[('p', &photos, &none)]);
        let c = build(&[('p', &photos, &pick)]);
        assert_ne!(a.version, b.version);
        assert_ne!(b.version, c.version);
        assert_eq!(b.version, build(&[('p', &photos, &none)]).version);
    }

    #[test]
    fn day_folders_skip_segments() {
        assert_eq!(day_folder("2026/2026-11-08 Fiesta/01 Ceremony/DSC00003.JPG"), "2026/2026-11-08 Fiesta");
        assert_eq!(day_folder("2026/2026-11-08 Fiesta/DSC00001.ARW"), "2026/2026-11-08 Fiesta");
    }
}
