//! Coverage list (E-A2): the people who must appear in a shoot, named beforehand (from People, or
//! typed or pasted per shoot), and who still has no sharp, eyes-open keeper. It works during
//! tethering (each batch re-checks the day), after import, and from the CLI
//! (`shotseer coverage <day> --json`), offline.
//!
//! The lists are kept per day folder in `<library>/.shotseer/coverage.json` (registered with
//! `photo_state` as `CoverageLists`, so a day renamed in Shotseer keeps its list). Who is in a photo
//! comes from People's named faces; eyes and focus from the cull's face measurements of the same
//! face (boxes matched by overlap) and its verdicts.

use crate::cull::{Signals, analyse_groups};
use crate::library::STATE_DIR;
use crate::relpath::RelPath;
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FILE: &str = "coverage.json";

pub fn path(lib: &Path) -> PathBuf {
    lib.join(STATE_DIR).join(FILE)
}

/// Every day's list: day folder (library-relative) → names.
pub fn load(lib: &Path) -> BTreeMap<String, Vec<String>> {
    std::fs::read(path(lib)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(lib: &Path, m: &BTreeMap<String, Vec<String>>) -> Result<()> {
    std::fs::create_dir_all(lib.join(STATE_DIR))?;
    crate::photo_state::save(&path(lib), &serde_json::to_vec_pretty(m)?)
}

/// Names from a typed or pasted list: one per line or comma-separated, trimmed, without repeats.
pub fn parse_names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in text.split([',', '\n', ';']).map(str::trim).filter(|n| !n.is_empty()) {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(n)) {
            out.push(n.to_string());
        }
    }
    out
}

fn day_key(lib: &Path, day: &Path) -> Result<String> {
    RelPath::from_abs(lib, day).map(String::from).ok_or_else(|| anyhow::anyhow!("{} isn't in the library", day.display()))
}

/// The list kept for a day.
pub fn list(lib: &Path, day: &Path) -> Vec<String> {
    day_key(lib, day).ok().and_then(|k| load(lib).remove(&k)).unwrap_or_default()
}

/// Keep `names` as the day's list (empty: no list).
pub fn set_list(lib: &Path, day: &Path, names: &[String]) -> Result<()> {
    let k = day_key(lib, day)?;
    let mut m = load(lib);
    if names.is_empty() {
        m.remove(&k);
    } else {
        m.insert(k, names.to_vec());
    }
    save(lib, &m)
}

/// Where a person stands in a shoot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// A pick of yours has them sharp with their eyes open.
    Covered,
    /// A frame has them sharp with eyes open, but you haven't picked it (nor rejected it).
    NotPicked,
    /// They appear, but never sharp with their eyes open (blinking, soft, or only in rejects).
    NoGoodFrame,
    /// Not in any photo yet (as far as People has looked).
    NotSeen,
    /// People has nobody of that name: can't be checked.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
pub struct Covered {
    pub name: String,
    pub status: Status,
    /// The best frame for them: the keeper, else the candidate, else a frame they're in.
    pub shot: Option<String>,
    /// Photos of the day they're in.
    pub photos: u32,
    /// In words: "covered by DSC09812", "eyes closed in all 3 photos".
    pub note: String,
}

/// A day's coverage as the day view shows it.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct DayCoverage {
    /// The day's list.
    pub names: Vec<String>,
    /// Names People knows (for suggestions).
    pub known: Vec<String>,
    pub people: Vec<Covered>,
}

/// Names People knows in a library (visible persons with a name), most photographed first.
pub fn known_names(lib: &Path) -> Vec<String> {
    if !crate::people::Store::path(lib).exists() {
        return vec![];
    }
    crate::people::Store::open(lib)
        .ok()
        .and_then(|s| crate::people::persons(&s).ok())
        .map(|ps| ps.into_iter().filter(|p| !p.hidden).filter_map(|p| p.name).collect())
        .unwrap_or_default()
}

/// What [`check`] knows of each photo.
#[derive(Debug, Clone)]
pub struct Photo {
    pub name: String,
    pub signals: Option<Signals>,
    /// People's named faces: box (fractions), name.
    pub faces: Vec<([f32; 4], String)>,
    /// Your flag: "pick" | "reject".
    pub flag: Option<String>,
    /// Its stack's analysis group (a burst's frames share one).
    pub group: Option<String>,
}

pub fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = ((a[0] + a[2]).min(b[0] + b[2]), (a[1] + a[3]).min(b[1] + b[3]));
    let i = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    let u = a[2] * a[3] + b[2] * b[3] - i;
    if u > 0.0 { i / u } else { 0.0 }
}

/// Check `names` against a day's `photos`. `known`: names People has.
pub fn check(names: &[String], known: &[String], photos: &[Photo]) -> Vec<Covered> {
    let signals: Vec<Option<Signals>> = photos.iter().map(|p| p.signals.clone()).collect();
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, p) in photos.iter().enumerate() {
        if let Some(g) = &p.group {
            groups.entry(g.as_str()).or_default().push(i);
        }
    }
    let gs: Vec<crate::cull::Group> = groups
        .into_values()
        .filter(|m| m.len() > 1)
        .map(|members| crate::cull::Group { members, kind: crate::stacks::Kind::Burst, top: None })
        .collect();
    let o = crate::cull::Options::default();
    let report = analyse_groups(&signals, &gs, &o);
    names
        .iter()
        .map(|name| {
            if !known.iter().any(|k| k.eq_ignore_ascii_case(name)) {
                return Covered {
                    name: name.clone(),
                    status: Status::Unknown,
                    shot: None,
                    photos: 0,
                    note: "People doesn't know anyone by this name yet".into(),
                };
            }
            let mut seen = vec![];
            let (mut keeper, mut candidate) = (None, None);
            let (mut blink, mut soft, mut rejected) = (0, 0, 0);
            for (i, p) in photos.iter().enumerate() {
                let Some((rect, _)) = p.faces.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)) else { continue };
                seen.push(i);
                let v = &report.verdicts[i];
                let face = p.signals.as_ref().and_then(|s| s.faces.as_ref()).and_then(|fs| {
                    fs.faces
                        .iter()
                        .map(|f| (iou(rect, &[f.x, f.y, f.w, f.h]), f))
                        .filter(|(o, _)| *o >= 0.3)
                        .max_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|x| x.1)
                });
                let open = face.and_then(|f| f.closed).is_some_and(|c| c < o.eyes_closed);
                let sharp = !v.misfire && !v.blurry && !v.soft_face && face.is_some();
                if !open {
                    blink += 1;
                } else if !sharp {
                    soft += 1;
                }
                let good = open && sharp;
                match p.flag.as_deref() {
                    Some("pick") if good => keeper = keeper.or(Some(i)),
                    Some("reject") => rejected += 1,
                    _ if good => candidate = candidate.or(Some(i)),
                    _ => {}
                }
            }
            let n = seen.len() as u32;
            let (status, shot, note) = if let Some(k) = keeper {
                (Status::Covered, Some(k), format!("covered by {}", photos[k].name))
            } else if let Some(c) = candidate {
                (Status::NotPicked, Some(c), format!("{} has them sharp with eyes open: not picked yet", photos[c].name))
            } else if let Some(&f) = seen.first() {
                let why = [(blink, "eyes closed or not seen"), (soft, "soft"), (rejected, "rejected")]
                    .iter()
                    .filter(|(k, _)| *k > 0)
                    .map(|(k, w)| format!("{w} in {k}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                (Status::NoGoodFrame, Some(f), format!("in {n} photo{} but no keeper: {why}", if n == 1 { "" } else { "s" }))
            } else {
                (Status::NotSeen, None, "not in any photo yet".into())
            };
            Covered { name: name.clone(), status, shot: shot.map(|i| photos[i].name.clone()), photos: n, note }
        })
        .collect()
}

/// The People name of the face at `rect` in `photo` (overlap ≥ 0.3), if People knows it.
pub fn name_at(people: &(PathBuf, crate::people::Store), photo: &Path, rect: [f32; 4]) -> Option<String> {
    let faces = crate::people::named_faces_in(&people.1, photo).ok()?;
    faces.into_iter().map(|(r, n)| (iou(&r, &rect), n)).filter(|(o, _)| *o >= 0.3).max_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
}

/// Check a library day: its list (or `names`), People's faces, the cull's measurements (`signals`,
/// one per photo shot in `shots_in` order, videos left out) and your flags.
pub fn check_day(day: &Path, names: Option<Vec<String>>, signals: &dyn Fn(&[PathBuf]) -> Vec<Option<Signals>>) -> Result<Vec<Covered>> {
    let lib = crate::library::root_of(&day.join("x")).ok_or_else(|| anyhow::anyhow!("{} isn't in a library", day.display()))?;
    let names = names.unwrap_or_else(|| list(&lib, day));
    let shots: Vec<crate::browse::Shot> = crate::browse::shots_in(day).into_iter().filter(|s| s.kind != "video").collect();
    let paths: Vec<PathBuf> = shots.iter().map(|s| PathBuf::from(&s.thumb)).collect();
    let sig = signals(&paths);
    let store = if crate::people::Store::path(&lib).exists() { crate::people::Store::open(&lib).ok() } else { None };
    let known = known_names(&lib);
    let photos: Vec<Photo> = shots
        .iter()
        .zip(sig)
        .map(|(s, signals)| Photo {
            name: s.name.clone(),
            signals,
            faces: store.as_ref().and_then(|st| crate::people::named_faces_in(st, Path::new(&s.thumb)).ok()).unwrap_or_default(),
            flag: s.flag.clone(),
            group: s.stack.as_ref().filter(|r| r.kind.ranked()).map(|r| r.id.clone()),
        })
        .collect();
    Ok(check(&names, &known, &photos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faces::{Face, FaceSet};

    fn face(x: f32, closed: f32, sharp: f32) -> Face {
        Face {
            x,
            y: 0.3,
            w: 0.13,
            h: 0.2,
            score: 0.9,
            turn: 0.5,
            closed: Some(closed),
            ear: None,
            sharpness: Some(sharp),
            eye_px: 60.0,
            pitch: None,
            quality: None,
            eye_sharpness: None,
            head_sharpness: None,
            eyewear: false,
        }
    }

    fn photo(name: &str, t: i64, faces: Vec<(Face, &str)>, flag: Option<&str>) -> Photo {
        let people = faces.iter().filter(|(_, n)| !n.is_empty()).map(|(f, n)| ([f.x + 0.01, f.y, f.w, f.h], n.to_string())).collect();
        Photo {
            name: name.into(),
            signals: Some(Signals {
                sharpness: 100.0,
                brightness: 0.4,
                clipped_dark: 0.0,
                clipped_bright: 0.0,
                detail: 0.2,
                dhash: t as u64,
                taken_ms: t,
                exposure_bias: None,
                exposure: None,
                aspect: 1.5,
                faces: Some(FaceSet { engine: "test".into(), faces: faces.into_iter().map(|(f, _)| f).collect() }),
                scene: None,
            }),
            faces: people,
            flag: flag.map(String::from),
            group: None,
        }
    }

    #[test]
    fn who_still_has_no_sharp_eyes_open_keeper() {
        let known: Vec<String> = ["Ann", "Ben", "Cat", "Dan"].iter().map(|s| s.to_string()).collect();
        let photos = vec![
            // Ann: picked, sharp, eyes open → covered.
            photo("P1", 0, vec![(face(0.1, 0.1, 200.0), "Ann"), (face(0.5, 0.9, 200.0), "Ben")], Some("pick")),
            // Ben blinks in P1 (a pick); open in P2 but P2 isn't picked → not picked yet.
            photo("P2", 60_000, vec![(face(0.5, 0.1, 200.0), "Ben")], None),
            // Cat only blinking, and once rejected → no good frame.
            photo("P3", 120_000, vec![(face(0.3, 0.8, 200.0), "Cat")], None),
            photo("P4", 180_000, vec![(face(0.3, 0.1, 200.0), "Cat")], Some("reject")),
        ];
        let names = parse_names("Ann, Ben\nCat; Dan, ann, Zed");
        assert_eq!(names, ["Ann", "Ben", "Cat", "Dan", "Zed"], "pasted lists: commas, lines, no repeats");
        let c = check(&names, &known, &photos);
        let got: Vec<(&str, Status, Option<&str>)> = c.iter().map(|x| (x.name.as_str(), x.status, x.shot.as_deref())).collect();
        assert_eq!(
            got,
            [
                ("Ann", Status::Covered, Some("P1")),
                ("Ben", Status::NotPicked, Some("P2")),
                ("Cat", Status::NoGoodFrame, Some("P3")),
                ("Dan", Status::NotSeen, None),
                ("Zed", Status::Unknown, None),
            ]
        );
        assert_eq!(c[2].note, "in 2 photos but no keeper: eyes closed or not seen in 1, rejected in 1");
    }

    #[test]
    fn a_days_list_follows_a_rename() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        crate::library::library_id(root).unwrap();
        let day = root.join("2026/2026-11-08");
        std::fs::create_dir_all(&day).unwrap();
        set_list(root, &day, &["Ann".into(), "Ben".into()]).unwrap();
        let to = root.join("2026/2026-11-08 Wedding");
        crate::segments::rename_folder(root, &day, &to, None).unwrap();
        assert_eq!(list(root, &to), ["Ann", "Ben"]);
        assert!(list(root, &day).is_empty());
    }
}
