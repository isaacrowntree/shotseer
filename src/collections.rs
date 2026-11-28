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
    /// Camera models; any of them.
    pub cameras: Vec<String>,
    /// Lens names; any of them.
    pub lenses: Vec<String>,
    /// Part of the folder path (a day or segment name: "Fiesta"), any case.
    pub folder: Option<String>,
    /// A phrase ("kids on the beach at sunset").
    pub text: Option<String>,
    /// Everyone named must be in the photo.
    pub people: Vec<PersonId>,
}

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

/// The shots matching `q`: each as its files' paths (library-relative, raw first), in shot order.
/// `text` answers a phrase with the matching files (best first); it's only called when the query
/// has text.
pub fn evaluate(
    cat: &Catalog,
    marks: &Marks,
    q: &Query,
    text: &dyn Fn(&str) -> Result<Vec<String>>,
    people: &dyn People,
) -> Result<Vec<Vec<String>>> {
    validate(q)?;
    let lower = |v: &[String]| v.iter().map(|s| s.to_lowercase()).collect::<HashSet<String>>();
    let (cams, lenses) = (lower(&q.cameras), lower(&q.lenses));
    let folder = q.folder.as_ref().map(|f| f.to_lowercase()).filter(|f| !f.trim().is_empty());
    // Text ranks: shots keep the phrase's order when there is one.
    let text_rank: Option<HashMap<String, usize>> = match q.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => Some(text(t)?.into_iter().enumerate().map(|(i, r)| (r, i)).collect()),
        None => None,
    };
    let mut people_sets = Vec::new();
    for p in &q.people {
        people_sets.push(people.files_of(p).unwrap_or_default());
    }
    let any = |files: &[&Record], f: &dyn Fn(&Record) -> bool| files.iter().any(|r| f(r));
    let mut out: Vec<(usize, String, Vec<String>)> = Vec::new();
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
        let day = &files[0].taken[..10.min(files[0].taken.len())];
        if q.from.as_deref().is_some_and(|f| day < f) || q.to.as_deref().is_some_and(|t| day > t) {
            continue;
        }
        if !cams.is_empty() && !any(&files, &|r| r.camera.as_ref().is_some_and(|c| cams.contains(&c.to_lowercase()))) {
            continue;
        }
        if !lenses.is_empty() && !any(&files, &|r| r.lens.as_ref().is_some_and(|l| lenses.contains(&l.to_lowercase()))) {
            continue;
        }
        if let Some(f) = &folder {
            let dir = files[0].rel.rsplit_once('/').map_or("", |(d, _)| d).to_lowercase();
            if !dir.contains(f.as_str()) {
                continue;
            }
        }
        if !people_sets.iter().all(|set| any(&files, &|r| set.contains(&r.rel))) {
            continue;
        }
        let rank = match &text_rank {
            Some(t) => match files.iter().filter_map(|r| t.get(&r.rel)).min() {
                Some(&k) => k,
                None => continue,
            },
            None => 0,
        };
        out.push((rank, files[0].taken.clone(), files.iter().map(|r| r.rel.clone()).collect()));
    }
    if text_rank.is_some() {
        out.sort_by_key(|(k, ..)| *k);
    } else {
        out.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.cmp(&b.2)));
    }
    Ok(out.into_iter().map(|(.., f)| f).collect())
}

/// Files matching a phrase, best first: SigLIP phrase search when the text encoder is installed,
/// else the shown tag it names. At most `k`.
pub fn text_files(library: &Path, phrase: &str, k: usize) -> Result<Vec<String>> {
    let store = crate::ml::Store::open(library)?;
    if crate::ml::text_available() {
        let mut enc = crate::ml::TextEncoder::load()?;
        let v = enc.embed(&[phrase])?.remove(0);
        return Ok(crate::ml::search_text(&store, &v, k)?.into_iter().map(|h| h.rel).collect());
    }
    let t = crate::ml::Tagger::load()?;
    let Some(name) = crate::ml::shown_name_for(&t, phrase) else { return Ok(vec![]) };
    Ok(crate::ml::search_tag(&store, &t, &name, k)?.into_iter().map(|(_, r)| r).collect())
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
        }
    }

    fn cat() -> Catalog {
        let files = vec![
            rec("2026/2026-11-08 Fiesta/A.ARW", "raw", "2026-11-08T20:00:00", Some("ILCE-7M5"), Some("FE 85mm F1.4 GM II")),
            rec("2026/2026-11-08 Fiesta/A.JPG", "jpeg", "2026-11-08T20:00:00", Some("ILCE-7M5"), Some("FE 85mm F1.4 GM II")),
            rec("2026/2026-11-08 Fiesta/B.JPG", "jpeg", "2026-11-08T21:00:00", Some("ILCE-7M5"), Some("FE 24-70mm F2.8 GM II")),
            rec("2026/2026-11-20/C.JPG", "jpeg", "2026-11-20T10:00:00", Some("iPhone 17 Pro"), None),
            rec("2026/2026-11-20/D.MP4", "video", "2026-11-20T10:05:00", None, None),
        ];
        Catalog {
            version: 1,
            id: "x".into(),
            files: files.into_iter().map(|r| (r.rel.clone(), r)).collect::<BTreeMap<_, _>>(),
            ..Default::default()
        }
    }

    fn ids(v: &[Vec<String>]) -> Vec<String> {
        v.iter().map(|f| f[0].rsplit('/').next().unwrap().to_string()).collect()
    }

    fn run(q: Query, marks: &Marks) -> Vec<String> {
        let no_text = |_: &str| -> Result<Vec<String>> { panic!("text not asked for") };
        ids(&evaluate(&cat(), marks, &q, &no_text, &NoPeople).unwrap())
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
        assert_eq!(run(Query { cameras: vec!["ilce-7m5".into()], ..Default::default() }, &m), ["A.ARW", "B.JPG"]);
        assert_eq!(run(Query { lenses: vec!["FE 85mm F1.4 GM II".into()], ..Default::default() }, &m), ["A.ARW"]);
        assert_eq!(run(Query { folder: Some("fiesta".into()), ..Default::default() }, &m), ["A.ARW", "B.JPG"]);
        // Combined: all must hold.
        assert!(run(Query { flags: vec!["pick".into()], min_stars: Some(1), ..Default::default() }, &m).is_empty());
    }

    #[test]
    fn text_keeps_the_phrase_order() {
        let text = |t: &str| -> Result<Vec<String>> {
            assert_eq!(t, "dancing");
            Ok(vec!["2026/2026-11-20/C.JPG".into(), "2026/2026-11-08 Fiesta/A.JPG".into(), "elsewhere/Z.JPG".into()])
        };
        let q = Query { text: Some(" dancing ".into()), ..Default::default() };
        assert_eq!(ids(&evaluate(&cat(), &Marks::default(), &q, &text, &NoPeople).unwrap()), ["C.JPG", "A.ARW"]);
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
        let t = |_: &str| -> Result<Vec<String>> { Ok(vec![]) };
        let q = |p: &[&str]| Query { people: p.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        let m = Marks::default();
        assert_eq!(ids(&evaluate(&cat(), &m, &q(&["maria"]), &t, &Fake).unwrap()), ["A.ARW", "C.JPG"]);
        assert_eq!(ids(&evaluate(&cat(), &m, &q(&["maria", "isaac"]), &t, &Fake).unwrap()), ["C.JPG"]);
        assert!(evaluate(&cat(), &m, &q(&["nobody"]), &t, &Fake).unwrap().is_empty());
        assert!(evaluate(&cat(), &m, &q(&["maria"]), &t, &NoPeople).unwrap().is_empty());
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
}
