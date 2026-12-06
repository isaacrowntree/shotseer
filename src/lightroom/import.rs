//! Bring a Lightroom Classic catalog's work into a Shotseer library (`shotseer lightroom import`,
//! ADR 0019 "Lightroom catalog import, CLI/agent driven"): flags, stars, colour labels, keywords
//! (with their hierarchy), captions and IPTC places, and static collections (as hand-picked
//! Shotseer collections), for the photos the library has. Nothing is moved or copied.
//!
//! **The catalog is only ever read.** It's opened read-only and immutable; while Lightroom has it
//! open (a `.lrcat.lock`, or a `-journal`/`-wal` beside it) a private copy is read instead, so a
//! half-written transaction is never seen and Lightroom's file is never touched.
//!
//! **Shotseer's newer work wins.** Each kind (flag, stars, label, keywords, IPTC) goes through the
//! same rule as sync ([`crate::records::Records::merge`]): Lightroom's value, timed by the photo's
//! `Adobe_images.touchTime`, replaces Shotseer's only when Shotseer's last change of that kind is
//! older; otherwise Shotseer's is kept and reported. Lightroom never clears a Shotseer mark (an
//! unflagged photo in Lightroom leaves Shotseer's flag alone), keywords are added to Shotseer's,
//! and IPTC fields Lightroom has are laid over Shotseer's.
//!
//! Schema (the tables and columns read): `AgLibraryRootFolder(absolutePath)`,
//! `AgLibraryFolder(pathFromRoot, rootFolder)`, `AgLibraryFile(idx_filename, folder)`,
//! `Adobe_images(rootFile, pick 1/0/-1, rating, colorLabels, touchTime, masterImage)`,
//! `AgLibraryKeyword(name, parent)`, `AgLibraryKeywordImage(image, tag)`,
//! `AgLibraryCollection(name, parent, creationId, systemOnly)`, `AgLibraryCollectionImage(collection,
//! image, positionInCollection)`, `AgLibraryIPTC(image, caption, copyright)`,
//! `AgHarvestedIptcMetadata(image, cityRef, stateRef, countryRef, locationRef, creatorRef)` →
//! `AgInternedIptc{City,State,Country,Location,Creator}(id_local, value)`. Folder, file, image,
//! keyword and collection tables and the pick encoding follow lrcat-extractor's format notes
//! (https://github.com/hfiguiere/lrcat-extractor, `doc/lrcat_format.md`, Lightroom 4–6) and the
//! folder tables `lightroom::relink` already writes; `colorLabels`, `touchTime` (seconds since
//! 2001-01-01, Lightroom's Cocoa epoch) and the IPTC tables are from community catalog queries and
//! not confirmed against a current catalog here, so every one of those reads degrades: a missing
//! table or column skips that part with a note, never the import.

use crate::library::{self, Iptc};
use crate::records::{Outcome, Record, Records};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Seconds between the Unix epoch and 2001-01-01 (Lightroom's `touchTime` epoch).
const COCOA_EPOCH: f64 = 978_307_200.0;

/// A catalog opened for reading, and the private copy it was read from (removed when dropped).
pub struct Opened {
    pub conn: Connection,
    /// Lightroom had the catalog open: this copy was read instead.
    pub copy: Option<PathBuf>,
}

impl Drop for Opened {
    fn drop(&mut self) {
        if let Some(c) = &self.copy
            && let Some(dir) = c.parent()
        {
            // Close the copy before removing it: Windows won't delete a file that's still open, and the
            // fields drop only after this.
            if let Ok(nothing) = Connection::open_in_memory() {
                drop(std::mem::replace(&mut self.conn, nothing));
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn beside(catalog: &Path, suffix: &str) -> PathBuf {
    let mut s = catalog.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Is Lightroom (or anything) in the middle of using the catalog?
pub fn in_use(catalog: &Path) -> bool {
    super::lock_file(catalog).exists() || beside(catalog, "-journal").exists() || beside(catalog, "-wal").exists()
}

/// `file:` URI for SQLite (percent-encoding what a URI would misread).
fn uri(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file:");
    if !s.starts_with('/') {
        out.push('/'); // C:/… → file:/C:/…
    }
    for ch in s.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '?' => out.push_str("%3f"),
            '#' => out.push_str("%23"),
            c => out.push(c),
        }
    }
    out
}

/// Open a catalog without ever writing to it: read-only and immutable, or (while it's in use) a
/// private copy with its journal, so the copy shows the last committed state.
pub fn open(catalog: &Path) -> Result<Opened> {
    if !catalog.is_file() {
        bail!("{} isn't there", catalog.display());
    }
    if in_use(catalog) {
        let dir = std::env::temp_dir().join(format!("shotseer-lrcat-{}-{}", std::process::id(), crate::records::now_ms()));
        std::fs::create_dir_all(&dir)?;
        let name = catalog.file_name().context("no file name")?;
        let copy = dir.join(name);
        std::fs::copy(catalog, &copy).with_context(|| format!("copying {}", catalog.display()))?;
        for s in ["-journal", "-wal"] {
            if beside(catalog, s).exists() {
                let _ = std::fs::copy(beside(catalog, s), beside(&copy, s));
            }
        }
        // Our own copy: SQLite may roll a hot journal back or fold the WAL in.
        let conn = Connection::open(&copy).with_context(|| format!("opening a copy of {}", catalog.display()))?;
        return Ok(Opened { conn, copy: Some(copy) });
    }
    let conn = Connection::open_with_flags(
        format!("{}?mode=ro&immutable=1", uri(catalog)),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("opening {}", catalog.display()))?;
    Ok(Opened { conn, copy: None })
}

/// One photo as Lightroom has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LrPhoto {
    pub image: i64,
    /// Absolute path as Lightroom stores it (forward slashes).
    pub path: String,
    /// "pick", "reject" or none.
    pub flag: Option<String>,
    pub stars: Option<u8>,
    /// Lightroom's label name as it is (mapped to Shotseer's later).
    pub label: Option<String>,
    pub keywords: Vec<String>,
    pub iptc: Iptc,
    /// Lightroom's last change to the photo (unix ms).
    pub touched_ms: Option<i64>,
}

/// One collection as Lightroom has it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LrCollection {
    pub id: i64,
    /// Its name with its collection sets ("Weddings / 2025 / Smith").
    pub name: String,
    /// A smart collection (its rules aren't translated).
    pub smart: bool,
    /// Its photos (image ids), in Lightroom's order.
    pub images: Vec<i64>,
}

/// Everything read from a catalog.
#[derive(Debug, Default)]
pub struct Catalog {
    pub photos: Vec<LrPhoto>,
    pub collections: Vec<LrCollection>,
    /// Virtual copies left out (they share their master's file).
    pub virtual_copies: usize,
    /// Parts that couldn't be read (a table or column this catalog doesn't have).
    pub notes: Vec<String>,
    pub read_a_copy: bool,
}

fn rows<T>(conn: &Connection, sql: &str, f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> rusqlite::Result<Vec<T>> {
    let mut st = conn.prepare(sql)?;
    st.query_map([], f)?.collect()
}

/// Read a catalog (see the module notes for what and how).
pub fn read(catalog: &Path) -> Result<Catalog> {
    let o = open(catalog)?;
    let mut c = read_conn(&o.conn)?;
    c.read_a_copy = o.copy.is_some();
    Ok(c)
}

fn read_conn(conn: &Connection) -> Result<Catalog> {
    let mut c = Catalog::default();
    const FROM: &str = "FROM Adobe_images i JOIN AgLibraryFile f ON i.rootFile = f.id_local
         JOIN AgLibraryFolder fo ON f.folder = fo.id_local JOIN AgLibraryRootFolder r ON fo.rootFolder = r.id_local";
    type Row = (i64, String, Option<f64>, Option<f64>, Option<String>, Option<f64>, Option<i64>);
    let full = format!(
        "SELECT i.id_local, r.absolutePath || fo.pathFromRoot || f.idx_filename, i.pick, i.rating, i.colorLabels, i.touchTime, i.masterImage {FROM}"
    );
    let get =
        |r: &rusqlite::Row| -> rusqlite::Result<Row> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)) };
    let photos: Vec<Row> = match rows(conn, &full, get) {
        Ok(v) => v,
        Err(e) => {
            // An older or different schema: the photos, flags and stars at least.
            let basic = format!(
                "SELECT i.id_local, r.absolutePath || fo.pathFromRoot || f.idx_filename, i.pick, i.rating, NULL, NULL, i.masterImage {FROM}"
            );
            let v = rows(conn, &basic, get).context("this doesn't look like a Lightroom Classic catalog (no photos table)")?;
            c.notes.push(format!("colour labels and change times not read ({e}): every Lightroom value counts as older than Shotseer's"));
            v
        }
    };
    let mut by_image: HashMap<i64, usize> = HashMap::new();
    for (image, path, pick, rating, label, touch, master) in photos {
        if master.is_some() {
            c.virtual_copies += 1;
            continue;
        }
        let flag = match pick.map(|p| p.round() as i64) {
            Some(1) => Some("pick".to_string()),
            Some(-1) => Some("reject".to_string()),
            _ => None,
        };
        by_image.insert(image, c.photos.len());
        c.photos.push(LrPhoto {
            image,
            path,
            flag,
            stars: rating.map(|r| r.round() as i64).filter(|r| (1..=5).contains(r)).map(|r| r as u8),
            label: label.map(|l| l.trim().to_string()).filter(|l| !l.is_empty()),
            touched_ms: touch.map(|t| ((t + COCOA_EPOCH) * 1000.0) as i64),
            ..Default::default()
        });
    }
    // Keywords, with their hierarchy ("Places|Sydney"; the unnamed root row is left out).
    match rows(conn, "SELECT id_local, name, parent FROM AgLibraryKeyword", |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<i64>>(2)?))
    }) {
        Ok(kw) => {
            let node: HashMap<i64, (Option<String>, Option<i64>)> = kw.into_iter().map(|(id, n, p)| (id, (n, p))).collect();
            let path = |mut id: i64| {
                let mut parts = vec![];
                for _ in 0..64 {
                    let Some((name, parent)) = node.get(&id) else { break };
                    if let Some(n) = name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                        parts.push(n.replace('|', "/"));
                    }
                    match parent {
                        Some(p) => id = *p,
                        None => break,
                    }
                }
                parts.reverse();
                parts.join("|")
            };
            match rows(conn, "SELECT image, tag FROM AgLibraryKeywordImage", |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))) {
                Ok(tags) => {
                    for (image, tag) in tags {
                        let k = path(tag);
                        if let (Some(&i), false) = (by_image.get(&image), k.is_empty())
                            && !c.photos[i].keywords.contains(&k)
                        {
                            c.photos[i].keywords.push(k);
                        }
                    }
                }
                Err(e) => c.notes.push(format!("keywords not read ({e})")),
            }
        }
        Err(e) => c.notes.push(format!("keywords not read ({e})")),
    }
    // Captions and copyright.
    match rows(conn, "SELECT image, caption, copyright FROM AgLibraryIPTC", |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?))
    }) {
        Ok(v) => {
            for (image, caption, copyright) in v {
                if let Some(&i) = by_image.get(&image) {
                    c.photos[i].iptc.caption = clean(caption);
                    c.photos[i].iptc.copyright = clean(copyright);
                }
            }
        }
        Err(e) => c.notes.push(format!("captions not read ({e})")),
    }
    // Places and creator (harvested, as Lightroom's filters use them).
    let places = "SELECT h.image, ci.value, st.value, co.value, lo.value, cr.value FROM AgHarvestedIptcMetadata h
         LEFT JOIN AgInternedIptcCity ci ON h.cityRef = ci.id_local LEFT JOIN AgInternedIptcState st ON h.stateRef = st.id_local
         LEFT JOIN AgInternedIptcCountry co ON h.countryRef = co.id_local LEFT JOIN AgInternedIptcLocation lo ON h.locationRef = lo.id_local
         LEFT JOIN AgInternedIptcCreator cr ON h.creatorRef = cr.id_local";
    type Place = (i64, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);
    match rows(conn, places, |r| -> rusqlite::Result<Place> { Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)) }) {
        Ok(v) => {
            for (image, city, state, country, location, creator) in v {
                if let Some(&i) = by_image.get(&image) {
                    let p = &mut c.photos[i].iptc;
                    (p.city, p.state, p.country, p.location, p.creator) =
                        (clean(city), clean(state), clean(country), clean(location), clean(creator));
                }
            }
        }
        Err(e) => c.notes.push(format!("places and creator not read ({e})")),
    }
    // Collections: static ones become hand-picked lists; sets give them their full names.
    match rows(conn, "SELECT id_local, name, parent, creationId, CAST(COALESCE(systemOnly, 0) AS INTEGER) FROM AgLibraryCollection", |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, i64>(4)?,
        ))
    }) {
        Ok(cols) => {
            let node: HashMap<i64, (Option<String>, Option<i64>)> = cols.iter().map(|(id, n, p, _, _)| (*id, (n.clone(), *p))).collect();
            let full = |id: i64| {
                let mut parts = vec![];
                let mut cur = Some(id);
                for _ in 0..64 {
                    let Some((name, parent)) = cur.and_then(|c| node.get(&c)) else { break };
                    parts.push(name.clone().unwrap_or_default());
                    cur = *parent;
                }
                parts.reverse();
                parts.join(" / ")
            };
            let members: Vec<(i64, i64)> =
                rows(conn, "SELECT collection, image FROM AgLibraryCollectionImage ORDER BY collection, positionInCollection", |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .unwrap_or_else(|e| {
                    c.notes.push(format!("collection members not read ({e})"));
                    vec![]
                });
            let mut of: HashMap<i64, Vec<i64>> = HashMap::new();
            for (col, image) in members {
                of.entry(col).or_default().push(image);
            }
            for (id, _, _, kind, system) in &cols {
                let kind = kind.as_deref().unwrap_or("");
                if *system != 0 || !(kind == "com.adobe.ag.library.collection" || kind == "com.adobe.ag.library.smart_collection") {
                    continue; // sets, the Quick Collection, print/web/slideshow work
                }
                c.collections.push(LrCollection {
                    id: *id,
                    name: full(*id),
                    smart: kind.ends_with("smart_collection"),
                    images: of.remove(id).unwrap_or_default(),
                });
            }
        }
        Err(e) => c.notes.push(format!("collections not read ({e})")),
    }
    Ok(c)
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

// ---------- the plan: what changes in the library ----------

/// A catalog folder and where its photos are in the library.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FolderMap {
    /// As Lightroom has it ("D:/Photos/2025/2025-06-06/").
    pub lightroom: String,
    /// Library-relative folder, or `None`: none of its photos is in the library.
    pub library: Option<String>,
    pub photos: usize,
}

/// One value that changes (or would): photo, kind (flag, stars, label, keywords, iptc), before, after.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub photo: String,
    pub kind: String,
    pub shotseer: Value,
    pub lightroom: Value,
}

/// A collection and what happens to it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CollectionPlan {
    pub name: String,
    /// The Shotseer collection's id (the same on every import of this catalog).
    pub id: String,
    /// Photos it holds that the library has, and those it doesn't.
    pub photos: usize,
    pub missing: usize,
    /// "new", "updated", "same", or "skipped" (smart collections: their rules aren't translated;
    /// a Shotseer collection of the same name that isn't this one: kept).
    pub action: String,
    pub note: Option<String>,
    #[serde(skip)]
    rels: Vec<String>,
}

#[derive(Default, Serialize)]
pub struct Plan {
    /// Lightroom photos found in the library.
    pub matched: usize,
    /// Lightroom photos the library doesn't have (absolute Lightroom paths): import them first.
    pub not_in_library: Vec<String>,
    pub folders: Vec<FolderMap>,
    /// Values taken from Lightroom.
    pub changes: Vec<Change>,
    /// Values Shotseer changed after Lightroom last touched the photo: kept as they are.
    pub kept: Vec<Change>,
    pub collections: Vec<CollectionPlan>,
    pub virtual_copies: usize,
    /// Lightroom colour labels with names Shotseer doesn't use (custom label sets), left out.
    pub unknown_labels: Vec<String>,
    pub notes: Vec<String>,
    #[serde(skip)]
    records: Option<Records>,
}

fn kind_word(kind: &str) -> &'static str {
    match kind {
        "flags.json" => "flag",
        "ratings.json" => "stars",
        "labels.json" => "label",
        "keywords.json" => "keywords",
        "iptc.json" => "iptc",
        _ => "other",
    }
}

/// Where a Lightroom path is in the library: under the library's own path, else by its folders
/// (the longest tail of the path, at least folder + file, that exists under the library: the
/// catalog came from another computer or drive letter).
fn locate(library: &Path, lib_dir: &str, lr_path: &str) -> Option<String> {
    let lower = lr_path.to_lowercase();
    if lower.starts_with(&lib_dir.to_lowercase()) {
        let rel = &lr_path[lib_dir.len()..];
        if library.join(rel).is_file() {
            return Some(rel.to_string());
        }
    }
    let parts: Vec<&str> = lr_path.split('/').filter(|p| !p.is_empty()).collect();
    (0..parts.len().saturating_sub(1))
        .map(|skip| parts[skip..].join("/"))
        .find(|rel| !rel.starts_with(library::STATE_DIR) && !rel.contains(':') && library.join(rel).is_file())
}

/// Work out what importing `cat` into `library` changes. Reads only.
pub fn plan(cat: &Catalog, library: &Path, catalog_id: &str) -> Result<Plan> {
    let mut p = Plan { virtual_copies: cat.virtual_copies, notes: cat.notes.clone(), ..Default::default() };
    let lib_dir = super::lr_dir(library);
    let mut records = Records::load(library);
    let mut where_is: HashMap<i64, String> = HashMap::new();
    let mut folders: BTreeMap<String, (Option<String>, usize)> = BTreeMap::new();
    let mut unknown_labels: HashSet<String> = HashSet::new();
    for ph in &cat.photos {
        let dir = ph.path.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
        let Some(rel) = locate(library, &lib_dir, &ph.path) else {
            p.not_in_library.push(ph.path.clone());
            folders.entry(dir).or_insert((None, 0));
            continue;
        };
        p.matched += 1;
        let f = folders.entry(dir).or_insert((None, 0));
        f.1 += 1;
        if f.0.is_none() {
            f.0 = Some(rel.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default());
        }
        where_is.insert(ph.image, rel.clone());
        // Lightroom's record of this photo, timed by its last change there.
        let current = records.record(&rel).unwrap_or_default();
        let mut theirs = Record::default();
        let mut put = |kind: &str, v: Value| {
            theirs.values.insert(kind.to_string(), v);
            theirs.changed.insert(kind.to_string(), ph.touched_ms.unwrap_or(0));
        };
        if let Some(f) = &ph.flag {
            put("flags.json", Value::from(f.as_str()));
        }
        if let Some(s) = ph.stars {
            put("ratings.json", Value::from(s));
        }
        if let Some(l) = &ph.label {
            match library::LABELS.iter().find(|x| x.eq_ignore_ascii_case(l)) {
                Some(x) => put("labels.json", Value::from(*x)),
                None => {
                    unknown_labels.insert(l.clone());
                }
            }
        }
        if !ph.keywords.is_empty() {
            // Added to what Shotseer has, never instead of it.
            let mut k: Vec<String> =
                current.values.get("keywords.json").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
            for x in &ph.keywords {
                if !k.iter().any(|y| y.eq_ignore_ascii_case(x)) {
                    k.push(x.clone());
                }
            }
            put("keywords.json", serde_json::to_value(k)?);
        }
        if !ph.iptc.is_empty() {
            let mut i: Iptc = current.values.get("iptc.json").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
            let l = &ph.iptc;
            for (mine, theirs) in [
                (&mut i.title, &l.title),
                (&mut i.caption, &l.caption),
                (&mut i.headline, &l.headline),
                (&mut i.creator, &l.creator),
                (&mut i.copyright, &l.copyright),
                (&mut i.location, &l.location),
                (&mut i.city, &l.city),
                (&mut i.state, &l.state),
                (&mut i.country, &l.country),
            ] {
                if theirs.is_some() {
                    mine.clone_from(theirs);
                }
            }
            put("iptc.json", serde_json::to_value(i)?);
        }
        if ph.touched_ms.is_none() {
            // No change time from Lightroom: Shotseer's own value stays (said so).
            let keep: Vec<String> = theirs
                .values
                .iter()
                .filter(|(k, v)| current.values.get(*k).is_some_and(|m| !m.is_null() && m != *v))
                .map(|(k, _)| k.clone())
                .collect();
            for k in keep {
                let lr = theirs.values.remove(&k).unwrap_or_default();
                theirs.changed.remove(&k);
                let mine = current.values.get(&k).cloned().unwrap_or_default();
                p.kept.push(Change { photo: rel.clone(), kind: kind_word(&k).into(), shotseer: mine, lightroom: lr });
            }
        }
        if theirs.values.is_empty() {
            continue;
        }
        for (kind, outcome, mine, lr) in records.merge(&rel, &theirs)? {
            let c = Change { photo: rel.clone(), kind: kind_word(&kind).into(), shotseer: mine, lightroom: lr };
            match outcome {
                Outcome::Applied => p.changes.push(c),
                Outcome::KeptMine => p.kept.push(c),
                Outcome::Same => {}
            }
        }
    }
    p.folders = folders.into_iter().map(|(lightroom, (library, photos))| FolderMap { lightroom, library, photos }).collect();
    let mut unknown: Vec<String> = unknown_labels.into_iter().collect();
    unknown.sort();
    p.unknown_labels = unknown;
    // Collections.
    let existing = crate::collections::load(library);
    let lists = crate::collections::load_lists(library);
    for c in &cat.collections {
        let id = format!("lightroom-{catalog_id}-{}", c.id);
        let rels: Vec<String> = c.images.iter().filter_map(|i| where_is.get(i).cloned()).collect();
        let missing = c.images.len() - rels.len();
        let mut cp =
            CollectionPlan { name: c.name.clone(), id: id.clone(), photos: rels.len(), missing, action: String::new(), note: None, rels };
        if c.smart {
            cp.action = "skipped".into();
            cp.note = Some("a smart collection: its rules aren't translated (make it again with `shotseer collections add`)".into());
        } else if existing.iter().any(|x| x.id != id && x.name.eq_ignore_ascii_case(&c.name)) {
            cp.action = "skipped".into();
            cp.note = Some("Shotseer already has a collection with this name: kept yours".into());
        } else if existing.iter().any(|x| x.id == id) {
            let same = lists.get(&id).is_some_and(|l| *l == cp.rels);
            cp.action = if same { "same" } else { "updated" }.into();
        } else {
            cp.action = "new".into();
        }
        p.collections.push(cp);
    }
    p.records = Some(records);
    Ok(p)
}

/// What [`apply`] wrote.
#[derive(Debug, Default, Serialize)]
pub struct Applied {
    pub photos: usize,
    pub values: usize,
    pub collections: usize,
}

/// Write the plan into the library: the records (one atomic write per file), the collections and
/// their lists, then each changed photo's Lightroom sidecar as any mark change would.
pub fn apply(plan: Plan, library: &Path) -> Result<Applied> {
    let mut a = Applied::default();
    if let Some(r) = &plan.records {
        r.save()?;
    }
    let mut kinds: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for c in &plan.changes {
        kinds.entry(c.photo.as_str()).or_default().push(match c.kind.as_str() {
            "flag" => "flags.json",
            "stars" => "ratings.json",
            "label" => "labels.json",
            "keywords" => "keywords.json",
            _ => "iptc.json",
        });
    }
    a.values = plan.changes.len();
    a.photos = kinds.len();
    let rels: Vec<crate::relpath::RelPath> = kinds.keys().filter_map(|r| crate::relpath::RelPath::parse(r).ok()).collect();
    let _ = crate::photo_state::reattach::note(library, &rels);
    for (rel, k) in &kinds {
        crate::xmp::after_change(&library.join(rel), crate::records::force_for(k.iter().copied()));
    }
    for c in plan.collections.iter().filter(|c| c.action == "new" || c.action == "updated") {
        crate::collections::put(
            library,
            crate::collections::Collection {
                id: c.id.clone(),
                name: c.name.clone(),
                query: crate::collections::Query { list: Some(c.id.clone()), ..Default::default() },
            },
        )?;
        crate::collections::set_list(library, &c.id, &c.rels)?;
        a.collections += 1;
    }
    Ok(a)
}

/// A stable id for a catalog (its `Adobe_variablesTable` store id when it has one, else its file
/// name), so importing it again updates the same collections.
pub fn catalog_id(catalog: &Path) -> String {
    let from_db = open(catalog).ok().and_then(|o| {
        o.conn.query_row("SELECT value FROM Adobe_variablesTable WHERE name = 'Adobe_storeProviderID'", [], |r| r.get::<_, String>(0)).ok()
    });
    let raw = from_db.unwrap_or_else(|| catalog.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    raw.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(36).collect::<String>().to_lowercase()
}
