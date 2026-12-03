//! One search box (J4-01, J4-12, G-X1): what you type is read into real filters plus words, so
//! "sharp picks of Anna at the beach, 85mm, 2025" is one query: Anna (a named person), picks,
//! sharp (the cull's own verdict), 85 mm, shot in 2025, and "beach" searched in what you wrote
//! (day and segment names, file names, keywords, captions, places, text read in the picture),
//! then in what the pictures look like (SigLIP), when the AI is installed.
//!
//! [`parse`] turns the text into a [`collections::Query`], so a search can be saved as a smart
//! collection as it is, and [`Understood`] says how each part was read (shown as chips).

use crate::catalog::Catalog;
use crate::collections::{self, Query};
use anyhow::Result;
use chrono::{Datelike, NaiveDate};
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;

/// What the parser knows the names of.
#[derive(Debug, Default, Clone)]
pub struct Vocab {
    /// Camera models in the library.
    pub cameras: Vec<String>,
    /// Named people: (id, name).
    pub people: Vec<(collections::PersonId, String)>,
    /// Place names (the "Place names" component), for "in Lisbon" and "near Sydney".
    pub places: Option<std::sync::Arc<crate::places::index::Gazetteer>>,
}

/// One part of the query as it was read: the words it came from and what they mean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct Understood {
    /// The words typed ("85mm", "last year").
    pub said: String,
    /// What they filter by ("Lens: 85 mm", "Shot in 2025").
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, specta::Type)]
pub struct Parsed {
    pub query: Query,
    pub understood: Vec<Understood>,
}

const MONTHS: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

fn month_of(w: &str) -> Option<u8> {
    // Full names, or three letters ("nov"; not "mar", a word too).
    MONTHS.iter().position(|m| *m == w || (w.len() == 3 && w != "mar" && m.starts_with(w))).map(|i| i as u8 + 1)
}

fn year_of(w: &str) -> Option<i32> {
    let y: i32 = w.parse().ok().filter(|_| w.len() == 4)?;
    (1980..=2200).contains(&y).then_some(y)
}

fn day(y: i32, m: u32, d: u32) -> String {
    NaiveDate::from_ymd_opt(y, m, d).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn last_day(y: i32, m: u32) -> String {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    NaiveDate::from_ymd_opt(ny, nm, 1).and_then(|d| d.pred_opt()).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How far "in <town>" reaches, by its population: the first row it reaches; smaller places 6 km.
const TOWN_KM: &[(u32, f64)] = &[(1_000_000, 25.0), (100_000, 12.0)];

/// Read a typed query. `today` anchors "last year", "this month" and the like.
pub fn parse(input: &str, vocab: &Vocab, today: NaiveDate) -> Parsed {
    let raw: Vec<&str> = input.split_whitespace().collect();
    // Words with punctuation off (commas between parts are common), lower case.
    let words: Vec<String> =
        raw.iter().map(|w| w.trim_matches(|c: char| !(c.is_alphanumeric() || c == '★' || c == '+')).to_lowercase()).collect();
    let mut used = vec![false; words.len()];
    let mut q = Query::default();
    let mut understood = Vec::new();
    let said = |a: usize, b: usize| raw[a..b].iter().map(|w| w.trim_matches(|c: char| c == ',' || c == ';')).collect::<Vec<_>>().join(" ");
    let mut note = |a: usize, b: usize, label: String, used: &mut Vec<bool>| {
        for u in &mut used[a..b] {
            *u = true;
        }
        understood.push(Understood { said: said(a, b), label });
    };

    // Names first (people, cameras): the longest run of words that is one, up to four words.
    for n in (1..=4).rev() {
        for i in 0..words.len().saturating_sub(n - 1) {
            if used[i..i + n].iter().any(|u| *u) {
                continue;
            }
            let joined = words[i..i + n].join(" ");
            if let Some((id, name)) = vocab.people.iter().find(|(_, name)| name.to_lowercase() == joined) {
                if !q.people.contains(id) {
                    q.people.push(id.clone());
                }
                note(i, i + n, name.clone(), &mut used);
                continue;
            }
            let nj = norm(&joined);
            if nj.len() >= 3
                && let Some(cam) = vocab.cameras.iter().find(|c| norm(c) == nj)
            {
                if !q.cameras.contains(cam) {
                    q.cameras.push(cam.clone());
                }
                note(i, i + n, format!("Camera: {cam}"), &mut used);
            }
        }
    }

    let mut i = 0;
    while i < words.len() {
        if used[i] {
            i += 1;
            continue;
        }
        let w = words[i].as_str();
        let next = words.get(i + 1).map(String::as_str).filter(|_| !used.get(i + 1).copied().unwrap_or(true));
        // Marks.
        let flag = match w {
            "pick" | "picks" | "picked" => Some(("pick", "Picks")),
            "reject" | "rejects" | "rejected" => Some(("reject", "Rejects")),
            "unflagged" => Some(("none", "Unflagged")),
            _ => None,
        };
        if let Some((f, label)) = flag {
            if !q.flags.iter().any(|x| x == f) {
                q.flags.push(f.into());
            }
            note(i, i + 1, label.into(), &mut used);
            i += 1;
            continue;
        }
        if matches!(w, "sharp" | "focused") || (w == "in" && next == Some("focus")) {
            q.sharp = true;
            let n = if w == "in" { 2 } else { 1 };
            note(i, i + n, "Sharp".into(), &mut used);
            i += n;
            continue;
        }
        // Places: "in Lisbon", "near Sydney", "around São Paulo" (the longest name first, up to three
        // words). Typed in lower case, only a big place counts: "kids in rain" isn't Rain, Bavaria.
        if matches!(w, "in" | "near" | "around")
            && q.near.is_none()
            && let Some(gaz) = &vocab.places
        {
            let found = (1..=3).rev().find_map(|n| {
                let end = i + 1 + n;
                if end > words.len() || used[i + 1..end].iter().any(|u| *u) {
                    return None;
                }
                let typed = raw[i + 1..end].iter().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).collect::<Vec<_>>().join(" ");
                let capital = typed.chars().next().is_some_and(char::is_uppercase);
                let p = gaz.find(&typed).filter(|p| capital || p.population >= 100_000)?;
                Some((n, p))
            });
            if let Some((n, p)) = found {
                let town = TOWN_KM.iter().find(|(pop, _)| p.population >= *pop).map_or(6.0, |(_, km)| *km);
                let near = w != "in";
                let km = if near { f64::max(50.0, 2.0 * town) } else { town };
                let label = format!("{} {}", if near { "Near" } else { "In" }, p.label());
                q.near = Some(collections::Near { name: p.name.clone(), lat: p.lat, lon: p.lon, km });
                note(i, i + 1 + n, label, &mut used);
                i += 1 + n;
                continue;
            }
        }
        // Stars: "★★★★", "4★", "4 stars", "4-star", "4+ stars", "five stars".
        let stars_word = |s: &str| -> Option<u8> {
            let s = s.trim_end_matches('+');
            match s {
                "one" => Some(1),
                "two" => Some(2),
                "three" => Some(3),
                "four" => Some(4),
                "five" => Some(5),
                _ => s.parse().ok().filter(|n| (1..=5).contains(n)),
            }
        };
        let star_count = w.chars().filter(|c| *c == '★').count();
        let stars = if star_count > 0 && w.chars().all(|c| c == '★' || c == '+') {
            Some((star_count as u8, 1))
        } else if let Some(n) = w.strip_suffix('★').and_then(stars_word) {
            Some((n, 1))
        } else if let Some(n) = w.strip_suffix("-star").or_else(|| w.strip_suffix("-stars")).and_then(stars_word) {
            Some((n, 1))
        } else if let (Some(n), Some("star" | "stars" | "★")) = (stars_word(w), next) {
            Some((n, 2))
        } else {
            None
        };
        if let Some((n, len)) = stars.filter(|(n, _)| (1..=5).contains(n)) {
            q.min_stars = Some(n);
            note(i, i + len, format!("{} or more", "★".repeat(n as usize)), &mut used);
            i += len;
            continue;
        }
        // Colour labels need the word "label": "red car" is a red car.
        if let Some(l) = crate::library::LABELS.iter().find(|l| l.to_lowercase() == w)
            && next == Some("label")
        {
            q.labels.push((*l).to_string());
            note(i, i + 2, format!("{l} label"), &mut used);
            i += 2;
            continue;
        }
        // Focal length: "85mm", "85 mm".
        let mm = w
            .strip_suffix("mm")
            .and_then(|n| n.parse::<u32>().ok())
            .map(|n| (n, 1))
            .or_else(|| (next == Some("mm")).then(|| w.parse::<u32>().ok()).flatten().map(|n| (n, 2)));
        if let Some((n, len)) = mm.filter(|(n, _)| (4..=2000).contains(n)) {
            q.focal = Some(n);
            note(i, i + len, format!("Lens: {n} mm"), &mut used);
            i += len;
            continue;
        }
        // Dates.
        let (ty, tm) = (today.year(), today.month());
        let rel = match (w, next) {
            ("today", _) => Some((1, today, today, "Today".to_string())),
            ("yesterday", _) => today.pred_opt().map(|d| (1, d, d, "Yesterday".to_string())),
            ("this", Some("year")) => Some((2, NaiveDate::from_ymd_opt(ty, 1, 1).unwrap_or(today), today, format!("Shot in {ty}"))),
            ("last", Some("year")) => NaiveDate::from_ymd_opt(ty - 1, 1, 1)
                .zip(NaiveDate::from_ymd_opt(ty - 1, 12, 31))
                .map(|(a, b)| (2, a, b, format!("Shot in {}", ty - 1))),
            ("this", Some("month")) => NaiveDate::from_ymd_opt(ty, tm, 1).map(|a| (2, a, today, "This month".to_string())),
            ("last", Some("month")) => {
                let (y, m) = if tm == 1 { (ty - 1, 12) } else { (ty, tm - 1) };
                NaiveDate::from_ymd_opt(y, m, 1).map(|a| (2, a, a, "Last month".to_string()))
            }
            _ => None,
        };
        if let Some((len, a, b, label)) = rel {
            let b =
                if label == "Last month" { NaiveDate::parse_from_str(&last_day(a.year(), a.month()), "%Y-%m-%d").unwrap_or(a) } else { b };
            q.from = Some(a.format("%Y-%m-%d").to_string());
            q.to = Some(b.format("%Y-%m-%d").to_string());
            note(i, i + len, label, &mut used);
            i += len;
            continue;
        }
        if let Some(m) = month_of(w) {
            let y = next.and_then(year_of);
            match y {
                Some(y) => {
                    q.from = Some(day(y, m.into(), 1));
                    q.to = Some(last_day(y, m.into()));
                    note(i, i + 2, format!("{} {y}", capital(MONTHS[m as usize - 1])), &mut used);
                    i += 2;
                }
                None => {
                    if !q.months.contains(&m) {
                        q.months.push(m);
                    }
                    note(i, i + 1, format!("{} (any year)", capital(MONTHS[m as usize - 1])), &mut used);
                    i += 1;
                }
            }
            continue;
        }
        if let Some(y) = year_of(w) {
            q.from = Some(day(y, 1, 1));
            q.to = Some(day(y, 12, 31));
            note(i, i + 1, format!("Shot in {y}"), &mut used);
            i += 1;
            continue;
        }
        i += 1;
    }

    // The rest is words: searched in names and metadata, and (whole) as a phrase for the AI.
    let rest: Vec<&str> = raw.iter().zip(&used).filter(|(_, u)| !**u).map(|(w, _)| *w).collect();
    let rest = rest.join(" ").trim_matches(|c: char| c == ',' || c.is_whitespace()).to_string();
    // A leftover made only of joining words ("of", "at the") isn't a search.
    if !collections::terms(&rest).is_empty() {
        q.words = Some(rest.clone());
        q.text = Some(strip_joiners(&rest));
    }
    Parsed { query: q, understood }
}

/// The phrase for the AI without dangling joiners left by removed parts ("of at the beach" →
/// "at the beach").
fn strip_joiners(s: &str) -> String {
    let w: Vec<&str> = s.split_whitespace().map(|w| w.trim_matches(',')).filter(|w| !w.is_empty()).collect();
    let mut a = 0;
    while a < w.len() && matches!(w[a].to_lowercase().as_str(), "of" | "and" | "with" | "from" | "by") {
        a += 1;
    }
    w[a..].join(" ")
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

// ---------- a library's sources for a query ----------

/// Named people of a library (People, ADR 0018), for queries: who is in which photo.
#[derive(Default)]
pub struct Directory {
    names: Vec<(collections::PersonId, String)>,
    files: std::collections::HashMap<collections::PersonId, HashSet<String>>,
}

impl Directory {
    /// The library's people store, if People has been used there (nothing otherwise).
    pub fn load(library: &Path) -> Directory {
        if !crate::people::store::Store::path(library).is_file() {
            return Directory::default();
        }
        let Ok(st) = crate::people::store::Store::open(library) else { return Directory::default() };
        let mut d = Directory::default();
        for p in st.persons().unwrap_or_default() {
            if p.hidden {
                continue;
            }
            let id = p.id.to_string();
            if let Some(n) = p.name.filter(|n| !n.trim().is_empty()) {
                d.names.push((id.clone(), n));
            }
            d.files.insert(id, st.photos_of(p.id).unwrap_or_default().into_iter().collect());
        }
        d
    }
}

impl collections::People for Directory {
    fn files_of(&self, person: &collections::PersonId) -> Option<HashSet<String>> {
        self.files.get(person).cloned()
    }
    fn named(&self) -> Vec<(collections::PersonId, String)> {
        self.names.clone()
    }
}

/// What the parser should know of this library: its cameras (from the catalog) and named people.
pub fn vocab(cat: &Catalog, people: &dyn collections::People) -> Vocab {
    let mut cameras: Vec<String> = cat.files.values().filter_map(|r| r.camera.clone()).collect();
    cameras.sort();
    cameras.dedup();
    Vocab { cameras, people: people.named(), places: crate::places::gazetteer() }
}

/// The files the cull finds sharp (not blurry, no soft main face, not a misfire), each judged
/// within its own day as the day view does. Photos not analysed yet aren't counted as sharp.
pub fn sharp_files(library: &Path, cat: &Catalog, cache: &crate::cull::Cache) -> HashSet<String> {
    let mut by_day: std::collections::BTreeMap<String, Vec<&crate::catalog::Record>> = Default::default();
    for (_, files) in cat.shots() {
        if let Some(r) = files.iter().find(|r| r.kind != "video") {
            let day = r.rel.rsplit_once('/').map_or("", |(d, _)| d).to_string();
            by_day.entry(day).or_default().push(r);
        }
    }
    let mut out = HashSet::new();
    let o = crate::cull::Options::default();
    for recs in by_day.values() {
        let keys: Vec<String> = recs.iter().map(|r| crate::cull::key_of(&library.join(&r.rel))).collect();
        let signals = cache.lookup(&keys);
        let report = crate::cull::analyse(&signals, &o);
        for ((r, s), v) in recs.iter().zip(&signals).zip(&report.verdicts) {
            if s.is_some() && !v.blurry && !v.soft_face && !v.misfire {
                out.insert(r.rel.clone());
            }
        }
    }
    out
}

/// A search's answer for the UI and the CLI.
pub struct Answer {
    pub parsed: Parsed,
    pub found: Vec<collections::Found>,
    /// Photos in the library (shots in the catalog).
    pub shots: usize,
    /// Of those, analysed by the AI (searchable by what they look like).
    pub analysed: usize,
    /// Clips indexed by what's in them (G-X5), in every library searched.
    pub clips: usize,
}

/// Search a library with what was typed: parse, then evaluate against its catalog, marks,
/// metadata, people and the cull. `text` is the AI's phrase search (empty without one).
pub fn search(library: &Path, cat: &Catalog, input: &str, today: NaiveDate, text: &collections::PhraseSearch<'_>) -> Result<Answer> {
    let people = Directory::load(library);
    let parsed = parse(input, &vocab(cat, &people), today);
    let found = run(library, cat, &parsed.query, text, &people)?;
    let analysed = crate::ml::Store::open(library).map(|s| s.count()).unwrap_or(0);
    let clips = crate::ml::ClipIndex::existing(library).map(|i| i.count()).unwrap_or(0);
    Ok(Answer { parsed, found, shots: cat.shots().len(), analysed, clips })
}

/// The same search over another library too (the video library, when it isn't the photo library:
/// G-X5), merged into one answer. Its results carry their library's root (`Found::library`). No
/// person is in a clip, so a search for someone finds no clips there.
pub fn also_in(answer: &mut Answer, library: &Path, cat: &Catalog, text: &collections::PhraseSearch<'_>) -> Result<()> {
    let mut more = run(library, cat, &answer.parsed.query, text, &collections::NoPeople)?;
    for f in &mut more {
        f.library = Some(library.to_path_buf());
    }
    answer.found = collections::merge(std::mem::take(&mut answer.found), more);
    answer.clips += crate::ml::ClipIndex::existing(library).map(|i| i.count()).unwrap_or(0);
    Ok(())
}

/// Evaluate a query over a library (a saved collection or a parsed search).
pub fn run(
    library: &Path,
    cat: &Catalog,
    q: &Query,
    text: &collections::PhraseSearch<'_>,
    people: &dyn collections::People,
) -> Result<Vec<collections::Found>> {
    let marks = collections::Marks::load(library);
    let meta = collections::Meta::load(library);
    let sharp = || -> Result<HashSet<String>> { Ok(sharp_files(library, cat, &crate::cull::Cache::load())) };
    let src = collections::Sources { marks: &marks, meta: &meta, text, people, sharp: &sharp };
    collections::evaluate(cat, &src, q)
}

// ---------- an aesthetic hint (G-X6) ----------

/// How a picture looks to Apple's aesthetics model, as a hint beside the technical checks (sharp,
/// eyes open), never mixed into them: a well-made photo can be soft, a sharp one dull.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct AestheticHint {
    /// "striking" | "pleasing" | "ordinary" | "weak"
    pub level: String,
    /// The hint in words, with its reason.
    pub words: String,
    /// The model's own score, -1..1.
    pub score: f32,
}

/// The hint for a photo's whole-picture scores (Vision on macOS 15+); None where there are none.
pub fn aesthetic_hint(scene: Option<&crate::faces::Scene>) -> Option<AestheticHint> {
    let s = scene?;
    let score = s.aesthetic?;
    if s.utility == Some(true) {
        return Some(AestheticHint {
            level: "weak".into(),
            words: "Looks like a record shot (a screenshot, document or receipt), not a picture to show".into(),
            score,
        });
    }
    // Cut-offs from the score's spread over real photos (docs/research/faces.md "IQA"): about a
    // tenth of a shoot scores above 0.5, most between -0.2 and 0.5.
    let (level, words) = if score >= 0.5 {
        ("striking", "Striking: composition, light and subject read well (Apple's aesthetics)")
    } else if score >= 0.15 {
        ("pleasing", "Pleasing to look at (Apple's aesthetics)")
    } else if score >= -0.2 {
        ("ordinary", "An ordinary picture to look at (Apple's aesthetics); sharpness is judged apart")
    } else {
        ("weak", "Weak as a picture (Apple's aesthetics: flat light, cluttered or awkward framing)")
    };
    Some(AestheticHint { level: level.into(), words: words.into(), score })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 28).unwrap()
    }

    fn vocab() -> Vocab {
        Vocab {
            cameras: vec!["ILCE-7M5".into(), "iPhone 17 Pro".into()],
            people: vec![("7".into(), "Anna".into()), ("9".into(), "Maria Lopez".into())],
            places: None,
        }
    }

    #[test]
    fn in_and_near_a_place_by_name() {
        let v = Vocab { places: Some(std::sync::Arc::new(crate::places::tests::gazetteer())), ..vocab() };
        let p = parse("picks in Lisbon, 2025", &v, today());
        let n = p.query.near.clone().unwrap();
        assert_eq!((n.name.as_str(), n.km), ("Lisbon", 12.0));
        assert!((n.lat - 38.71667).abs() < 1e-6, "Portugal's Lisbon, the bigger one");
        assert_eq!(p.query.words, None, "nothing left over");
        let labels: Vec<&str> = p.understood.iter().map(|u| u.label.as_str()).collect();
        assert_eq!(labels, ["Picks", "In Lisbon, Portugal", "Shot in 2025"]);
        // "near" widens it; a big city may be typed in lower case.
        let n = parse("near sydney", &v, today()).query.near.unwrap();
        assert_eq!((n.name.as_str(), n.km), ("Sydney", 50.0));
        // A small place needs its capital letter: "in bondi beach" stays words, "in Bondi Beach" is the place.
        assert_eq!(parse("kids in bondi beach", &v, today()).query.near, None);
        let p = parse("kids in Bondi Beach", &v, today());
        assert_eq!(p.query.near.map(|n| n.name), Some("Bondi Beach".into()));
        assert_eq!(p.query.words.as_deref(), Some("kids"));
        assert_eq!(parse("around São Paulo", &v, today()).query.near.map(|n| n.km), Some(50.0));
        // "in focus" is still sharp; without place names "in Lisbon" is words (it finds the IPTC city).
        assert!(parse("in focus", &v, today()).query.near.is_none());
        let p = parse("in Lisbon", &vocab(), today());
        assert_eq!((p.query.near, p.query.words.as_deref()), (None, Some("in Lisbon")));
    }

    #[test]
    fn one_query_reads_real_filters_and_leaves_the_words() {
        let p = parse("sharp picks of Anna at the beach, 85mm, 2025", &vocab(), today());
        let q = &p.query;
        assert_eq!(q.people, ["7"]);
        assert_eq!(q.flags, ["pick"]);
        assert!(q.sharp);
        assert_eq!(q.focal, Some(85));
        assert_eq!((q.from.as_deref(), q.to.as_deref()), (Some("2025-01-01"), Some("2025-12-31")));
        assert_eq!(q.words.as_deref(), Some("of at the beach"));
        assert_eq!(q.text.as_deref(), Some("at the beach"));
        let labels: Vec<&str> = p.understood.iter().map(|u| u.label.as_str()).collect();
        assert_eq!(labels, ["Anna", "Sharp", "Picks", "Lens: 85 mm", "Shot in 2025"]);
        assert_eq!(p.understood[3].said, "85mm");
    }

    #[test]
    fn stars_labels_months_and_relative_dates() {
        let q = |s: &str| parse(s, &vocab(), today()).query;
        assert_eq!(q("5 stars").min_stars, Some(5));
        assert_eq!(q("★★★★").min_stars, Some(4));
        assert_eq!(q("4-star portraits").min_stars, Some(4));
        assert_eq!(q("4+ stars").min_stars, Some(4));
        assert_eq!(q("red label").labels, ["Red"]);
        let car = q("red car");
        assert!(car.labels.is_empty(), "a red car isn't a label");
        assert_eq!(car.words.as_deref(), Some("red car"));
        assert_eq!(q("november").months, [11]);
        let n = q("November 2025 baptism");
        assert_eq!((n.from.as_deref(), n.to.as_deref()), (Some("2025-11-01"), Some("2025-11-30")));
        assert_eq!(n.words.as_deref(), Some("baptism"));
        let ly = q("5-star picks from last year");
        assert_eq!((ly.from.as_deref(), ly.to.as_deref(), ly.min_stars), (Some("2025-01-01"), Some("2025-12-31"), Some(5)));
        assert_eq!(ly.words, None, "\"from\" alone isn't a search");
        let lm = q("last month");
        assert_eq!((lm.from.as_deref(), lm.to.as_deref()), (Some("2026-10-01"), Some("2026-10-31")));
        assert_eq!(q("85 mm").focal, Some(85));
    }

    #[test]
    fn the_aesthetic_hint_stands_apart_and_says_why() {
        use crate::faces::Scene;
        assert_eq!(aesthetic_hint(None), None, "no scores (Windows, Linux, older macOS): no hint");
        assert_eq!(aesthetic_hint(Some(&Scene::default())), None);
        let h = |a: f32| aesthetic_hint(Some(&Scene { aesthetic: Some(a), ..Default::default() })).unwrap().level;
        assert_eq!([h(0.7), h(0.3), h(0.0), h(-0.5)], ["striking", "pleasing", "ordinary", "weak"]);
        let u = aesthetic_hint(Some(&Scene { aesthetic: Some(0.8), utility: Some(true), ..Default::default() })).unwrap();
        assert_eq!(u.level, "weak", "a sharp screenshot is still a record shot");
        assert!(u.words.contains("record shot"));
    }

    #[test]
    fn names_of_people_and_cameras_win_over_words() {
        let p = parse("maria lopez on the iphone 17 pro", &vocab(), today());
        assert_eq!(p.query.people, ["9"]);
        assert_eq!(p.query.cameras, ["iPhone 17 Pro"]);
        assert_eq!(p.query.words, None);
        // An unknown name is a word (it may be a keyword or a folder name).
        assert_eq!(parse("Beach baptism", &vocab(), today()).query.words.as_deref(), Some("Beach baptism"));
        // File names stay words.
        assert_eq!(parse("DSC09813", &vocab(), today()).query.words.as_deref(), Some("DSC09813"));
    }
}
