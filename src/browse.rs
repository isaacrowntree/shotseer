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

#[derive(Serialize, Clone, Debug, PartialEq, Eq, specta::Type)]
pub struct CardInfo {
    pub root: String,
    pub label: String,
    /// Which card this is, whatever path it's mounted at ([`card::volume_id`]); several cards:
    /// theirs joined with '|'. Empty when the volume can't be identified (it isn't there).
    pub id: String,
}

/// Several cards imported together travel as one "root": their paths joined with '|'
/// (a character no Windows or macOS path can contain).
pub const MULTI: char = '|';

pub fn roots_of(root: &Path) -> Vec<PathBuf> {
    root.to_string_lossy().split(MULTI).filter(|s| !s.is_empty()).map(PathBuf::from).collect()
}

/// A card as the UI names it: "Sony card (S:)", "Sony card (Untitled)" (D10, M10), never a mount path.
pub fn card_info(p: &Path) -> CardInfo {
    let s = p.display().to_string();
    let roots = roots_of(p);
    let label = if roots.len() > 1 {
        format!(
            "{} cards: {}",
            roots.len(),
            roots.iter().map(|r| format!("{} ({})", card::card_brand(r), card::volume_name(r))).collect::<Vec<_>>().join(" + ")
        )
    } else {
        format!("{} card ({})", card::card_brand(p), card::volume_name(p))
    };
    let ids: Vec<String> = roots.iter().map(|r| card::volume_id(r).unwrap_or_default()).collect();
    let id = if ids.iter().any(String::is_empty) { String::new() } else { ids.join("|") };
    CardInfo { label, root: s, id }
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
    /// Import view: "new" | "imported" | "duplicate" | "gone" (imported before, deleted from the
    /// library since) | "off"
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
    /// Library view: the shot has an edit (J5-09: the Edited filter and badge).
    pub edited: bool,
    /// Library view: the fingerprint of the edit its pictures are drawn with (`develop::effective_stamp`:
    /// Siftshot's edit, else Lightroom's read back from the sidecar), passed as the thumbnail's `e=` so
    /// tiles show the edit; `None`: drawn as the camera made it.
    pub edit_stamp: Option<String>,
    /// Library view: the tool that made this photo from another one (ADR 0021, `tools::outputs`);
    /// it is listed right after that photo.
    pub made_by: Option<String>,
    /// Library view: its stack (ADR 0019, `stacks`): a burst or bracket, your stack, or a photo with
    /// what tools made from it. `None`: shown on its own.
    pub stack: Option<crate::stacks::StackRef>,
    /// Library view: a suggested edit waits for this shot (stream AIEDIT, `develop::suggest`):
    /// "ready", or "stale" (the crop or straighten changed since it was made). `None`: none.
    pub suggestion: Option<String>,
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
    /// Which disk the destination / backup is on: the UI sums what the ticked shots need per disk.
    pub dest_volume: Option<String>,
    pub backup_volume: Option<String>,
    /// The destination / backup drive in words ("photos drive (T7)").
    pub dest_drive: String,
    pub backup_drive: String,
    /// Bytes the backup needs beyond mirroring new files: repairs of missing backup copies.
    pub backup_repair_bytes: u64,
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
    /// Everything else on the card: listed under "On the card but not imported".
    pub leftovers: Vec<LeftoverGroup>,
    /// Why importing can't start, in a sentence: a drive isn't connected, a disk is too full.
    pub problems: Option<String>,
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
    // A clip's own `<clip>.xmp` (stream E, J11-01) belongs to the clip, not a shot of its own.
    let lone_xmp: Vec<String> = groups
        .iter()
        .filter(|(k, v)| v.iter().all(|i| i.kind == Kind::Xmp) && groups.contains_key(&format!("{k}#video")))
        .map(|(k, _)| k.clone())
        .collect();
    for k in lone_xmp {
        if let Some(x) = groups.remove(&k)
            && let Some(clip) = groups.get_mut(&format!("{k}#video"))
        {
            clip.extend(x);
        }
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
        edited: false,
        edit_stamp: None,
        suggestion: None,
        made_by: None,
        stack: None,
    }
}

pub fn day_label(day: chrono::NaiveDate) -> String {
    day.format("%a %-d %b %Y").to_string()
}

/// The import preview. `leftovers`: everything else on the card ([`leftover_groups`]).
pub fn preview_from(root: &Path, items: &[Item], plan: &Plan, settings: &Settings, leftovers: Vec<LeftoverGroup>) -> ImportPreview {
    preview_with(root, items, plan, settings, leftovers, &[])
}

/// [`preview_from`], with the files you chose to leave on the card ([`left_out_of`]).
pub fn preview_with(
    root: &Path,
    items: &[Item],
    plan: &Plan,
    settings: &Settings,
    leftovers: Vec<LeftoverGroup>,
    left_out: &[PathBuf],
) -> ImportPreview {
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
            Skip::Gone => "gone",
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
            fits: sum.fits() && plan.shortfalls().is_empty(),
            days: sum.days.clone(),
            dest_volume: sum.dest_volume.clone(),
            backup_volume: sum.backup_volume.clone(),
            dest_drive: sum.dest.as_deref().map(|d| crate::plan::drive_words(s, crate::plan::Drive::Library, d)).unwrap_or_default(),
            backup_drive: sum.backup.as_deref().map(|d| crate::plan::drive_words(s, crate::plan::Drive::Backup, d)).unwrap_or_default(),
            backup_repair_bytes: if sum.backup.is_some() { sum.backup_bytes.saturating_sub(sum.new_bytes) } else { 0 },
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
        verdict: verdict(&Facts {
            skipped: &plan.skipped,
            pending: &plan.copies,
            failures: &[],
            after: None,
            leftovers: &leftovers,
            found: items.len(),
            streams: streams_of(items, &plan.summary),
            left_out,
        }),
        problems: plan.preflight().err(),
        leftovers,
    }
}

/// How safe it is to format the card (J2-06): the grade decides the colour, the text says why.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, specta::Type)]
pub enum VerdictLevel {
    /// Two copies of everything (library and backup), verified when the import verified them.
    Safe,
    /// Everything is in the library, but only once, or not verified: amber, not "safe".
    OneCopy,
    /// Something is still only on the card.
    NotSafe,
    /// Nothing on the card.
    Empty,
}

/// Is the card safe to format, and if not, what's only on it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, specta::Type)]
pub struct Verdict {
    /// Two copies of everything on the card that matters (`level == Safe`).
    pub safe: bool,
    pub level: VerdictLevel,
    /// One line: "Safe to format: 2 verified copies of every photo and clip (library and backup)." /
    /// "Not safe to format: 1 photo not ticked, 6 proxy clips left on the card."
    pub text: String,
}

/// Files on the card an import leaves behind, one group per kind (J2-04, J11-10), as the UI lists
/// them under "On the card but not imported".
#[derive(Serialize, Clone, Debug, PartialEq, Eq, specta::Type)]
pub struct LeftoverGroup {
    /// "proxy", "audio", "unreadable", "ext:MXF": what "I don't need these" is remembered by.
    pub key: String,
    /// "Proxy clips (the camera's low-res copies)", "Audio files (WAV)", "MXF files", "Couldn't be read".
    pub label: String,
    pub files: usize,
    pub bytes: u64,
    /// The files (or unreadable folders), the first 200.
    pub paths: Vec<String>,
    /// You said you don't need these: they don't hold the card back from "safe".
    pub accepted: bool,
}

/// Group the files an import leaves on a card ([`card::leftovers`]); `accepted` are the group keys
/// the user said they don't need.
pub fn leftover_groups(left: &[card::Leftover], accepted: &std::collections::HashSet<String>) -> Vec<LeftoverGroup> {
    let mut groups: BTreeMap<String, Vec<&card::Leftover>> = BTreeMap::new();
    for l in left {
        groups.entry(l.group.clone()).or_default().push(l);
    }
    groups
        .into_iter()
        .map(|(key, files)| {
            let exts: std::collections::BTreeSet<String> =
                files.iter().filter_map(|f| f.path.extension().map(|e| e.to_string_lossy().to_ascii_uppercase())).collect();
            let exts = exts.into_iter().collect::<Vec<_>>().join(", ");
            let label = match key.as_str() {
                "proxy" => "Proxy clips (the camera's low-res copies)".to_string(),
                "audio" => format!("Audio files ({exts})"),
                "unreadable" => "Couldn't be read".to_string(),
                k => match k.trim_start_matches("ext:") {
                    "" => "Files without an extension".to_string(),
                    e => format!("{e} files"),
                },
            };
            LeftoverGroup {
                accepted: accepted.contains(&key),
                label,
                files: files.len(),
                bytes: files.iter().map(|f| f.size).sum(),
                paths: files.iter().take(200).map(|f| f.path.display().to_string()).collect(),
                key,
            }
        })
        .collect()
}

/// What a format verdict is worked out from.
pub struct Facts<'a> {
    /// What the plan left out (`skipped`), what's still to copy or was never reached (`pending`:
    /// before an import, its new files; after one, the files a cancel or stop left), what failed.
    pub skipped: &'a [(Item, Skip)],
    pub pending: &'a [crate::plan::Copy],
    pub failures: &'a [crate::plan::Failure],
    /// `None`: before an import (a preview). `Some(verified)`: after one, and whether its copies
    /// were re-read and checksum-matched.
    pub after: Option<bool>,
    /// Everything else on the card.
    pub leftovers: &'a [LeftoverGroup],
    /// Photos and clips on the card (files the import knows), and per stream whether it has a backup copy.
    pub found: usize,
    pub streams: Vec<(Stream, bool)>,
    /// Files you chose to leave on the card ("Leave it out" on a damaged file, J2-13).
    pub left_out: &'a [PathBuf],
}

/// The files you chose to leave on the card: the `file:<path>` entries among the accepted keys
/// (the rest are leftover group keys).
pub fn left_out_of(accepted: &[String]) -> Vec<PathBuf> {
    accepted.iter().filter_map(|a| a.strip_prefix("file:")).map(PathBuf::from).collect()
}

/// Facts for a plan, before or after its import: which streams are on the card and backed up.
pub fn streams_of(items: &[Item], plan_summary: &BTreeMap<Stream, crate::plan::StreamSummary>) -> Vec<(Stream, bool)> {
    [Stream::Photos, Stream::Videos]
        .into_iter()
        .filter(|s| items.iter().any(|i| Stream::of(i.kind) == *s))
        .map(|s| (s, plan_summary.get(&s).is_some_and(|x| x.backup.is_some())))
        .collect()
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

/// "a", "a and b", "a, b and c".
fn and_list(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        n => format!("{} and {}", v[..n - 1].join(", "), v[n - 1]),
    }
}

/// The format verdict for a card. It can never be wrong in the optimistic direction: anything
/// only on the card (not ticked, not copied, failed, a stream switched off, companions left,
/// files Siftshot doesn't import, unreadable folders, shots deleted from the library since) makes
/// it "Not safe"; two copies make it "Safe"; one copy, or copies not verified, are amber.
pub fn verdict(f: &Facts) -> Verdict {
    use crate::plan::Stage;
    let (skipped, pending, failures) = (f.skipped, f.pending, f.failures);
    let mut reasons: Vec<String> = vec![];
    // Files you chose to leave on the card (a damaged file, J2-13) don't hold it back; they're said at the end.
    let mut left_out = std::collections::HashSet::new();
    let mut add = |items: Vec<&Item>, what: &str| {
        let items: Vec<&Item> = items
            .into_iter()
            .filter(|i| {
                let out = f.left_out.contains(&i.path);
                if out {
                    left_out.insert(i.path.clone());
                }
                !out
            })
            .collect();
        if !items.is_empty() {
            reasons.push(format!("{} {what}", shots_in_words(items)));
        }
    };
    add(failures.iter().filter(|f| f.stage == Stage::NotCopied).map(|f| &f.item).collect(), "failed to copy");
    add(
        pending.iter().filter(|c| !c.backup_only).map(|c| &c.item).collect(),
        if f.after.is_some() { "not copied" } else { "not imported yet" },
    );
    add(skipped.iter().filter(|(_, s)| *s == Skip::NotSelected).map(|(i, _)| i).collect(), "not ticked");
    add(skipped.iter().filter(|(_, s)| *s == Skip::Gone).map(|(i, _)| i).collect(), "imported before but no longer in your library");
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
    let count = |n: usize, one: &str, many: &str| format!("{} {}", crate::plan::thousands(n), if n == 1 { one } else { many });
    if jpegs > 0 {
        reasons.push(format!("{} left on the card (RAW only)", count(jpegs, "JPEG twin", "JPEG twins")));
    }
    if xmls > 0 {
        reasons.push(format!("{} left on the card", count(xmls, "clip XML file", "clip XML files")));
    }
    // Everything else on the card, unless you said you don't need it.
    let open: Vec<&LeftoverGroup> = f.leftovers.iter().filter(|g| !g.accepted).collect();
    let kinds: Vec<String> = open
        .iter()
        .filter(|g| g.key != "unreadable")
        .map(|g| match g.key.as_str() {
            "proxy" => count(g.files, "proxy clip", "proxy clips"),
            "audio" => count(g.files, "audio file", "audio files"),
            k => {
                let e = k.trim_start_matches("ext:");
                let e = if e.is_empty() { "other" } else { e };
                count(g.files, &format!("{e} file"), &format!("{e} files"))
            }
        })
        .collect();
    if !kinds.is_empty() {
        reasons.push(format!("{} left on the card", and_list(&kinds)));
    }
    if let Some(g) = open.iter().find(|g| g.key == "unreadable") {
        reasons.push(format!("{} couldn't be read", count(g.files, "file or folder", "files or folders")));
    }
    if !reasons.is_empty() {
        return Verdict { safe: false, level: VerdictLevel::NotSafe, text: format!("Not safe to format: {}.", reasons.join(", ")) };
    }
    if f.found == 0 {
        return if f.leftovers.is_empty() {
            Verdict { safe: false, level: VerdictLevel::Empty, text: "This card is empty: there's nothing on it to import.".into() }
        } else {
            Verdict { safe: true, level: VerdictLevel::Safe, text: "Safe to format: nothing on it but files you don't need.".into() }
        };
    }
    let every = match (f.streams.iter().any(|s| s.0 == Stream::Photos), f.streams.iter().any(|s| s.0 == Stream::Videos)) {
        (true, true) => "every photo and clip",
        (false, true) => "every clip",
        _ => "every photo",
    };
    let unbacked: Vec<Stream> = f.streams.iter().filter(|(_, b)| !b).map(|(s, _)| *s).collect();
    let verified = f.after.is_none_or(|v| v);
    let checked = if f.after == Some(true) { "verified " } else { "" };
    let (level, text) = if unbacked.is_empty() {
        if verified {
            (VerdictLevel::Safe, format!("Safe to format: 2 {checked}copies of {every} (library and backup)."))
        } else {
            (
                VerdictLevel::OneCopy,
                format!("2 copies, not verified (Verify was off): {every} is in your library and on your backup drive."),
            )
        }
    } else {
        let who = match (unbacked.len(), unbacked[0]) {
            (2, _) => "there's",
            (_, Stream::Photos) if f.streams.len() > 1 => "the photos have",
            (_, Stream::Videos) if f.streams.len() > 1 => "the clips have",
            _ => "there's",
        };
        if verified {
            let one = if checked.is_empty() { "1 copy" } else { "1 verified copy" };
            (
                VerdictLevel::OneCopy,
                format!("{one}, no backup: {every} is in your library, but {who} no backup copy. Formatting leaves one copy."),
            )
        } else {
            (VerdictLevel::OneCopy, format!("1 copy, not verified (Verify was off): {every} is in your library, but {who} no backup copy."))
        }
    };
    let text = if f.leftovers.iter().any(|g| g.accepted) { format!("{text} Files you don't need stay on the card.") } else { text };
    let text = match left_out.len() {
        0 => text,
        1 => format!("{text} Except 1 file you chose to leave: it stays only on the card."),
        n => format!("{text} Except {} files you chose to leave: they stay only on the card.", crate::plan::thousands(n)),
    };
    Verdict { safe: level == VerdictLevel::Safe, level, text }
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
        let rel = crate::util::rel(e.path(), root).to_string_lossy().replace('\\', "/");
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

/// The shots in one library day, each with the segment it's in, your marks (flag, stars, label) and
/// its stack (`stacks`: bursts and brackets from shot times, your stacks, a tool's outputs with their
/// original), in the order the day shows them: by time on the library's timeline (`timeline`), each
/// stack's frames together.
pub fn shots_in(dir: &Path) -> Vec<Shot> {
    let items = day_items(dir);
    let root = crate::library::root_of(&dir.join("x"));
    let offsets = root.as_deref().map(crate::timeline::load).unwrap_or_default();
    let groups = shots_from(&items);
    let mut moments = Vec::with_capacity(groups.len());
    let mut shots: Vec<Shot> = groups
        .iter()
        .map(|(id, files)| {
            let mut shot = make_shot(id, files);
            shot.segment = files[0]
                .path
                .parent()
                .filter(|p| *p != dir)
                .and_then(|p| p.file_name())
                .and_then(|n| crate::segments::Segment::parse(&n.to_string_lossy()));
            let main = files.iter().find(|f| f.path.display().to_string() == shot.thumb).copied().unwrap_or(files[0]);
            moments.push(crate::stacks::Moment::of(root.as_deref(), main, files, &offsets));
            shot
        })
        .collect();
    fill_marks(&mut shots);
    if let Some(root) = &root {
        stack_shots(root, &mut shots, &moments, !offsets.is_empty());
    }
    shots
}

/// Put `shots` (with their `moments`, one each) in stack order with each one's [`crate::stacks::StackRef`],
/// and mark the photos a tool made (`made_by`).
pub fn stack_shots(root: &Path, shots: &mut Vec<Shot>, moments: &[crate::stacks::Moment], across_bodies: bool) {
    let links = crate::tools::outputs::load(root);
    let made_from: HashMap<String, String> = links.values().map(|l| (l.output.clone(), l.original.clone())).collect();
    for (s, m) in shots.iter_mut().zip(moments) {
        s.made_by = m.rel.as_ref().and_then(|r| links.get(r)).map(|l| l.tool.clone());
    }
    let (order, refs) = crate::stacks::assign(moments, &crate::stacks::load(root), &made_from, across_bodies);
    let mut taken: Vec<Option<Shot>> = std::mem::take(shots).into_iter().map(Some).collect();
    for (i, r) in refs.into_iter().enumerate() {
        if let Some(s) = taken[i].as_mut() {
            s.stack = r;
        }
    }
    *shots = order.into_iter().filter_map(|i| taken[i].take()).collect();
}

/// Fill in your marks (flag, stars, label, exported) from each shot's library, for shots made
/// from library files (a day, search results). Shots outside a library keep none.
pub fn fill_marks(shots: &mut [Shot]) {
    type Marks = (
        HashMap<String, String>,
        HashMap<String, u8>,
        HashMap<String, String>,
        std::collections::HashSet<String>,
        HashMap<String, crate::develop::Edit>,
        Vec<String>,
        std::collections::BTreeMap<String, crate::develop::suggest::Suggestion>,
    );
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
                crate::develop::load_edits(&root),
                crate::xmp::folder_names(dir),
                crate::develop::suggest::load(&root),
            );
            Some((root, m))
        });
        let Some((root, (flags, ratings, labels, exported, edits, names, suggestions))) = lib else { continue };
        let Ok(rel) = file.strip_prefix(&*root) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        shot.flag = flags.get(&rel).cloned();
        shot.rating = ratings.get(&rel).copied().unwrap_or(0);
        shot.label = labels.get(&rel).cloned();
        shot.exported = exported.contains(&rel);
        // Keyed on the shot (a pair's RAW), or under the pair's JPEG from before keys followed the shot.
        let view = Path::new(&shot.view).strip_prefix(&*root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        shot.edited = [&rel, &view].iter().any(|k| edits.get(k.as_str()).is_some_and(|e| !e.is_identity()));
        // Only an edited shot or a RAW (which may have Lightroom's settings in its sidecar) can have one.
        if shot.edited || crate::media::classify(file) == Some(crate::media::Kind::Raw) {
            shot.edit_stamp = crate::develop::effective_stamp(edits, root, file, Some(names));
        }
        if let Some(sg) = suggestions.get(&rel) {
            let now = crate::develop::edit_in(edits, root, file).unwrap_or_else(|| crate::develop::effective_edit(file));
            shot.suggestion = Some(if sg.geometry.same(&now.geometry_of()) { "ready" } else { "stale" }.into());
        }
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
        // J5-09: an edit made on the pair's JPEG (as the editor shows it) marks the shot edited.
        crate::develop::save_edit(&day.join("DSC00002.JPG"), &crate::develop::Edit { exposure: 0.5, ..Default::default() }).unwrap();
        let shots = shots_in(&day);
        let by = |n: &str| shots.iter().find(|s| s.name == n).unwrap_or_else(|| panic!("{n} in the day"));
        let a = by("DSC00001");
        assert_eq!((a.flag.as_deref(), a.rating, a.label.as_deref()), (Some("pick"), 3, None));
        let b = by("DSC00002");
        assert_eq!((b.flag.as_deref(), b.rating, b.label.as_deref()), (None, 0, Some("Yellow")));
        assert_eq!(by("C0001").rating, 4);
        // stream E (J11-01): the clip's rating went into its own sidecar, which is part of the clip's shot.
        assert!(std::fs::read_to_string(day.join("C0001.xmp")).unwrap().contains("xmp:Rating=\"4\""));
        assert_eq!(shots.iter().filter(|s| s.name == "C0001").count(), 1, "one shot: the clip with its sidecar");
        assert!(shots.iter().all(|s| !s.exported));
        assert_eq!(shots.iter().filter(|s| s.edited).map(|s| s.name.as_str()).collect::<Vec<_>>(), ["DSC00002"]);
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

    fn preview_of(c: &Card, s: &Settings, accepted: &[&str]) -> ImportPreview {
        let items = card::scan(&c.root);
        let paths = items.iter().map(|i| i.path.clone()).collect();
        let accepted: Vec<String> = accepted.iter().map(|a| a.to_string()).collect();
        let groups = leftover_groups(&card::leftovers(&c.root, &paths), &accepted.iter().cloned().collect());
        let plan = crate::plan::build_from_items(&c.root, items.clone(), &PlanOptions::from_settings(s)).unwrap();
        preview_with(&c.root, &items, &plan, s, groups, &left_out_of(&accepted))
    }

    fn preview(c: &Card, s: &Settings) -> Verdict {
        preview_of(c, s, &[]).verdict
    }

    fn import(c: &Card, opts: PlanOptions) -> crate::plan::Outcome {
        let out = crate::plan::execute(crate::plan::build(&c.root, &opts).unwrap(), &Default::default());
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        out
    }

    /// After an import of the test card (photos and a clip), with or without backups and verification.
    fn after_with(out: &crate::plan::Outcome, backed: bool, verified: bool, leftovers: &[LeftoverGroup]) -> Verdict {
        verdict(&Facts {
            skipped: &out.skipped,
            pending: &out.untried,
            failures: &out.failures,
            after: Some(verified),
            leftovers,
            found: 7,
            streams: vec![(Stream::Photos, backed), (Stream::Videos, backed)],
            left_out: &[],
        })
    }

    fn after(out: &crate::plan::Outcome) -> Verdict {
        after_with(out, false, true, &[])
    }

    #[test]
    fn safe_only_when_everything_is_in_the_library() {
        let t = tempfile::tempdir().unwrap();
        let (c, s) = (card(t.path()), settings(t.path()));
        assert_eq!(preview(&c, &s).text, "Not safe to format: 3 photos and 1 clip not imported yet.");
        let out = import(&c, PlanOptions::from_settings(&s));
        // One copy (no backup drive set): amber, never "safe" (J2-06).
        assert_eq!(
            after(&out),
            Verdict {
                safe: false,
                level: VerdictLevel::OneCopy,
                text: "1 verified copy, no backup: every photo and clip is in your library, but there's no backup copy. Formatting leaves one copy.".into()
            }
        );
        let again = preview(&c, &s); // the same card, inserted again
        assert_eq!(again.level, VerdictLevel::OneCopy);
        assert_eq!(
            again.text,
            "1 copy, no backup: every photo and clip is in your library, but there's no backup copy. Formatting leaves one copy."
        );
    }

    #[test]
    fn graded_by_copies_and_verification() {
        let t = tempfile::tempdir().unwrap();
        let (c, mut s) = (card(t.path()), settings(t.path()));
        s.photos.backup = Some(t.path().join("Backup/Photos"));
        s.videos.backup = Some(t.path().join("Backup/Videos"));
        let out = import(&c, PlanOptions::from_settings(&s));
        let v = after_with(&out, true, true, &[]);
        assert_eq!((v.safe, v.level), (true, VerdictLevel::Safe));
        assert_eq!(v.text, "Safe to format: 2 verified copies of every photo and clip (library and backup).");
        // Inserted again: both copies are there.
        let again = preview(&c, &s);
        assert_eq!((again.safe, again.text.as_str()), (true, "Safe to format: 2 copies of every photo and clip (library and backup)."));
        // Copied with Verify off: two copies, but amber.
        let v = after_with(&out, true, false, &[]);
        assert_eq!(v.level, VerdictLevel::OneCopy);
        assert_eq!(v.text, "2 copies, not verified (Verify was off): every photo and clip is in your library and on your backup drive.");
        // Clips without a backup: amber, and says which.
        let v = verdict(&Facts { streams: vec![(Stream::Photos, true), (Stream::Videos, false)], ..facts(&out) });
        assert_eq!(
            v.text,
            "1 verified copy, no backup: every photo and clip is in your library, but the clips have no backup copy. Formatting leaves one copy."
        );
    }

    fn facts_none() -> Facts<'static> {
        Facts { skipped: &[], pending: &[], failures: &[], after: Some(true), leftovers: &[], found: 1, streams: vec![], left_out: &[] }
    }

    fn facts(out: &crate::plan::Outcome) -> Facts<'_> {
        Facts {
            skipped: &out.skipped,
            pending: &out.untried,
            failures: &out.failures,
            after: Some(true),
            leftovers: &[],
            found: 7,
            streams: vec![],
            left_out: &[],
        }
    }

    #[test]
    fn shots_deleted_from_the_library_are_not_safe() {
        let t = tempfile::tempdir().unwrap();
        let (c, mut s) = (card(t.path()), settings(t.path()));
        s.photos.backup = Some(t.path().join("Backup/Photos"));
        s.videos.backup = Some(t.path().join("Backup/Videos"));
        import(&c, PlanOptions::from_settings(&s));
        assert!(preview(&c, &s).safe);
        // DSC00003 (a lone RAW) is deleted from the library (and the backup) since.
        for root in [t.path().join("Photos"), t.path().join("Backup/Photos")] {
            let f = walkdir::WalkDir::new(&root).into_iter().flatten().find(|e| e.file_name() == "DSC00003.ARW").unwrap().into_path();
            std::fs::remove_file(f).unwrap();
        }
        let p = preview_of(&c, &s, &[]);
        assert_eq!(p.verdict.text, "Not safe to format: 1 photo imported before but no longer in your library.");
        let shot = p.days.iter().flat_map(|d| &d.shots).find(|x| x.name == "DSC00003").unwrap();
        assert_eq!(shot.status, "gone", "listed, not new: it isn't brought back unasked");
        assert_eq!(p.new_shots, 0);
        // Ticked, it's imported again.
        let mut opts = PlanOptions::from_settings(&s);
        opts.only_groups = Some([shot.id.clone()].into());
        let out = import(&c, opts);
        assert_eq!(out.copied, 1);
        assert!(preview(&c, &s).safe);
    }

    #[test]
    fn everything_else_on_the_card_counts() {
        let t = tempfile::tempdir().unwrap();
        let (c, mut s) = (card(t.path()), settings(t.path()));
        s.photos.backup = Some(t.path().join("Backup/Photos"));
        s.videos.backup = Some(t.path().join("Backup/Videos"));
        std::fs::create_dir_all(c.root.join("PRIVATE/M4ROOT/SUB")).unwrap();
        std::fs::write(c.root.join("PRIVATE/M4ROOT/SUB/C0001S03.MP4"), [0u8; 300]).unwrap();
        std::fs::write(c.root.join("DCIM/100MSDCF/DSC00001.WAV"), [0u8; 100]).unwrap();
        assert_eq!(
            preview(&c, &s).text,
            "Not safe to format: 3 photos and 1 clip not imported yet, 1 audio file and 1 proxy clip left on the card."
        );
        import(&c, PlanOptions::from_settings(&s));
        let p = preview_of(&c, &s, &[]);
        assert_eq!(p.verdict.text, "Not safe to format: 1 audio file and 1 proxy clip left on the card.");
        let groups: Vec<(&str, &str, usize, u64)> =
            p.leftovers.iter().map(|g| (g.key.as_str(), g.label.as_str(), g.files, g.bytes)).collect();
        assert_eq!(groups, vec![("audio", "Audio files (WAV)", 1, 100), ("proxy", "Proxy clips (the camera's low-res copies)", 1, 300)]);
        // "I don't need these", group by group.
        assert_eq!(preview_of(&c, &s, &["proxy"]).verdict.text, "Not safe to format: 1 audio file left on the card.");
        let v = preview_of(&c, &s, &["proxy", "audio"]).verdict;
        assert!(v.safe);
        assert_eq!(v.text, "Safe to format: 2 copies of every photo and clip (library and backup). Files you don't need stay on the card.");
    }

    /// J2-13: a file the card can't give back is said as such, and you can choose to leave it.
    #[cfg(unix)]
    #[test]
    fn a_damaged_file_can_be_left_on_the_card() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let (c, mut s) = (card(t.path()), settings(t.path()));
        s.photos.backup = Some(t.path().join("Backup/Photos"));
        s.videos.backup = Some(t.path().join("Backup/Videos"));
        let bad = c.root.join("DCIM/100MSDCF/DSC00003.ARW");
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&bad).is_ok() {
            return; // running as root: every file reads
        }
        let out = crate::plan::execute(crate::plan::build(&c.root, &PlanOptions::from_settings(&s)).unwrap(), &Default::default());
        std::fs::set_permissions(&bad, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(out.failures.len(), 1);
        assert_eq!(out.failures[0].cause, crate::plan::Cause::CardRead, "{:?}", out.failures[0].detail);
        assert!(out.stopped.is_none(), "one bad file doesn't stop the import");
        assert_eq!(after_with(&out, true, true, &[]).text, "Not safe to format: 1 photo failed to copy.");
        // "Leave it out": the rest decides, and the verdict says what stays.
        let left = [bad.clone()];
        let v = verdict(&Facts { left_out: &left, ..after_facts(&out) });
        assert!(v.safe, "{}", v.text);
        assert_eq!(
            v.text,
            "Safe to format: 2 verified copies of every photo and clip (library and backup). Except 1 file you chose to leave: it stays only on the card."
        );
        // The card inserted again: the file is new, and left out it doesn't hold the card back.
        let key = format!("file:{}", bad.display());
        assert!(!preview(&c, &s).safe);
        assert!(preview_of(&c, &s, &[key.as_str()]).verdict.safe);
    }

    fn after_facts(out: &crate::plan::Outcome) -> Facts<'_> {
        Facts { streams: vec![(Stream::Photos, true), (Stream::Videos, true)], ..facts(out) }
    }

    #[test]
    fn an_empty_card_says_so() {
        let t = tempfile::tempdir().unwrap();
        let c = Card::new(&t.path().join("card"));
        let v = preview(&c, &settings(t.path()));
        assert_eq!((v.safe, v.level), (false, VerdictLevel::Empty));
        assert_eq!(v.text, "This card is empty: there's nothing on it to import.");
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
        assert!(after_with(&out, true, true, &[]).safe);
        // A backup copy goes missing (a failed mirror): the card holds the only second copy.
        let lost = walkdir::WalkDir::new(&backup).into_iter().flatten().find(|e| e.file_type().is_file()).unwrap().into_path();
        std::fs::remove_file(&lost).unwrap();
        assert_eq!(preview(&c, &s).text, "Not safe to format: 1 photo not backed up.");
        // And after an import where a backup failed.
        let f = crate::plan::Failure {
            item: card::scan(&c.root).into_iter().find(|i| i.kind == Kind::Raw).unwrap(),
            stage: Stage::BackupFailed,
            cause: crate::plan::Cause::BackupFull,
            drive: "backup drive".into(),
            detail: "No space left on device".into(),
        };
        let failures = [f];
        assert_eq!(
            verdict(&Facts { failures: &failures, skipped: &[], pending: &[], ..facts_none() }).text,
            "Not safe to format: 1 photo not backed up."
        );
    }
}
