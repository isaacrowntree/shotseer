//! What the UI shows, worked out without a UI: cards (one or several), files folded into shots
//! (RAW + JPEG twins, clip + XML), the import preview (what goes where, what's new), and the
//! library's days. The desktop app serialises these as they are.

use crate::card;
use crate::config::Settings;
use crate::media::{Item, Kind};
use crate::plan::{Plan, Skip, Stream};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, specta::Type)]
pub struct CardInfo {
    pub root: String,
    pub label: String,
}

/// Several cards imported together travel as one "root": their paths joined with '|'
/// (a character no Windows or macOS path can contain).
pub const MULTI: char = '|';

pub fn roots_of(root: &Path) -> Vec<PathBuf> {
    root.to_string_lossy().split(MULTI).filter(|s| !s.is_empty()).map(PathBuf::from).collect()
}

pub fn card_info(p: &Path) -> CardInfo {
    let s = p.display().to_string();
    let drive = |r: &Path| r.display().to_string().trim_end_matches(['\\', '/']).to_string();
    let roots = roots_of(p);
    let label = if roots.len() > 1 {
        format!(
            "{} cards: {}",
            roots.len(),
            roots.iter().map(|r| format!("{} {}", card::card_brand(r), drive(r))).collect::<Vec<_>>().join(" + ")
        )
    } else {
        format!("{} card {}", card::card_brand(p), drive(p))
    };
    CardInfo { label, root: s }
}

#[derive(Serialize, Clone, specta::Type)]
pub struct FileDto {
    pub path: String,
    pub name: String,
    pub kind: &'static str,
    pub size: u64,
}

/// The values of [`Shot::kind`], for the UI's types (the field stays a string).
#[derive(Serialize, specta::Type)]
pub enum ShotKind {
    #[serde(rename = "raw")]
    Raw,
    #[serde(rename = "raw+jpeg")]
    RawJpeg,
    #[serde(rename = "jpeg")]
    Jpeg,
    #[serde(rename = "video")]
    Video,
}

#[derive(Serialize, Clone, specta::Type)]
pub struct Shot {
    pub id: String,
    pub name: String,
    pub taken: String,
    /// "raw" | "raw+jpeg" | "jpeg" | "video"
    #[specta(type = ShotKind)]
    pub kind: String,
    #[specta(type = crate::sync::Stream)]
    pub stream: &'static str,
    pub files: Vec<FileDto>,
    /// File to make the thumbnail from (RAW > JPEG > video).
    pub thumb: String,
    /// File to view full size (JPEG twin if present, else the RAW / video).
    pub view: String,
    pub size: u64,
    /// Display aspect ratio guess (refined by the UI once the preview loads).
    pub aspect: f32,
    /// Import view: "new" | "imported" | "duplicate" | "off"
    pub status: String,
    /// Import view: where it will land, relative to its library.
    pub target: Option<String>,
    /// Import view: files / bytes this shot adds (respects RAW-only, sidecars, dedupe).
    pub new_files: usize,
    pub new_bytes: u64,
    /// Library view: the segment of its day this shot is in (`None`: the day folder itself).
    pub segment: Option<crate::segments::Segment>,
    /// Library view: your flag, "pick" | "reject" (`None`: unflagged). Marks travel with the shot (ADR
    /// 0010), so every view can show and change them without waiting for an analysis. They are stored
    /// for the file in `thumb` (the RAW, else the JPEG; the clip).
    pub flag: Option<String>,
    /// Library view: your stars, 0 (none) to 5.
    pub rating: u8,
    /// Library view: your colour label, "Red" | "Yellow" | "Green" | "Blue" | "Purple".
    pub label: Option<String>,
    /// Library view: you have exported this shot before.
    pub exported: bool,
}

#[derive(Serialize, specta::Type)]
pub struct DayGroup {
    /// YYYY-MM-DD (after the day-start rollover)
    pub day: String,
    pub label: String,
    pub shots: Vec<Shot>,
    /// Photo folder this day lands in (relative), and whether it already exists.
    pub folder: Option<String>,
    pub folder_exists: bool,
    /// Video folder this day lands in (relative to the video library), if the day has new clips.
    pub video_folder: Option<String>,
    pub video_folder_exists: bool,
}

#[derive(Serialize, specta::Type)]
#[serde(rename = "StreamSum")]
pub struct StreamDto {
    pub found: usize,
    pub new_files: usize,
    pub new_bytes: u64,
    pub skipped: usize,
    pub dest: Option<String>,
    pub free_bytes: Option<u64>,
    pub backup: Option<String>,
    pub backup_free_bytes: Option<u64>,
    pub fits: bool,
    pub days: Vec<String>,
}

#[derive(Serialize, specta::Type)]
pub struct ImportPreview {
    pub card: CardInfo,
    /// Could the card be formatted now (everything on it already in the library)?
    pub verdict: Verdict,
    pub days: Vec<DayGroup>,
    pub photos: StreamDto,
    pub videos: StreamDto,
    pub new_shots: usize,
    pub total_shots: usize,
}

pub fn kind_str(k: Kind) -> &'static str {
    match k {
        Kind::Raw => "raw",
        Kind::Jpeg => "jpeg",
        Kind::Video => "video",
        Kind::Sidecar => "xml",
        Kind::Xmp => "xmp",
        Kind::Rendered => "image",
    }
}

/// Fold files into shots (RAW + JPEG twins, clip + XML). Photos and clips never share a shot: a
/// Live Photo's HEIC and MOV are two, each going to its own library.
pub fn shots_from(items: &[Item]) -> Vec<(String, Vec<&Item>)> {
    let mut groups: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
    for i in items {
        groups.entry(i.shot_id()).or_default().push(i);
    }
    let mut v: Vec<_> = groups.into_iter().collect();
    v.sort_by(|a, b| a.1[0].taken.cmp(&b.1[0].taken).then(a.0.cmp(&b.0)));
    v
}

pub fn make_shot(id: &str, files: &[&Item]) -> Shot {
    let has = |k: Kind| files.iter().find(|f| f.kind == k);
    let raw = has(Kind::Raw);
    let jpg = has(Kind::Jpeg);
    let vid = has(Kind::Video);
    let primary = raw.or(vid).or(jpg).copied().unwrap_or(files[0]);
    let kind = match (raw, jpg, vid) {
        (_, _, Some(_)) => "video",
        (Some(_), Some(_), _) => "raw+jpeg",
        (Some(_), None, _) => "raw",
        _ => "jpeg",
    };
    let view = if vid.is_some() { primary } else { jpg.or(raw).copied().unwrap_or(primary) };
    Shot {
        id: id.to_string(),
        name: Path::new(&primary.name).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        taken: primary.taken.format("%Y-%m-%dT%H:%M:%S").to_string(),
        kind: kind.into(),
        stream: if vid.is_some() { "videos" } else { "photos" },
        files: files
            .iter()
            .map(|f| FileDto { path: f.path.display().to_string(), name: f.name.clone(), kind: kind_str(f.kind), size: f.size })
            .collect(),
        thumb: primary.path.display().to_string(),
        view: view.path.display().to_string(),
        size: files.iter().map(|f| f.size).sum(),
        aspect: if vid.is_some() {
            16.0 / 9.0
        } else if (5..=8).contains(&primary.orientation) {
            2.0 / 3.0
        } else {
            3.0 / 2.0
        },
        status: String::new(),
        target: None,
        new_files: 0,
        new_bytes: 0,
        segment: None,
        flag: None,
        rating: 0,
        label: None,
        exported: false,
    }
}

pub fn day_label(day: chrono::NaiveDate) -> String {
    day.format("%a %-d %b %Y").to_string()
}

pub fn preview_from(root: &Path, items: &[Item], plan: &Plan, settings: &Settings) -> ImportPreview {
    let mut status: HashMap<&Path, (String, Option<String>)> = HashMap::new();
    let mut folder_exists: HashMap<String, bool> = HashMap::new();
    let roots: HashMap<Stream, PathBuf> = [(Stream::Photos, settings.photos.dest.clone()), (Stream::Videos, settings.videos.dest.clone())]
        .into_iter()
        .filter_map(|(s, d)| d.map(|d| (s, d)))
        .collect();
    for c in &plan.copies {
        let rel = c
            .target
            .parent()
            .and_then(|p| roots.get(&c.stream).and_then(|r| p.strip_prefix(r).ok()))
            .map(|p| p.to_string_lossy().replace('\\', "/"));
        if let Some(r) = &rel {
            folder_exists.entry(r.clone()).or_insert_with(|| c.target.parent().is_some_and(Path::is_dir));
        }
        status.insert(c.item.path.as_path(), ("new".into(), rel));
    }
    for (i, s) in &plan.skipped {
        let st = match s {
            Skip::AlreadyImported => "imported",
            Skip::Duplicate(_) => "duplicate",
            Skip::CompanionOff => "companion",
            Skip::StreamOff | Skip::NotSelected => "off",
        };
        status.insert(i.path.as_path(), (st.into(), None));
    }
    let mut days: BTreeMap<chrono::NaiveDate, Vec<Shot>> = BTreeMap::new();
    let mut new_shots = 0;
    let shots = shots_from(items);
    let total = shots.len();
    for (id, files) in &shots {
        let mut shot = make_shot(id, files);
        // A shot is "new" if any of its files will be copied; otherwise the primary file's reason.
        let mut st = "off".to_string();
        let mut target = None;
        for f in files {
            if let Some((s, _)) = status.get(f.path.as_path())
                && s == "new"
            {
                shot.new_files += 1;
                shot.new_bytes += f.size;
            }
        }
        for f in files {
            if let Some((s, t)) = status.get(f.path.as_path()) {
                if s == "new" {
                    st = "new".into();
                    target = t.clone();
                    break;
                }
                if (st == "off" || s == "imported" || s == "duplicate") && s != "companion" {
                    st = s.clone();
                }
            }
        }
        if st == "new" {
            new_shots += 1;
        }
        shot.status = st;
        shot.target = target;
        let day = (files[0].taken - chrono::Duration::hours(settings.day_starts_at_hour as i64)).date();
        days.entry(day).or_default().push(shot);
    }
    let stream = |s: Stream| {
        let sum = plan.summary.get(&s).cloned().unwrap_or_default();
        StreamDto {
            found: sum.found,
            new_files: sum.new_files,
            new_bytes: sum.new_bytes,
            skipped: sum.skipped,
            dest: sum.dest.as_ref().map(|d| d.display().to_string()),
            free_bytes: sum.free_bytes,
            backup: sum.backup.as_ref().map(|d| d.display().to_string()),
            backup_free_bytes: sum.backup_free_bytes,
            fits: sum.fits(),
            days: sum.days.clone(),
        }
    };
    ImportPreview {
        card: card_info(root),
        days: days
            .into_iter()
            .map(|(d, shots)| {
                let folder = shots.iter().find(|s| s.stream == "photos").and_then(|s| s.target.clone());
                let video_folder = shots.iter().find(|s| s.stream == "videos").and_then(|s| s.target.clone());
                let exists = |f: &Option<String>| f.as_ref().and_then(|f| folder_exists.get(f)).copied().unwrap_or(false);
                let (fe, vfe) = (exists(&folder), exists(&video_folder));
                DayGroup {
                    day: d.format("%Y-%m-%d").to_string(),
                    label: day_label(d),
                    shots,
                    folder,
                    folder_exists: fe,
                    video_folder,
                    video_folder_exists: vfe,
                }
            })
            .collect(),
        photos: stream(Stream::Photos),
        videos: stream(Stream::Videos),
        new_shots,
        total_shots: total,
        verdict: verdict(&plan.skipped, &plan.copies, &[], false),
    }
}

/// Is the card safe to format, and if not, what's only on it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, specta::Type)]
pub struct Verdict {
    /// Every photo and clip on the card is in the library (and on its backup drive, when one is set).
    pub safe: bool,
    /// One line: "Safe to format: every photo and clip is in your library." / "Not safe to format:
    /// 1 photo not ticked, 3 clips not backed up."
    pub text: String,
}

/// Count shots (a photo with its JPEG twin, or a clip) in words: "3 photos", "1 clip", "2 photos and 1 clip".
fn shots_in_words<'a>(items: impl IntoIterator<Item = &'a Item>) -> String {
    let mut photos = std::collections::HashSet::new();
    let mut clips = std::collections::HashSet::new();
    for i in items {
        match Stream::of(i.kind) {
            Stream::Photos => photos.insert(i.shot_id()),
            Stream::Videos => clips.insert(i.shot_id()),
        };
    }
    let n = |k: usize, one: &str, many: &str| format!("{} {}", crate::plan::thousands(k), if k == 1 { one } else { many });
    match (photos.len(), clips.len()) {
        (p, 0) => n(p, "photo", "photos"),
        (0, c) => n(c, "clip", "clips"),
        (p, c) => format!("{} and {}", n(p, "photo", "photos"), n(c, "clip", "clips")),
    }
}

/// The format verdict for a card: from what the plan left out (`skipped`), what's still to copy or
/// was never reached (`pending`: before an import, its new files; after one, the files a cancel
/// or stop left), and what failed. `after` = after an import (wording: "not copied" rather than
/// "not imported yet").
pub fn verdict(skipped: &[(Item, Skip)], pending: &[crate::plan::Copy], failures: &[crate::plan::Failure], after: bool) -> Verdict {
    use crate::plan::Stage;
    let mut reasons: Vec<String> = vec![];
    let mut add = |items: Vec<&Item>, what: &str| {
        if !items.is_empty() {
            reasons.push(format!("{} {what}", shots_in_words(items)));
        }
    };
    add(failures.iter().filter(|f| f.stage == Stage::NotCopied).map(|f| &f.item).collect(), "failed to copy");
    add(pending.iter().filter(|c| !c.backup_only).map(|c| &c.item).collect(), if after { "not copied" } else { "not imported yet" });
    add(skipped.iter().filter(|(_, s)| *s == Skip::NotSelected).map(|(i, _)| i).collect(), "not ticked");
    for (stream, name) in [(Stream::Photos, "Photos"), (Stream::Videos, "Videos")] {
        let off: Vec<&Item> =
            skipped.iter().filter(|(i, s)| *s == Skip::StreamOff && Stream::of(i.kind) == stream).map(|(i, _)| i).collect();
        add(off, &format!("not imported ({name} is off)"));
    }
    let backups: Vec<&Item> = failures
        .iter()
        .filter(|f| f.stage == Stage::BackupFailed)
        .map(|f| &f.item)
        .chain(pending.iter().filter(|c| c.backup_only).map(|c| &c.item))
        .collect();
    add(backups, "not backed up");
    // Companions are files, not shots: count them as files of their kind.
    let companions = |k: Kind| skipped.iter().filter(|(i, s)| *s == Skip::CompanionOff && i.kind == k).count();
    let (jpegs, xmls) = (companions(Kind::Jpeg), companions(Kind::Sidecar));
    if jpegs > 0 {
        let n = crate::plan::thousands(jpegs);
        reasons.push(if jpegs == 1 {
            format!("{n} JPEG twin left on the card (RAW only)")
        } else {
            format!("{n} JPEG twins left on the card (RAW only)")
        });
    }
    if xmls > 0 {
        let n = crate::plan::thousands(xmls);
        reasons.push(if xmls == 1 {
            format!("{n} clip XML file left on the card")
        } else {
            format!("{n} clip XML files left on the card")
        });
    }
    if reasons.is_empty() {
        Verdict { safe: true, text: "Safe to format: every photo and clip is in your library.".into() }
    } else {
        Verdict { safe: false, text: format!("Not safe to format: {}.", reasons.join(", ")) }
    }
}

#[derive(Serialize, specta::Type)]
#[serde(rename = "LibDay")]
pub struct Day {
    /// Folder name, e.g. "2026-11-08 Fiesta del Sol"
    pub name: String,
    /// Path relative to the library root.
    pub rel: String,
    pub path: String,
    pub year: String,
    pub shots: usize,
    pub cover: Option<String>,
}

/// Every day folder in a library (up to `year/month/day` deep), newest first, with a cover shot.
pub fn days(root: &Path) -> Vec<Day> {
    if !root.is_dir() {
        return vec![];
    }
    let mut out = vec![];
    let walker = walkdir::WalkDir::new(root).min_depth(1).max_depth(3).into_iter().filter_entry(|e| {
        let n = e.file_name().to_string_lossy();
        !n.starts_with('.') && !crate::library::skip_dir(e)
    });
    for e in walker.flatten().filter(|e| e.file_type().is_dir() && !crate::segments::is_segment_dir(e.path())) {
        // A day's files: its own and its segments'.
        let mut entries: Vec<std::fs::DirEntry> = match std::fs::read_dir(e.path()) {
            Ok(rd) => rd.flatten().collect(),
            Err(_) => continue,
        };
        for (_, seg) in crate::segments::list(e.path()) {
            entries.extend(std::fs::read_dir(seg).into_iter().flatten().flatten());
        }
        let mut stems = std::collections::BTreeSet::new();
        let mut best: Vec<(u8, PathBuf)> = vec![];
        for f in entries {
            let p = f.path();
            let Some(k) = crate::media::classify(&p) else { continue };
            if matches!(k, Kind::Sidecar | Kind::Xmp) {
                continue;
            }
            stems.insert(p.with_extension("").to_string_lossy().to_lowercase()); // per folder: segments may reuse a name
            let rank = match k {
                Kind::Jpeg => 3,
                Kind::Raw => 2,
                _ => 1,
            };
            best.push((rank, p));
        }
        if stems.is_empty() {
            continue;
        }
        // Cover: the middle shot of the day (first frames are often tests or black fade-ins).
        let top = best.iter().map(|(r, _)| *r).max().unwrap_or(0);
        let mut pool: Vec<PathBuf> = best.into_iter().filter(|(r, _)| *r == top).map(|(_, p)| p).collect();
        pool.sort();
        let cover = pool.get(pool.len() / 2).cloned();
        let rel = e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        let year = rel.split('/').next().filter(|y| y.len() == 4 && y.chars().all(|c| c.is_ascii_digit())).unwrap_or("Other").to_string();
        out.push(Day {
            name: e.file_name().to_string_lossy().into_owned(),
            rel,
            path: e.path().display().to_string(),
            year,
            shots: stems.len(),
            cover: cover.map(|p| p.display().to_string()),
        });
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
    out
}

/// The files of a library day: the day folder and its segments (see `segments`).
pub fn day_items(dir: &Path) -> Vec<Item> {
    let mut items = card::scan_with(dir, false);
    for (_, seg) in crate::segments::list(dir) {
        items.extend(card::scan_with(&seg, false));
    }
    items.sort_by(|a, b| a.taken.cmp(&b.taken).then(a.name.cmp(&b.name)));
    items
}

/// The shots in one library day, each with the segment it's in and your marks (flag, stars, label).
pub fn shots_in(dir: &Path) -> Vec<Shot> {
    let items = day_items(dir);
    let mut shots: Vec<Shot> = shots_from(&items)
        .iter()
        .map(|(id, files)| {
            let mut shot = make_shot(id, files);
            shot.segment = files[0]
                .path
                .parent()
                .filter(|p| *p != dir)
                .and_then(|p| p.file_name())
                .and_then(|n| crate::segments::Segment::parse(&n.to_string_lossy()));
            shot
        })
        .collect();
    fill_marks(&mut shots);
    shots
}

/// Fill in your marks (flag, stars, label, exported) from each shot's library, for shots made
/// from library files (a day, search results). Shots outside a library keep none.
pub fn fill_marks(shots: &mut [Shot]) {
    type Marks = (HashMap<String, String>, HashMap<String, u8>, HashMap<String, String>, std::collections::HashSet<String>);
    let mut libs: HashMap<PathBuf, Option<(PathBuf, Marks)>> = HashMap::new();
    for shot in shots {
        let file = Path::new(&shot.thumb);
        let Some(dir) = file.parent() else { continue };
        let lib = libs.entry(dir.to_path_buf()).or_insert_with(|| {
            let root = crate::library::root_of(file)?;
            let m = (
                crate::library::load_flags(&root),
                crate::library::load_ratings(&root),
                crate::library::load_labels(&root),
                crate::picks::exported_originals(&root),
            );
            Some((root, m))
        });
        let Some((root, (flags, ratings, labels, exported))) = lib else { continue };
        let Ok(rel) = file.strip_prefix(&*root) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        shot.flag = flags.get(&rel).cloned();
        shot.rating = ratings.get(&rel).copied().unwrap_or(0);
        shot.label = labels.get(&rel).cloned();
        shot.exported = exported.contains(&rel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shots_in_carries_marks() {
        // A library day with two photo pairs and a clip; marks set the way the app sets them.
        let tmp = tempfile::tempdir().unwrap();
        let card = crate::testkit::Card::new(&tmp.path().join("card"));
        card.photo("DSC00001", "2026:11:08 10:00:00", 1, (320, 200), 1);
        card.photo("DSC00002", "2026:11:08 10:05:00", 2, (320, 200), 1);
        let lib = tmp.path().join("Photos");
        let day = lib.join("2026").join("2026-11-08");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        for e in std::fs::read_dir(tmp.path().join("card/DCIM/100MSDCF")).unwrap().flatten() {
            std::fs::copy(e.path(), day.join(e.file_name())).unwrap();
        }
        std::fs::write(day.join("C0001.MP4"), b"clip").unwrap();
        crate::library::set_flag(&day.join("DSC00001.ARW"), Some("pick")).unwrap();
        crate::library::set_rating(&day.join("DSC00001.ARW"), 3).unwrap();
        crate::library::set_label(&day.join("DSC00002.ARW"), Some("Yellow")).unwrap();
        crate::library::set_rating(&day.join("C0001.MP4"), 4).unwrap(); // clips are rated too (R19)
        let shots = shots_in(&day);
        let by = |n: &str| shots.iter().find(|s| s.name == n).unwrap_or_else(|| panic!("{n} in the day"));
        let a = by("DSC00001");
        assert_eq!((a.flag.as_deref(), a.rating, a.label.as_deref()), (Some("pick"), 3, None));
        let b = by("DSC00002");
        assert_eq!((b.flag.as_deref(), b.rating, b.label.as_deref()), (None, 0, Some("Yellow")));
        assert_eq!(by("C0001").rating, 4);
        assert!(shots.iter().all(|s| !s.exported));
        // Outside a library: no marks, no error.
        let loose = tmp.path().join("loose");
        std::fs::create_dir_all(&loose).unwrap();
        std::fs::copy(day.join("DSC00001.ARW"), loose.join("DSC00001.ARW")).unwrap();
        assert!(shots_in(&loose).iter().all(|s| s.flag.is_none() && s.rating == 0));
    }
}

#[cfg(test)]
mod verdict_tests {
    use super::*;
    use crate::plan::{PlanOptions, Stage};
    use crate::testkit::Card;

    fn settings(t: &Path) -> Settings {
        let mut s = Settings::default();
        s.photos.dest = Some(t.join("Photos"));
        s.videos.dest = Some(t.join("Videos"));
        s.videos.enabled = true;
        s
    }

    fn card(t: &Path) -> Card {
        let c = Card::new(&t.join("card"));
        c.shot("DSC00001", "2026:11:08 12:00:00", true, "a")
            .shot("DSC00002", "2026:11:08 12:00:05", true, "b")
            .shot("DSC00003", "2026:11:08 12:00:09", false, "c")
            .clip("C0001", "2026-11-08T13:00:00+10:00", "v");
        c
    }

    fn preview(c: &Card, s: &Settings) -> Verdict {
        let items = card::scan(&c.root);
        let plan = crate::plan::build_from_items(&c.root, items.clone(), &PlanOptions::from_settings(s)).unwrap();
        preview_from(&c.root, &items, &plan, s).verdict
    }

    fn import(c: &Card, opts: PlanOptions) -> crate::plan::Outcome {
        let out = crate::plan::execute(crate::plan::build(&c.root, &opts).unwrap(), &Default::default());
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        out
    }

    fn after(out: &crate::plan::Outcome) -> Verdict {
        verdict(&out.skipped, &out.untried, &out.failures, true)
    }

    #[test]
    fn safe_only_when_everything_is_in_the_library() {
        let t = tempfile::tempdir().unwrap();
        let (c, s) = (card(t.path()), settings(t.path()));
        assert_eq!(preview(&c, &s).text, "Not safe to format: 3 photos and 1 clip not imported yet.");
        let out = import(&c, PlanOptions::from_settings(&s));
        assert_eq!(after(&out), Verdict { safe: true, text: "Safe to format: every photo and clip is in your library.".into() });
        assert!(preview(&c, &s).safe, "the same card, inserted again");
    }

    #[test]
    fn videos_switched_off_is_not_safe() {
        let t = tempfile::tempdir().unwrap();
        let (c, mut s) = (card(t.path()), settings(t.path()));
        s.videos.enabled = false;
        let out = import(&c, PlanOptions::from_settings(&s));
        assert_eq!(after(&out).text, "Not safe to format: 1 clip not imported (Videos is off).");
        // Every photo already in the library, but the clip isn't: the old "you can reformat it" was wrong here.
        assert_eq!(preview(&c, &s).text, "Not safe to format: 1 clip not imported (Videos is off).");
    }

    #[test]
    fn raw_only_leaves_the_jpeg_twins_on_the_card() {
        let t = tempfile::tempdir().unwrap();
        let (c, mut s) = (card(t.path()), settings(t.path()));
        s.photos.keep_companions = false;
        let out = import(&c, PlanOptions::from_settings(&s));
        assert_eq!(after(&out).text, "Not safe to format: 2 JPEG twins left on the card (RAW only).");
        assert!(!preview(&c, &s).safe);
    }

    #[test]
    fn unticked_shots_are_not_safe() {
        let t = tempfile::tempdir().unwrap();
        let (c, s) = (card(t.path()), settings(t.path()));
        let items = card::scan(&c.root);
        let mut opts = PlanOptions::from_settings(&s);
        // Tick everything except DSC00002 (RAW + JPEG: one photo).
        opts.only_groups = Some(items.iter().filter(|i| !i.name.starts_with("DSC00002")).map(|i| i.shot_id()).collect());
        let out = import(&c, opts);
        assert_eq!(after(&out).text, "Not safe to format: 1 photo not ticked.");
    }

    #[test]
    fn a_failed_backup_is_not_safe_until_repaired() {
        let t = tempfile::tempdir().unwrap();
        let (c, mut s) = (card(t.path()), settings(t.path()));
        let backup = t.path().join("Backup");
        std::fs::create_dir(&backup).unwrap();
        s.photos.backup = Some(backup.clone());
        let out = import(&c, PlanOptions::from_settings(&s));
        assert!(after(&out).safe);
        // A backup copy goes missing (a failed mirror): the card holds the only second copy.
        let lost = walkdir::WalkDir::new(&backup).into_iter().flatten().find(|e| e.file_type().is_file()).unwrap().into_path();
        std::fs::remove_file(&lost).unwrap();
        assert_eq!(preview(&c, &s).text, "Not safe to format: 1 photo not backed up.");
        // And after an import where a backup failed.
        let f = crate::plan::Failure {
            item: card::scan(&c.root).into_iter().find(|i| i.kind == Kind::Raw).unwrap(),
            stage: Stage::BackupFailed,
            cause: crate::plan::Cause::BackupFull,
            detail: "No space left on device".into(),
        };
        assert_eq!(verdict(&[], &[], &[f], true).text, "Not safe to format: 1 photo not backed up.");
    }
}
