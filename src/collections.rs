//! Smart collections: saved queries over a library, kept with it (`.siftshot/collections.json`,
//! so they travel with the drive) and evaluated over its catalog ([`crate::catalog`]), so even a
//! 50k-photo library answers without reading any photo.
//!
//! A query combines (all must hold; an empty field doesn't filter): flags, stars, colour labels,
//! shot dates, cameras, lenses (names as [`crate::lens::library_lenses`] lists them), folder name,
//! free text (SigLIP phrase search, or the tag vocabulary without a text encoder) and people.
//! People come from face identities (stream PEOPLE): until a [`People`] source is given, a query
//! naming people matches nothing.

use crate::catalog::{Catalog, Record};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A person's id as the face identity store gives it.
pub type PersonId = String;

/// Who is in which photo: the hook face identities plug into.
pub trait People {
    /// Library-relative paths of the files showing this person (None: unknown person).
    fn files_of(&self, person: &PersonId) -> Option<HashSet<String>>;
    /// The people with names, for reading names in a typed search ("Anna at the beach").
    fn named(&self) -> Vec<(PersonId, String)> {
        Vec::new()
    }
}

/// No face identities yet.
pub struct NoPeople;
impl People for NoPeople {
    fn files_of(&self, _: &PersonId) -> Option<HashSet<String>> {
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Query {
    /// "pick", "reject" or "none" (unflagged); any of them.
    pub flags: Vec<String>,
    /// At least this many stars (1–5).
    pub min_stars: Option<u8>,
    /// Lightroom label names, or "none"; any of them.
    pub labels: Vec<String>,
    /// Shot on or after this day (`YYYY-MM-DD`).
    pub from: Option<String>,
    /// Shot on or before this day (`YYYY-MM-DD`).
    pub to: Option<String>,
    /// Months of any year (1–12): "November" without a year; any of them.
    pub months: Vec<u8>,
    /// Camera models; any of them.
    pub cameras: Vec<String>,
    /// Lens names; any of them. "Unknown lens" matches photos without one.
    pub lenses: Vec<String>,
    /// Focal length in mm ("85mm"): the photo's own when known, else a lens name that covers it.
    pub focal: Option<u32>,
    /// Part of the folder path (a day or segment name: "Fiesta"), any case.
    pub folder: Option<String>,
    /// Keywords, any of them; a parent takes its children ("Places" matches "Places|Sydney").
    pub keywords: Vec<String>,
    /// Words that must all be found in what you wrote about the photo: day and segment names, the
    /// file name, keywords, IPTC title, caption and place, and text read in the picture. No AI.
    pub words: Option<String>,
    /// A phrase the picture should look like ("kids on the beach at sunset"; SigLIP). With `words`
    /// too, a photo may match either: what you wrote first, then what it looks like.
    pub text: Option<String>,
    /// Everyone named must be in the photo.
    pub people: Vec<PersonId>,
    /// Only photos the cull found sharp (in focus, not a misfire), by the day's own analysis.
    pub sharp: bool,
    /// Only the photos put in this hand-picked list (a collection made of chosen photos, as
    /// Lightroom's collections are): its id in `collection-photos.json` ([`set_list`]).
    pub list: Option<String>,
    /// Taken in or near a place ("in Lisbon", "near Sydney"): within `km` of it by GPS, or with its
    /// name in the photo's IPTC place (photos without GPS that someone named).
    pub near: Option<Near>,
}

/// A place a query is about, and how far from it counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Near {
    /// "Lisbon".
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub km: f64,
}

/// The lens filter's name for photos without lens data.
pub const UNKNOWN_LENS: &str = "Unknown lens";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub query: Query,
}

fn path(library: &Path) -> PathBuf {
    library.join(crate::library::STATE_DIR).join("collections.json")
}

/// A library's saved collections, in the order they were made.
pub fn load(library: &Path) -> Vec<Collection> {
    std::fs::read(path(library)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(library: &Path, all: &[Collection]) -> Result<()> {
    crate::xmp::write_atomic(&path(library), &serde_json::to_vec_pretty(all)?)
}

/// Save a collection (new: empty id) and return it with its id.
pub fn put(library: &Path, mut c: Collection) -> Result<Collection> {
    anyhow::ensure!(!c.name.trim().is_empty(), "a collection needs a name");
    validate(&c.query)?;
    let mut all = load(library);
    if c.id.is_empty() {
        c.id = uuid::Uuid::new_v4().to_string();
    }
    match all.iter_mut().find(|x| x.id == c.id) {
        Some(x) => *x = c.clone(),
        None => all.push(c.clone()),
    }
    save(library, &all)?;
    Ok(c)
}

pub fn remove(library: &Path, id: &str) -> Result<bool> {
    let mut all = load(library);
    let n = all.len();
    all.retain(|c| c.id != id);
    if all.len() == n {
        return Ok(false);
    }
    save(library, &all)?;
    if load_lists(library).contains_key(id) {
        set_list(library, id, &[])?;
    }
    Ok(true)
}

fn validate(q: &Query) -> Result<()> {
    for f in &q.flags {
        anyhow::ensure!(matches!(f.as_str(), "pick" | "reject" | "none"), "unknown flag {f:?} (pick, reject or none)");
    }
    if let Some(s) = q.min_stars {
        anyhow::ensure!((1..=5).contains(&s), "stars are 1 to 5");
    }
    for l in &q.labels {
        anyhow::ensure!(l == "none" || crate::library::LABELS.contains(&l.as_str()), "unknown label {l:?}");
    }
    for d in q.from.iter().chain(&q.to) {
        anyhow::ensure!(chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok(), "dates are YYYY-MM-DD, not {d:?}");
    }
    for m in &q.months {
        anyhow::ensure!((1..=12).contains(m), "months are 1 to 12");
    }
    if let Some(n) = &q.near {
        anyhow::ensure!(crate::places::valid([n.lat, n.lon]).is_some(), "a place needs a latitude and longitude");
        anyhow::ensure!(n.km > 0.0 && n.km <= 20_000.0, "a distance is more than 0 km");
    }
    Ok(())
}

/// The per-photo marks a query reads (flags, stars, labels), by library-relative path.
#[derive(Default)]
pub struct Marks {
    pub flags: HashMap<String, String>,
    pub ratings: HashMap<String, u8>,
    pub labels: HashMap<String, String>,
}

impl Marks {
    pub fn load(library: &Path) -> Marks {
        Marks {
            flags: crate::library::load_flags(library),
            ratings: crate::library::load_ratings(library),
            labels: crate::library::load_labels(library),
        }
    }
}

/// What the user (or Lightroom, or the picture itself) wrote about each photo, by library-relative
/// path: what `words` and `keywords` search; and the hand-picked lists (`list`).
#[derive(Default)]
pub struct Meta {
    pub keywords: HashMap<String, Vec<String>>,
    pub iptc: HashMap<String, crate::library::Iptc>,
    /// Text read in the picture (race bibs, signs, name cards).
    pub text_in: HashMap<String, String>,
    /// Hand-picked lists: list id → photos.
    pub lists: HashMap<String, HashSet<String>>,
}

impl Meta {
    pub fn load(library: &Path) -> Meta {
        Meta {
            keywords: crate::library::load_keywords(library),
            iptc: crate::library::load_iptc(library),
            text_in: crate::ocr::load(library),
            lists: load_lists(library).into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect(),
        }
    }
}

// ---------- hand-picked lists (a registered per-photo store, ADR 0020) ----------

/// Hand-picked collections' photos: list id → library-relative paths, in the order given.
pub const LISTS: &str = "collection-photos.json";

type Lists = std::collections::BTreeMap<String, Vec<String>>;

/// Every hand-picked list of a library.
pub fn load_lists(library: &Path) -> Lists {
    std::fs::read(library.join(crate::library::STATE_DIR).join(LISTS))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_lists(library: &Path, l: &Lists) -> Result<()> {
    crate::photo_state::save(&library.join(crate::library::STATE_DIR).join(LISTS), &serde_json::to_vec_pretty(l)?)
}

/// Set (replace) the photos of list `id`; an empty list removes it.
pub fn set_list(library: &Path, id: &str, photos: &[String]) -> Result<()> {
    let mut l = load_lists(library);
    if photos.is_empty() {
        l.remove(id);
    } else {
        let mut seen = HashSet::new();
        l.insert(id.to_string(), photos.iter().filter(|p| seen.insert(p.as_str())).cloned().collect());
    }
    save_lists(library, &l)
}

/// The store behind hand-picked lists: follows renames and moves, and drops photos that left.
pub struct ListStore;

impl crate::photo_state::PhotoStore for ListStore {
    fn name(&self) -> &'static str {
        "collection-lists"
    }
    fn entries(&self) -> &'static [&'static str] {
        &[LISTS]
    }
    fn user_state(&self) -> bool {
        true
    }
    fn travels(&self) -> crate::photo_state::Travels {
        crate::photo_state::Travels::Never("belongs to this library's collections, which don't travel")
    }
    fn keys(&self, lib: &Path) -> std::collections::BTreeSet<crate::relpath::RelPath> {
        load_lists(lib).values().flatten().filter_map(|k| crate::relpath::RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &crate::photo_state::Moves) -> Result<()> {
        let mut l = load_lists(lib);
        let mut changed = false;
        for v in l.values_mut() {
            for p in v.iter_mut() {
                if let Some(n) = moves.map_str(p) {
                    *p = n;
                    changed = true;
                }
            }
        }
        if changed { save_lists(lib, &l) } else { Ok(()) }
    }
    fn forget(&self, lib: &Path, rels: &[crate::relpath::RelPath]) -> Result<()> {
        let gone: HashSet<&str> = rels.iter().map(|r| r.as_str()).collect();
        let mut l = load_lists(lib);
        let before: usize = l.values().map(Vec::len).sum();
        for v in l.values_mut() {
            v.retain(|p| !gone.contains(p.as_str()));
        }
        l.retain(|_, v| !v.is_empty());
        if l.values().map(Vec::len).sum::<usize>() != before { save_lists(lib, &l) } else { Ok(()) }
    }
}

/// One phrase-search hit: a file (library-relative), its score (cosine, or a tag's probability),
/// and for a clip the moment that matched best (G-X5: the result opens there).
#[derive(Debug, Clone, PartialEq)]
pub struct PhraseHit {
    pub rel: String,
    pub score: f32,
    pub at: Option<f64>,
}

impl PhraseHit {
    /// A photo's hit (no moment).
    pub fn photo(rel: impl Into<String>, score: f32) -> PhraseHit {
        PhraseHit { rel: rel.into(), score, at: None }
    }
}

/// Phrase search over the pictures and clips: hits, best first.
pub type PhraseSearch<'a> = dyn Fn(&str) -> Result<Vec<PhraseHit>> + 'a;

/// Everything a query reads besides the catalog.
pub struct Sources<'a> {
    pub marks: &'a Marks,
    pub meta: &'a Meta,
    /// Phrase search over the pictures: (file, cosine), best first; empty without a text encoder.
    /// Only called when the query has `text`.
    pub text: &'a PhraseSearch<'a>,
    pub people: &'a dyn People,
    /// The files the cull found sharp; only called when the query asks for sharp photos.
    pub sharp: &'a dyn Fn() -> Result<HashSet<String>>,
}

/// How a shot came to match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
pub enum Band {
    /// The filters, and the words in what you wrote.
    Match,
    /// Looks like the phrase (a strong match).
    Looks,
    /// Might look like it (below the strong matches).
    More,
}

/// Where a shot's words were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, specta::Type)]
pub enum Why {
    Folder,
    FileName,
    Keyword,
    Caption,
    Place,
    TextInPhoto,
}

/// One matching shot: its files (library-relative, raw first), band and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub files: Vec<String>,
    pub taken: String,
    pub band: Band,
    pub why: Vec<Why>,
    pub score: Option<f32>,
    /// A clip found by what's in it: the moment that matched best, in seconds (G-X5).
    pub at: Option<f64>,
    /// Set when the files are in another library than the one searched (the video library):
    /// its root, which `files` are relative to.
    pub library: Option<std::path::PathBuf>,
}

/// Words too common to search names for ("photos of Anna at the beach").
pub const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "the", "of", "at", "in", "on", "with", "from", "by", "for", "to", "photo", "photos", "picture", "pictures", "shot",
    "shots", "shoot", "my", "me", "all", "some", "is", "are", "show",
];

/// A query's words as searched: lower case, punctuation off, stop words out.
pub fn terms(words: &str) -> Vec<String> {
    words
        .split(|c: char| c.is_whitespace() || c == ',')
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty() && !STOP_WORDS.contains(&w.as_str()))
        .collect()
}

/// Does any word of `field` start with `term`?
fn has_word(field: &str, term: &str) -> bool {
    field.split(|c: char| !c.is_alphanumeric()).any(|w| w.to_lowercase().starts_with(term))
}

/// A keyword as Lightroom users type it: `Places > Sydney` is `Places|Sydney`.
pub fn keyword_path(k: &str) -> String {
    k.split(['|', '>']).map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("|")
}

/// Does keyword `have` (a path) fall under `want` (itself or a child of it)?
pub fn keyword_under(have: &str, want: &str) -> bool {
    let (h, w) = (keyword_path(have).to_lowercase(), keyword_path(want).to_lowercase());
    !w.is_empty() && (h == w || h.starts_with(&format!("{w}|")) || h.rsplit('|').next() == Some(w.as_str()))
}

/// The focal range a lens name covers ("FE 24-70mm F2.8 GM II" → 24..=70).
pub fn lens_focal_range(name: &str) -> Option<(u32, u32)> {
    let lower = name.to_lowercase();
    let at = lower.find("mm")?;
    let head = &lower[..at];
    let start = head.rfind(|c: char| !(c.is_ascii_digit() || c == '-' || c == '.')).map_or(0, |i| i + 1);
    let spec = &head[start..];
    let mut it = spec.split('-').filter_map(|n| n.parse::<f32>().ok());
    let lo = it.next()?;
    let hi = it.next().unwrap_or(lo);
    Some((lo.round() as u32, hi.round() as u32))
}

fn focal_matches(files: &[&Record], mm: u32) -> bool {
    files.iter().any(|r| match r.focal {
        Some(f) => (f - mm as f32).abs() < 1.0,
        None => r.lens.as_deref().and_then(lens_focal_range).is_some_and(|(lo, hi)| (lo..=hi).contains(&mm)),
    })
}

/// Where each of `terms` is found among the shot's names and metadata; None if any term is missing.
fn words_match(files: &[&Record], meta: &Meta, terms: &[String]) -> Option<Vec<Why>> {
    let mut why = Vec::new();
    for t in terms {
        let mut found = false;
        for r in files {
            let (dir, name) = r.rel.rsplit_once('/').unwrap_or(("", &r.rel));
            let stem = name.rsplit_once('.').map_or(name, |(s, _)| s).to_lowercase();
            // Skip the year folder: "2025" is a date filter, not a name.
            let folders = dir.split('/').filter(|c| !(c.len() == 4 && c.chars().all(|d| d.is_ascii_digit())));
            let mut hit = |w: Why| {
                found = true;
                if !why.contains(&w) {
                    why.push(w);
                }
            };
            if folders.clone().any(|f| has_word(f, t)) {
                hit(Why::Folder);
            }
            if stem.contains(t.as_str()) {
                hit(Why::FileName);
            }
            if meta.keywords.get(&r.rel).is_some_and(|ks| ks.iter().any(|k| has_word(k, t))) {
                hit(Why::Keyword);
            }
            if let Some(i) = meta.iptc.get(&r.rel) {
                if [&i.title, &i.caption, &i.headline].into_iter().flatten().any(|f| has_word(f, t)) {
                    hit(Why::Caption);
                }
                if [&i.location, &i.city, &i.state, &i.country].into_iter().flatten().any(|f| has_word(f, t)) {
                    hit(Why::Place);
                }
            }
            if meta.text_in.get(&r.rel).is_some_and(|x| has_word(x, t)) {
                hit(Why::TextInPhoto);
            }
        }
        if !found {
            return None;
        }
    }
    why.sort();
    Some(why)
}

/// How many of a phrase search's scores (best first) are strong matches: those before the
/// sharpest drop among the scores near the best, or all of those when there's no clear drop.
/// The rest are shown apart as "might match", so a count means something (J4-06).
pub fn strong_count(scores: &[f32]) -> usize {
    /// Scores this close to the best are candidates for "strong" (SigLIP cosines).
    const SPREAD: f32 = 0.05;
    /// A drop at least this big ends the strong matches.
    const DROP: f32 = 0.012;
    let Some(&top) = scores.first() else { return 0 };
    let near = scores.iter().take_while(|s| top - **s <= SPREAD).count();
    let mut cut = near;
    let mut best = DROP;
    for i in 1..near {
        let d = scores[i - 1] - scores[i];
        if d >= best {
            best = d;
            cut = i;
        }
    }
    cut.max(1)
}

/// The shots matching `q`, each with its files (library-relative, raw first). Shots that pass the
/// filters and whose words are found come first in shot order (`Band::Match`); with a phrase,
/// shots that only look like it follow, best first, split into strong and weaker matches.
pub fn evaluate(cat: &Catalog, src: &Sources, q: &Query) -> Result<Vec<Found>> {
    validate(q)?;
    let marks = src.marks;
    let lower = |v: &[String]| v.iter().map(|s| s.to_lowercase()).collect::<HashSet<String>>();
    let (cams, lenses) = (lower(&q.cameras), lower(&q.lenses));
    let unknown_lens = lenses.contains(&UNKNOWN_LENS.to_lowercase());
    let folder = q.folder.as_ref().map(|f| f.to_lowercase()).filter(|f| !f.trim().is_empty());
    let words = q.words.as_deref().map(terms).filter(|t| !t.is_empty());
    let phrase = q.text.as_deref().map(str::trim).filter(|t| !t.is_empty());
    let text_hits: Option<HashMap<String, (f32, Option<f64>)>> = match phrase {
        Some(t) => Some((src.text)(t)?.into_iter().map(|h| (h.rel, (h.score, h.at))).collect()),
        None => None,
    };
    let sharp = if q.sharp { Some((src.sharp)()?) } else { None };
    let mut people_sets = Vec::new();
    for p in &q.people {
        people_sets.push(src.people.files_of(p).unwrap_or_default());
    }
    let any = |files: &[&Record], f: &dyn Fn(&Record) -> bool| files.iter().any(|r| f(r));
    let mut matched: Vec<Found> = Vec::new();
    let mut looks: Vec<Found> = Vec::new();
    for (_, files) in cat.shots() {
        let fl = |r: &Record| marks.flags.get(&r.rel).map(String::as_str);
        if !q.flags.is_empty()
            && !q.flags.iter().any(|want| match want.as_str() {
                "none" => files.iter().all(|r| fl(r).is_none()),
                w => any(&files, &|r| fl(r) == Some(w)),
            })
        {
            continue;
        }
        if let Some(min) = q.min_stars
            && !any(&files, &|r| marks.ratings.get(&r.rel).is_some_and(|s| *s >= min))
        {
            continue;
        }
        if !q.labels.is_empty() {
            let lab = |r: &Record| marks.labels.get(&r.rel).map(String::as_str);
            let ok = q.labels.iter().any(|want| match want.as_str() {
                "none" => files.iter().all(|r| lab(r).is_none()),
                w => any(&files, &|r| lab(r) == Some(w)),
            });
            if !ok {
                continue;
            }
        }
        if let Some(id) = &q.list
            && !src.meta.lists.get(id).is_some_and(|set| files.iter().any(|r| set.contains(&r.rel)))
        {
            continue;
        }
        let day = &files[0].taken[..10.min(files[0].taken.len())];
        if q.from.as_deref().is_some_and(|f| day < f) || q.to.as_deref().is_some_and(|t| day > t) {
            continue;
        }
        if !q.months.is_empty() && !day.get(5..7).and_then(|m| m.parse::<u8>().ok()).is_some_and(|m| q.months.contains(&m)) {
            continue;
        }
        if !cams.is_empty() && !any(&files, &|r| r.camera.as_ref().is_some_and(|c| cams.contains(&c.to_lowercase()))) {
            continue;
        }
        if !lenses.is_empty()
            && !(any(&files, &|r| r.lens.as_ref().is_some_and(|l| lenses.contains(&l.to_lowercase())))
                || unknown_lens && files.iter().all(|r| r.lens.is_none()))
        {
            continue;
        }
        if let Some(mm) = q.focal
            && !focal_matches(&files, mm)
        {
            continue;
        }
        if let Some(f) = &folder {
            let dir = files[0].rel.rsplit_once('/').map_or("", |(d, _)| d).to_lowercase();
            if !dir.contains(f.as_str()) {
                continue;
            }
        }
        if let Some(n) = &q.near {
            let name = crate::places::index::fold(&n.name);
            let named = |i: &crate::library::Iptc| {
                [&i.location, &i.city, &i.state, &i.country].into_iter().flatten().any(|f| crate::places::index::fold(f).contains(&name))
            };
            if !any(&files, &|r| {
                r.gps.is_some_and(|g| crate::places::distance_km(g, [n.lat, n.lon]) <= n.km) || src.meta.iptc.get(&r.rel).is_some_and(named)
            }) {
                continue;
            }
        }
        if !q.keywords.is_empty()
            && !any(&files, &|r| {
                src.meta.keywords.get(&r.rel).is_some_and(|ks| ks.iter().any(|k| q.keywords.iter().any(|w| keyword_under(k, w))))
            })
        {
            continue;
        }
        if let Some(set) = &sharp
            && !any(&files, &|r| set.contains(&r.rel))
        {
            continue;
        }
        if !people_sets.iter().all(|set| any(&files, &|r| set.contains(&r.rel))) {
            continue;
        }
        let rels: Vec<String> = files.iter().map(|r| r.rel.clone()).collect();
        let taken = files[0].taken.clone();
        let best = text_hits
            .as_ref()
            .and_then(|t| files.iter().filter_map(|r| t.get(&r.rel)).copied().reduce(|a, b| if b.0 > a.0 { b } else { a }));
        let (score, at) = (best.map(|b| b.0), best.and_then(|b| b.1));
        let found = |band, why, score| Found { files: rels.clone(), taken: taken.clone(), band, why, score, at, library: None };
        match (&words, &text_hits) {
            (None, None) => matched.push(found(Band::Match, vec![], None)),
            _ => {
                if let Some(why) = words.as_ref().and_then(|w| words_match(&files, src.meta, w)) {
                    matched.push(found(Band::Match, why, score));
                } else if let Some(s) = score {
                    looks.push(found(Band::Looks, vec![], Some(s)));
                }
            }
        }
    }
    matched.sort_by(|a, b| a.taken.cmp(&b.taken).then(a.files.cmp(&b.files)));
    looks.sort_by(|a, b| b.score.unwrap_or(0.0).total_cmp(&a.score.unwrap_or(0.0)).then(a.files.cmp(&b.files)));
    let strong = strong_count(&looks.iter().map(|f| f.score.unwrap_or(0.0)).collect::<Vec<_>>());
    for f in looks.iter_mut().skip(strong) {
        f.band = Band::More;
    }
    matched.extend(looks);
    Ok(matched)
}

/// Two searches' results as one (the photo library's and the video library's, G-X5): what you
/// wrote in shot order, then everything that only looks like it best first, split again at the
/// sharpest drop.
pub fn merge(a: Vec<Found>, b: Vec<Found>) -> Vec<Found> {
    let (mut matched, mut looks): (Vec<Found>, Vec<Found>) = a.into_iter().chain(b).partition(|f| f.band == Band::Match);
    matched.sort_by(|a, b| a.taken.cmp(&b.taken).then(a.files.cmp(&b.files)));
    looks.sort_by(|a, b| b.score.unwrap_or(0.0).total_cmp(&a.score.unwrap_or(0.0)).then(a.files.cmp(&b.files)));
    let strong = strong_count(&looks.iter().map(|f| f.score.unwrap_or(0.0)).collect::<Vec<_>>());
    for (i, f) in looks.iter_mut().enumerate() {
        f.band = if i < strong { Band::Looks } else { Band::More };
    }
    matched.extend(looks);
    matched
}

/// Phrase search over a library's pictures and clips: hits, best first, at most `k` of each. SigLIP's
/// text encoder when installed; else the shown tag the phrase names (its probability as the score).
pub fn text_files(library: &Path, phrase: &str, k: usize) -> Result<Vec<PhraseHit>> {
    if crate::ml::text_available() {
        let mut enc = crate::ml::TextEncoder::load()?;
        let v = enc.embed(&[phrase])?.remove(0);
        return phrase_hits_for(library, &v, k);
    }
    let Ok(t) = crate::ml::Tagger::load() else { return Ok(vec![]) };
    tag_hits_for(library, &t, phrase, k)
}

/// A phrase's text vector against a library's photos and clips (G-X5): best first, photos and
/// clips scored alike (the same model's cosine), a clip by its best moment.
pub fn phrase_hits_for(library: &Path, text: &[f32], k: usize) -> Result<Vec<PhraseHit>> {
    let mut out: Vec<PhraseHit> = match crate::ml::Store::open(library) {
        Ok(store) => crate::ml::search_text(&store, text, k)?.into_iter().map(|h| PhraseHit::photo(h.rel, h.score)).collect(),
        Err(_) => vec![],
    };
    if let Some(idx) = crate::ml::ClipIndex::existing(library) {
        out.extend(crate::ml::search_text_clips(&idx, text, k)?.into_iter().map(|h| PhraseHit {
            rel: h.rel,
            score: h.score,
            at: Some(h.at),
        }));
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    Ok(out)
}

/// The tag search for a phrase (no text encoder): photos and clips carrying the shown tag it
/// names, the tag's probability as the score.
pub fn tag_hits_for(library: &Path, t: &crate::ml::Tagger, phrase: &str, k: usize) -> Result<Vec<PhraseHit>> {
    let Some(name) = crate::ml::shown_name_for(t, &phrase.to_lowercase()) else { return Ok(vec![]) };
    let mut out: Vec<PhraseHit> = match crate::ml::Store::open(library) {
        Ok(store) => crate::ml::search_tag(&store, t, &name, k)?.into_iter().map(|(p, r)| PhraseHit::photo(r, p)).collect(),
        Err(_) => vec![],
    };
    if let Some(idx) = crate::ml::ClipIndex::existing(library) {
        out.extend(crate::ml::search_tag_clips(&idx, t, &name, k)?.into_iter().map(|h| PhraseHit {
            rel: h.rel,
            score: h.score,
            at: Some(h.at),
        }));
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn rec(rel: &str, kind: &str, taken: &str, camera: Option<&str>, lens: Option<&str>) -> Record {
        Record {
            rel: rel.into(),
            size: 1,
            mtime: 1,
            kind: kind.into(),
            taken: taken.into(),
            camera: camera.map(Into::into),
            lens: lens.map(Into::into),
            focal: None,
            gps: None,
            side: None,
        }
    }

    fn cat() -> Catalog {
        let mut files = vec![
            rec("2026/2026-11-08 Fiesta/A.ARW", "raw", "2026-11-08T20:00:00", Some("ILCE-7M5"), Some("FE 85mm F1.4 GM II")),
            rec("2026/2026-11-08 Fiesta/A.JPG", "jpeg", "2026-11-08T20:00:00", Some("ILCE-7M5"), Some("FE 85mm F1.4 GM II")),
            rec("2026/2026-11-08 Fiesta/B.JPG", "jpeg", "2026-11-08T21:00:00", Some("ILCE-7M5"), Some("FE 24-70mm F2.8 GM II")),
            rec("2026/2026-11-20/C.JPG", "jpeg", "2026-11-20T10:00:00", Some("iPhone 17 Pro"), None),
            rec("2026/2026-11-20/D.MP4", "video", "2026-11-20T10:05:00", None, None),
        ];
        files[2].focal = Some(35.0); // shot at 35 on the 24-70
        Catalog {
            version: 1,
            id: "x".into(),
            files: files.into_iter().map(|r| (r.rel.clone(), r)).collect::<BTreeMap<_, _>>(),
            ..Default::default()
        }
    }

    fn ids(v: &[Found]) -> Vec<String> {
        v.iter().map(|f| f.files[0].rsplit('/').next().unwrap().to_string()).collect()
    }

    fn no_text(_: &str) -> Result<Vec<PhraseHit>> {
        panic!("text not asked for")
    }
    fn no_sharp() -> Result<HashSet<String>> {
        panic!("sharpness not asked for")
    }

    fn eval(q: &Query, marks: &Marks, meta: &Meta) -> Vec<Found> {
        let src = Sources { marks, meta, text: &no_text, people: &NoPeople, sharp: &no_sharp };
        evaluate(&cat(), &src, q).unwrap()
    }

    fn run(q: Query, marks: &Marks) -> Vec<String> {
        ids(&eval(&q, marks, &Meta::default()))
    }

    #[test]
    fn every_field_filters_and_empty_fields_do_not() {
        let mut m = Marks::default();
        m.flags.insert("2026/2026-11-08 Fiesta/A.JPG".into(), "pick".into()); // flag on the JPEG of a raw+JPEG shot
        m.flags.insert("2026/2026-11-20/C.JPG".into(), "reject".into());
        m.ratings.insert("2026/2026-11-08 Fiesta/B.JPG".into(), 4);
        m.ratings.insert("2026/2026-11-20/C.JPG".into(), 2);
        m.labels.insert("2026/2026-11-20/D.MP4".into(), "Red".into());
        assert_eq!(run(Query::default(), &m), ["A.ARW", "B.JPG", "C.JPG", "D.MP4"]);
        assert_eq!(run(Query { flags: vec!["pick".into()], ..Default::default() }, &m), ["A.ARW"]);
        assert_eq!(run(Query { flags: vec!["none".into()], ..Default::default() }, &m), ["B.JPG", "D.MP4"]);
        assert_eq!(run(Query { min_stars: Some(3), ..Default::default() }, &m), ["B.JPG"]);
        assert_eq!(run(Query { labels: vec!["Red".into()], ..Default::default() }, &m), ["D.MP4"]);
        assert_eq!(run(Query { labels: vec!["none".into()], ..Default::default() }, &m), ["A.ARW", "B.JPG", "C.JPG"]);
        assert_eq!(run(Query { from: Some("2026-11-09".into()), ..Default::default() }, &m), ["C.JPG", "D.MP4"]);
        assert_eq!(run(Query { to: Some("2026-11-08".into()), ..Default::default() }, &m), ["A.ARW", "B.JPG"]);
        assert_eq!(run(Query { months: vec![11], ..Default::default() }, &m).len(), 4);
        assert!(run(Query { months: vec![3], ..Default::default() }, &m).is_empty());
        assert_eq!(run(Query { cameras: vec!["ilce-7m5".into()], ..Default::default() }, &m), ["A.ARW", "B.JPG"]);
        assert_eq!(run(Query { lenses: vec!["FE 85mm F1.4 GM II".into()], ..Default::default() }, &m), ["A.ARW"]);
        assert_eq!(run(Query { folder: Some("fiesta".into()), ..Default::default() }, &m), ["A.ARW", "B.JPG"]);
        // Combined: all must hold.
        assert!(run(Query { flags: vec!["pick".into()], min_stars: Some(1), ..Default::default() }, &m).is_empty());
    }

    #[test]
    fn unknown_lens_matches_photos_without_one() {
        // J4-16: "Unknown lens" in the lens list matched nothing.
        assert_eq!(run(Query { lenses: vec![UNKNOWN_LENS.into()], ..Default::default() }, &Marks::default()), ["C.JPG", "D.MP4"]);
    }

    #[test]
    fn focal_length_from_the_photo_else_the_lens_name() {
        let q = |mm| Query { focal: Some(mm), ..Default::default() };
        let m = Marks::default();
        assert_eq!(run(q(85), &m), ["A.ARW"], "a prime's name says 85");
        assert_eq!(run(q(35), &m), ["B.JPG"], "the zoom's own focal length wins over its range");
        assert!(run(q(50), &m).is_empty(), "B was shot at 35, not 50");
        assert_eq!(lens_focal_range("FE 24-70mm F2.8 GM II"), Some((24, 70)));
        assert_eq!(lens_focal_range("E 18-135mm"), Some((18, 135)));
        assert_eq!(lens_focal_range("XF56mmF1.2 R"), Some((56, 56)));
    }

    #[test]
    fn words_are_found_in_names_keywords_captions_places_and_text_in_the_picture() {
        // J4-01, J10-04: what the user wrote is searchable without the AI.
        let mut meta = Meta::default();
        meta.keywords.insert("2026/2026-11-20/C.JPG".into(), vec!["Places|Sydney".into(), "Portfolio".into()]);
        meta.iptc.insert(
            "2026/2026-11-08 Fiesta/B.JPG".into(),
            crate::library::Iptc { caption: Some("Maria dancing salsa".into()), city: Some("Bondi".into()), ..Default::default() },
        );
        meta.text_in.insert("2026/2026-11-20/D.MP4".into(), "RUNNER 1234".into());
        let w = |s: &str| ids(&eval(&Query { words: Some(s.into()), ..Default::default() }, &Marks::default(), &meta));
        assert_eq!(w("fiesta"), ["A.ARW", "B.JPG"], "the day's name");
        assert_eq!(w("photos from the Fiesta"), ["A.ARW", "B.JPG"], "joining words don't count");
        assert_eq!(w("b"), ["B.JPG"], "the file name");
        assert_eq!(w("sydney"), ["C.JPG"], "a keyword's leaf");
        assert_eq!(w("salsa"), ["B.JPG"], "the caption");
        assert_eq!(w("bondi"), ["B.JPG"], "the place");
        assert_eq!(w("1234"), ["D.MP4"], "text read in the picture");
        assert_eq!(w("fiesta salsa"), ["B.JPG"], "every word must be found");
        let f = eval(&Query { words: Some("fiesta salsa".into()), ..Default::default() }, &Marks::default(), &meta);
        assert_eq!(f[0].why, [Why::Folder, Why::Caption]);
        assert_eq!(f[0].band, Band::Match);
        // Keywords: a parent takes its children; Lightroom's `>` is `|`.
        let k = |s: &str| run_meta(Query { keywords: vec![s.into()], ..Default::default() }, &meta);
        assert_eq!(k("Places"), ["C.JPG"]);
        assert_eq!(k("Places > Sydney"), ["C.JPG"]);
        assert_eq!(k("sydney"), ["C.JPG"]);
        assert!(k("Place").is_empty(), "no partial names");
    }

    #[test]
    fn near_a_place_by_gps_or_by_the_place_someone_wrote() {
        let mut c = cat();
        c.files.get_mut("2026/2026-11-08 Fiesta/A.ARW").unwrap().gps = Some([38.7139, -9.1394]); // Lisbon, Baixa
        c.files.get_mut("2026/2026-11-20/C.JPG").unwrap().gps = Some([-33.86, 151.21]); // Sydney
        let mut meta = Meta::default();
        meta.iptc.insert("2026/2026-11-08 Fiesta/B.JPG".into(), crate::library::Iptc { city: Some("Lisbon".into()), ..Default::default() });
        let src = Sources { marks: &Marks::default(), meta: &meta, text: &no_text, people: &NoPeople, sharp: &no_sharp };
        let near = |name: &str, lat: f64, lon: f64, km: f64| {
            ids(&evaluate(&c, &src, &Query { near: Some(Near { name: name.into(), lat, lon, km }), ..Default::default() }).unwrap())
        };
        assert_eq!(near("Lisbon", 38.71667, -9.13333, 12.0), ["A.ARW", "B.JPG"], "by GPS, and named Lisbon without GPS");
        assert_eq!(near("Sydney", -33.86785, 151.20732, 25.0), ["C.JPG"]);
        assert!(near("Porto", 41.15, -8.61, 12.0).is_empty(), "Lisbon is 270 km from Porto");
        assert_eq!(near("Porto", 41.15, -8.61, 300.0), ["A.ARW"], "but near enough at 300 km");
        let bad = Query { near: Some(Near { name: "x".into(), lat: 100.0, lon: 0.0, km: 1.0 }), ..Default::default() };
        assert!(evaluate(&c, &src, &bad).is_err());
    }

    fn run_meta(q: Query, meta: &Meta) -> Vec<String> {
        ids(&eval(&q, &Marks::default(), meta))
    }

    #[test]
    fn what_you_wrote_comes_first_then_what_it_looks_like_split_at_the_drop() {
        let mut meta = Meta::default();
        meta.keywords.insert("2026/2026-11-20/C.JPG".into(), vec!["beach".into()]);
        let text = |t: &str| -> Result<Vec<PhraseHit>> {
            assert_eq!(t, "beach");
            Ok(vec![
                PhraseHit::photo("2026/2026-11-08 Fiesta/B.JPG", 0.21),
                PhraseHit::photo("2026/2026-11-20/C.JPG", 0.20),
                PhraseHit::photo("2026/2026-11-08 Fiesta/A.JPG", 0.205),
                PhraseHit { rel: "2026/2026-11-20/D.MP4".into(), score: 0.17, at: Some(12.0) },
            ])
        };
        let src = Sources { marks: &Marks::default(), meta: &meta, text: &text, people: &NoPeople, sharp: &no_sharp };
        let q = Query { words: Some("beach".into()), text: Some("beach".into()), ..Default::default() };
        let f = evaluate(&cat(), &src, &q).unwrap();
        assert_eq!(ids(&f), ["C.JPG", "B.JPG", "A.ARW", "D.MP4"]);
        assert_eq!(f.iter().map(|x| x.band).collect::<Vec<_>>(), [Band::Match, Band::Looks, Band::Looks, Band::More]);
        // G-X5: a clip found by what's in it opens at the moment that matched.
        assert_eq!(f.iter().map(|x| x.at).collect::<Vec<_>>(), [None, None, None, Some(12.0)]);
        // Filters still hold for what only looks like it.
        let q2 = Query { cameras: vec!["ILCE-7M5".into()], ..q };
        assert_eq!(ids(&evaluate(&cat(), &src, &q2).unwrap()), ["B.JPG", "A.ARW"]);
    }

    #[test]
    fn two_libraries_merge_into_one_answer() {
        // G-X5: the photo library's answer and the video library's, as one.
        let f = |name: &str, taken: &str, band, score: Option<f32>, at: Option<f64>| Found {
            files: vec![name.to_string()],
            taken: taken.into(),
            band,
            why: vec![],
            score,
            at,
            library: at.map(|_| std::path::PathBuf::from("/Videos")),
        };
        let photos = vec![f("B.JPG", "2026-11-08T21:00:00", Band::Match, None, None), f("A.JPG", "", Band::Looks, Some(0.21), None)];
        let clips = vec![f("C.MP4", "", Band::Looks, Some(0.215), Some(4.0)), f("D.MP4", "", Band::Looks, Some(0.12), Some(0.0))];
        let m = merge(photos, clips);
        assert_eq!(ids(&m), ["B.JPG", "C.MP4", "A.JPG", "D.MP4"], "what you wrote first, then by look across both");
        assert_eq!(m.iter().map(|x| x.band).collect::<Vec<_>>(), [Band::Match, Band::Looks, Band::Looks, Band::More]);
        assert_eq!(m[1].at, Some(4.0));
        assert_eq!(m[1].library.as_deref(), Some(std::path::Path::new("/Videos")), "a clip keeps its library");
    }

    #[test]
    fn strong_matches_end_at_the_sharpest_drop() {
        // J4-06: not "600 photos" for every phrase.
        assert_eq!(strong_count(&[]), 0);
        assert_eq!(strong_count(&[0.30, 0.295, 0.29, 0.20, 0.19]), 3);
        assert_eq!(strong_count(&[0.30, 0.299, 0.298, 0.297]), 4, "no clear drop: everything near the best");
        assert_eq!(strong_count(&[0.30, 0.20, 0.199]), 1, "far below the best is never strong");
        assert_eq!(strong_count(&[0.12, 0.118, 0.10, 0.098, 0.097]), 2);
    }

    #[test]
    fn sharp_asks_the_cull() {
        let sharp = || -> Result<HashSet<String>> { Ok(["2026/2026-11-08 Fiesta/A.JPG".to_string()].into()) };
        let src = Sources { marks: &Marks::default(), meta: &Meta::default(), text: &no_text, people: &NoPeople, sharp: &sharp };
        assert_eq!(ids(&evaluate(&cat(), &src, &Query { sharp: true, ..Default::default() }).unwrap()), ["A.ARW"]);
    }

    #[test]
    fn text_keeps_the_phrase_order() {
        let text = |t: &str| -> Result<Vec<PhraseHit>> {
            assert_eq!(t, "dancing");
            Ok(vec![
                PhraseHit::photo("2026/2026-11-20/C.JPG", 0.3),
                PhraseHit::photo("2026/2026-11-08 Fiesta/A.JPG", 0.29),
                PhraseHit::photo("elsewhere/Z.JPG", 0.28),
            ])
        };
        let src = Sources { marks: &Marks::default(), meta: &Meta::default(), text: &text, people: &NoPeople, sharp: &no_sharp };
        let q = Query { text: Some(" dancing ".into()), ..Default::default() };
        assert_eq!(ids(&evaluate(&cat(), &src, &q).unwrap()), ["C.JPG", "A.ARW"]);
    }

    struct Fake;
    impl People for Fake {
        fn files_of(&self, p: &PersonId) -> Option<HashSet<String>> {
            match p.as_str() {
                "maria" => Some(["2026/2026-11-08 Fiesta/A.JPG".to_string(), "2026/2026-11-20/C.JPG".into()].into()),
                "isaac" => Some(["2026/2026-11-20/C.JPG".to_string()].into()),
                _ => None,
            }
        }
    }

    #[test]
    fn people_must_all_be_there_and_unknown_people_match_nothing() {
        let q = |p: &[&str]| Query { people: p.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        let (m, meta) = (Marks::default(), Meta::default());
        let with = |people: &dyn People, q: &Query| {
            ids(&evaluate(&cat(), &Sources { marks: &m, meta: &meta, text: &no_text, people, sharp: &no_sharp }, q).unwrap())
        };
        assert_eq!(with(&Fake, &q(&["maria"])), ["A.ARW", "C.JPG"]);
        assert_eq!(with(&Fake, &q(&["maria", "isaac"])), ["C.JPG"]);
        assert!(with(&Fake, &q(&["nobody"])).is_empty());
        assert!(with(&NoPeople, &q(&["maria"])).is_empty());
    }

    #[test]
    fn saved_with_the_library_and_checked() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".siftshot")).unwrap();
        let c = put(
            d.path(),
            Collection { id: String::new(), name: "Best of Fiesta".into(), query: Query { min_stars: Some(4), ..Default::default() } },
        )
        .unwrap();
        assert!(!c.id.is_empty());
        let mut c2 = c.clone();
        c2.name = "Fiesta picks".into();
        put(d.path(), c2).unwrap();
        assert_eq!(load(d.path()).iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Fiesta picks"]);
        assert!(
            put(d.path(), Collection { id: String::new(), name: "x".into(), query: Query { min_stars: Some(9), ..Default::default() } })
                .is_err()
        );
        assert!(
            put(
                d.path(),
                Collection { id: String::new(), name: "x".into(), query: Query { from: Some("8/11/2026".into()), ..Default::default() } }
            )
            .is_err()
        );
        assert!(remove(d.path(), &c.id).unwrap());
        assert!(load(d.path()).is_empty());
    }

    /// A hand-picked list (Lightroom's static collections): only its photos match, and the list
    /// follows renames and drops photos that leave, through the registry (ADR 0020).
    #[test]
    fn hand_picked_lists_match_their_photos_and_follow_moves() {
        use crate::photo_state::PhotoStore;
        let t = tempfile::tempdir().unwrap();
        let lib = t.path();
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        set_list(lib, "best", &["2026/2026-11-20/C.JPG".into(), "2026/2026-11-08 Fiesta/A.JPG".into(), "2026/2026-11-20/C.JPG".into()])
            .unwrap();
        assert_eq!(load_lists(lib)["best"].len(), 2, "no photo twice");
        let meta = Meta::load(lib);
        let q = Query { list: Some("best".into()), ..Default::default() };
        let src = Sources { marks: &Marks::default(), meta: &meta, text: &no_text, people: &NoPeople, sharp: &no_sharp };
        assert_eq!(ids(&evaluate(&cat(), &src, &q).unwrap()), ["A.ARW", "C.JPG"], "a shot matches by any of its files");
        let none = Query { list: Some("other".into()), ..Default::default() };
        assert!(evaluate(&cat(), &src, &none).unwrap().is_empty(), "an unknown list matches nothing");
        let moves = crate::photo_state::Moves::folder(
            crate::relpath::RelPath::parse("2026/2026-11-20").unwrap(),
            crate::relpath::RelPath::parse("2026/2026-11-20 Beach").unwrap(),
        );
        ListStore.rekey(lib, &moves).unwrap();
        assert_eq!(load_lists(lib)["best"][0], "2026/2026-11-20 Beach/C.JPG");
        ListStore.forget(lib, &[crate::relpath::RelPath::parse("2026/2026-11-20 Beach/C.JPG").unwrap()]).unwrap();
        assert_eq!(load_lists(lib)["best"], ["2026/2026-11-08 Fiesta/A.JPG"]);
        // Removing the collection drops its list.
        let c = put(lib, Collection { id: "best".into(), name: "Best".into(), query: q }).unwrap();
        remove(lib, &c.id).unwrap();
        assert!(!load_lists(lib).contains_key("best"));
    }
}
