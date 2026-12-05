//! Finding and organising a library (`search`, `similar`, `collections`, `duplicates`, `stats`,
//! `catalog`, `reattach`, `keywords`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use shotseer::{catalog, collections, ml};

/// The library to work on: the one given, else the photo library in Settings.
pub fn library_or_default(library: Option<PathBuf>) -> Result<PathBuf> {
    let l = library
        .or(Settings::load().photos.dest)
        .ok_or_else(|| fail_hint(Code::NoLibrary, "No library.", "Pass --library DIR, or set the photo library in Shotseer ▸ Settings."))?;
    if !l.join(shotseer::library::STATE_DIR).is_dir() {
        return Err(fail(Code::NotALibrary, format!("{} isn't a shotseer library (or isn't plugged in)", l.display())));
    }
    Ok(l)
}

/// One result: a shot (its files, raw first), when it was taken, and how it matched.
#[derive(Serialize, JsonSchema)]
pub struct ShotHit {
    pub files: Vec<PathBuf>,
    pub taken: String,
    /// "Match" (filters and words), "Looks" (looks like the phrase), "More" (might match).
    #[schemars(with = "String")]
    pub band: serde_json::Value,
    /// Why it matched (which filter or word, where).
    #[schemars(with = "Vec<serde_json::Value>")]
    pub why: serde_json::Value,
    pub score: Option<f32>,
    /// A clip found by what's in it: the moment (seconds) that matched best.
    pub at: Option<f64>,
}

fn hit(library: &std::path::Path, f: &collections::Found) -> ShotHit {
    let root = f.library.as_deref().unwrap_or(library);
    ShotHit {
        files: f.files.iter().map(|r| root.join(r)).collect(),
        taken: f.taken.clone(),
        band: serde_json::to_value(f.band).unwrap_or_default(),
        why: serde_json::to_value(&f.why).unwrap_or_default(),
        score: f.score,
        at: f.at,
    }
}

#[derive(Serialize, JsonSchema)]
pub struct SearchOut {
    /// The query as read: the filters it became (the same object `collections add` saves).
    #[schemars(with = "serde_json::Value")]
    pub query: serde_json::Value,
    /// Each part of the phrase that was understood, as the app's chips show it.
    #[schemars(with = "Vec<serde_json::Value>")]
    pub understood: serde_json::Value,
    /// Photos in the library, and of those analysed by the AI.
    pub photos: usize,
    pub analysed: usize,
    /// Clips indexed by what's in them (photo and video libraries).
    pub clips: usize,
    /// All matches (results holds at most --limit of them).
    pub matches: usize,
    pub results: Vec<ShotHit>,
}

pub fn search(phrase: Vec<String>, library: Option<PathBuf>, n: usize) -> Result<()> {
    let library = library_or_default(library)?;
    let input = phrase.join(" ");
    let t = std::time::Instant::now();
    let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
    let lib = library.clone();
    let text = move |t: &str| collections::text_files(&lib, t, 2000);
    let mut a = shotseer::find::search(&library, &cat, &input, chrono::Local::now().date_naive(), &text)?;
    // G-X5: clips in the video library too, when it's a library of its own.
    if let Some(v) = Settings::load().videos.dest.filter(|v| *v != library && v.join(shotseer::library::STATE_DIR).is_dir())
        && let Ok(vcat) = catalog::Catalog::refresh_in(&catalog::default_dir(), &v)
    {
        let vl = v.clone();
        let vtext = move |t: &str| collections::text_files(&vl, t, 2000);
        shotseer::find::also_in(&mut a, &v, &vcat, &vtext)?;
    }
    if out::json() {
        return out::emit(
            "search",
            &SearchOut {
                query: serde_json::to_value(&a.parsed.query)?,
                understood: serde_json::to_value(&a.parsed.understood)?,
                photos: a.shots,
                analysed: a.analysed,
                clips: a.clips,
                matches: a.found.len(),
                results: a.found.iter().take(n).map(|f| hit(&library, f)).collect(),
            },
        );
    }
    let read: Vec<String> = a.parsed.understood.iter().map(|u| u.label.clone()).collect();
    if !read.is_empty() {
        println!("Read as: {}", read.join(" · "));
    }
    let strong = a.found.iter().filter(|f| f.band != collections::Band::More).count();
    println!(
        "{strong} photos match ({} more might) in {:.0?}; {} of {} photos analysed by the AI",
        a.found.len() - strong,
        t.elapsed(),
        a.analysed,
        a.shots
    );
    let mut band = None;
    for f in a.found.iter().take(n) {
        if band != Some(f.band) {
            band = Some(f.band);
            println!(
                "{}",
                match f.band {
                    collections::Band::Match => "\nMatches:",
                    collections::Band::Looks => "\nLooks like it:",
                    collections::Band::More => "\nMight match:",
                }
            );
        }
        let file = f.library.as_deref().unwrap_or(&library).join(&f.files[0]);
        match f.at {
            Some(at) => println!("  {} at {}:{:02}", file.display(), at as u64 / 60, at as u64 % 60),
            None => println!("  {}", file.display()),
        }
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct SimilarOut {
    /// Without --duplicates: the photo matched against.
    pub photo: Option<PathBuf>,
    /// Shots like it, best first (cosine score 0–1).
    pub similar: Vec<Scored>,
    /// With --duplicates: groups of near-duplicates, each with the one to keep.
    pub groups: Vec<NearGroup>,
}

#[derive(Serialize, JsonSchema)]
pub struct Scored {
    pub file: PathBuf,
    pub score: f32,
}

#[derive(Serialize, JsonSchema)]
pub struct NearGroup {
    pub files: Vec<PathBuf>,
    /// Index into `files` of the one to keep (the best by the cull's score).
    pub keep: usize,
    pub similarity: f32,
}

fn near(library: &std::path::Path, groups: &[ml::DupGroup]) -> Vec<NearGroup> {
    groups
        .iter()
        .map(|g| NearGroup { files: g.members.iter().map(|m| library.join(m)).collect(), keep: g.best, similarity: g.similarity })
        .collect()
}

pub fn similar(file: Option<PathBuf>, n: usize, duplicates: bool, library: Option<PathBuf>, window: u64, min: f32) -> Result<()> {
    if duplicates {
        let library = library_or_default(library)?;
        let dir = catalog::default_dir();
        let cat = catalog::Catalog::refresh_in(&dir, &library)?;
        let o = ml::DupOptions { window_ms: window as i64 * 1000, min_cos: min };
        let groups = ml::library_near_duplicates(&library, &cat, o)?;
        if out::json() {
            return out::emit("similar", &SimilarOut { photo: None, similar: vec![], groups: near(&library, &groups) });
        }
        let extra: usize = groups.iter().map(|g| g.members.len() - 1).sum();
        println!("{} groups of near-duplicates ({extra} shots beyond the best of each)", groups.len());
        for g in &groups {
            println!("\n  alike ≥ {:.3}", g.similarity);
            for (i, m) in g.members.iter().enumerate() {
                println!("  {} {}", if i == g.best { "keep" } else { "    " }, library.join(m).display());
            }
        }
        return Ok(());
    }
    let file = file.ok_or_else(|| fail(Code::Usage, "name a photo, or pass --duplicates"))?;
    let file = std::fs::canonicalize(&file).map_err(|_| fail(Code::NotFound, format!("{} isn't there", file.display())))?;
    let root = shotseer::library::root_of(&file)
        .ok_or_else(|| fail(Code::NotALibrary, format!("{} is not in a shotseer library", file.display())))?;
    let rel = file.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
    let store = ml::Store::open(&root)?;
    let hits = ml::similar(&store, &rel, n)?;
    if out::json() {
        let similar = hits.iter().map(|h| Scored { file: root.join(&h.rel), score: h.score }).collect();
        return out::emit("similar", &SimilarOut { photo: Some(file), similar, groups: vec![] });
    }
    for h in hits {
        println!("  {:.3}  {}", h.score, root.join(&h.rel).display());
    }
    Ok(())
}

#[derive(clap::Subcommand)]
pub enum CollectionsCmd {
    /// List saved collections.
    List,
    /// Save a collection (replaces one of the same name).
    Add {
        /// Its name.
        name: String,
        #[command(flatten)]
        q: QueryArgs,
        /// Show what would be saved; save nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// The shots in a collection (by name or id), or in an unsaved query.
    Show {
        /// A saved collection's name or id (none: the query given by the flags).
        name: Option<String>,
        #[command(flatten)]
        q: QueryArgs,
    },
    /// Delete a collection (by name or id).
    Remove {
        /// The collection's name or id.
        name: String,
        /// Say which would go; delete nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum FlagArg {
    Pick,
    Reject,
    None,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum LabelArg {
    Red,
    Yellow,
    Green,
    Blue,
    Purple,
    None,
}

#[derive(clap::Args, Default)]
pub struct QueryArgs {
    /// Flag: pick, reject or none (repeat for any of them).
    #[arg(long = "flag", value_enum)]
    flags: Vec<FlagArg>,
    /// At least this many stars (1–5).
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=5))]
    stars: Option<u8>,
    /// Colour label (repeat for any of them).
    #[arg(long = "label", value_enum)]
    labels: Vec<LabelArg>,
    /// Shot on or after (YYYY-MM-DD).
    #[arg(long)]
    from: Option<String>,
    /// Shot on or before (YYYY-MM-DD).
    #[arg(long)]
    to: Option<String>,
    /// Camera model (repeat for any of them).
    #[arg(long = "camera")]
    cameras: Vec<String>,
    /// Lens name (repeat for any of them; "Unknown lens" for photos without one).
    #[arg(long = "lens")]
    lenses: Vec<String>,
    /// Part of the folder name.
    #[arg(long)]
    folder: Option<String>,
    /// Keywords, any of them (a parent takes its children: "Places" matches "Places|Sydney").
    #[arg(long = "keyword")]
    keywords: Vec<String>,
    /// Words to find in day/segment names, file names, keywords, captions, places and text in the picture.
    #[arg(long)]
    words: Option<String>,
    /// A phrase the picture should look like ("kids on the beach"; the AI).
    #[arg(long)]
    text: Option<String>,
    /// Only photos the cull found sharp.
    #[arg(long)]
    sharp: bool,
    /// A person, by number (`people list`) or name; everyone named must be in the photo.
    #[arg(long = "person")]
    people: Vec<String>,
}

impl QueryArgs {
    fn query(self, library: &std::path::Path) -> Result<collections::Query> {
        let people = if self.people.is_empty() {
            vec![]
        } else {
            // J14-10: a person must be someone People knows, never a silent "matches nothing".
            let none = || fail_hint(Code::NotFound, "No people in this library yet.", "shotseer people index");
            if !shotseer::people::Store::path(library).is_file() {
                return Err(none());
            }
            let st = shotseer::people::Store::open(library).map_err(|_| none())?;
            self.people
                .iter()
                .map(|p| shotseer::people::find_person(&st, p).map(|id| id.to_string()).map_err(|e| fail(Code::NotFound, format!("{e:#}"))))
                .collect::<Result<Vec<_>>>()?
        };
        let flag = |f: &FlagArg| match f {
            FlagArg::Pick => "pick",
            FlagArg::Reject => "reject",
            FlagArg::None => "none",
        };
        let label = |l: &LabelArg| match l {
            LabelArg::None => "none".to_string(),
            l => format!("{l:?}"),
        };
        Ok(collections::Query {
            flags: self.flags.iter().map(flag).map(str::to_string).collect(),
            min_stars: self.stars,
            labels: self.labels.iter().map(label).collect(),
            from: self.from,
            to: self.to,
            cameras: self.cameras,
            lenses: self.lenses,
            folder: self.folder,
            keywords: self.keywords,
            words: self.words,
            text: self.text,
            people,
            sharp: self.sharp,
            ..Default::default()
        })
    }
}

#[derive(Serialize, JsonSchema)]
pub struct CollectionOut {
    pub id: String,
    pub name: String,
    /// Its query (flags, stars, labels, dates, camera, lens, keywords, words, text, people, sharp,
    /// `list` for a hand-picked collection).
    #[schemars(with = "serde_json::Value")]
    pub query: serde_json::Value,
}

impl CollectionOut {
    fn of(c: &collections::Collection) -> CollectionOut {
        CollectionOut { id: c.id.clone(), name: c.name.clone(), query: serde_json::to_value(&c.query).unwrap_or_default() }
    }
}

#[derive(Serialize, JsonSchema)]
pub struct CollectionsOut {
    pub collections: Vec<CollectionOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct CollectionChangeOut {
    pub collection: CollectionOut,
    pub dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct ShowOut {
    pub collection: Option<CollectionOut>,
    pub photos: usize,
    pub shots: Vec<ShotHit>,
}

pub fn collections(cmd: CollectionsCmd, library: Option<PathBuf>) -> Result<()> {
    let library = library_or_default(library)?;
    let find = |name: &str| collections::load(&library).into_iter().find(|c| c.id == name || c.name.eq_ignore_ascii_case(name));
    let missing = |name: &str| fail_hint(Code::NotFound, format!("No collection {name:?}."), "shotseer collections list");
    match cmd {
        CollectionsCmd::List => {
            let all = collections::load(&library);
            if out::json() {
                return out::emit("collections list", &CollectionsOut { collections: all.iter().map(CollectionOut::of).collect() });
            }
            for c in all {
                println!("{}  {}  {}", c.id, c.name, serde_json::to_string(&c.query)?);
            }
        }
        CollectionsCmd::Add { name, q, dry_run } => {
            let id = find(&name).map(|c| c.id).unwrap_or_default();
            let c = collections::Collection { id, name, query: q.query(&library)? };
            let c = if dry_run {
                say!("Would save {} (dry run: nothing saved)", c.name);
                c
            } else {
                let c = collections::put(&library, c)?;
                say!("Saved {} ({})", c.name, c.id);
                c
            };
            if out::json() {
                out::emit("collections add", &CollectionChangeOut { collection: CollectionOut::of(&c), dry_run })?;
            }
        }
        CollectionsCmd::Show { name, q } => {
            let saved = match name {
                Some(n) => Some(find(&n).ok_or_else(|| missing(&n))?),
                None => None,
            };
            let query = match &saved {
                Some(c) => c.query.clone(),
                None => q.query(&library)?,
            };
            let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
            let lib = library.clone();
            let text = move |t: &str| collections::text_files(&lib, t, 2000);
            let people = shotseer::find::Directory::load(&library);
            let shots = shotseer::find::run(&library, &cat, &query, &text, &people)?;
            if out::json() {
                return out::emit(
                    "collections show",
                    &ShowOut {
                        collection: saved.as_ref().map(CollectionOut::of),
                        photos: shots.len(),
                        shots: shots.iter().map(|f| hit(&library, f)).collect(),
                    },
                );
            }
            println!("{} photos", shots.len());
            for s in shots {
                println!("  {}", library.join(&s.files[0]).display());
            }
        }
        CollectionsCmd::Remove { name, dry_run } => {
            let c = find(&name).ok_or_else(|| missing(&name))?;
            if dry_run {
                say!("Would remove {} (dry run: nothing removed)", c.name);
            } else {
                collections::remove(&library, &c.id)?;
                say!("Removed {}", c.name);
            }
            if out::json() {
                out::emit("collections remove", &CollectionChangeOut { collection: CollectionOut::of(&c), dry_run })?;
            }
        }
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct DuplicatesOut {
    /// Where it looked.
    pub places: Vec<PathBuf>,
    /// Exact copies by content, the suggested keeper first.
    pub exact: Vec<shotseer::duplicates::ExactGroup>,
    /// With --near: look-alikes taken close together.
    pub near: Vec<NearGroup>,
}

pub fn duplicates(places: Vec<PathBuf>, library: Option<PathBuf>, near_too: bool) -> Result<()> {
    let library = library_or_default(library)?;
    let places = shotseer::duplicates::default_places(&library, &places);
    let exact = shotseer::duplicates::exact(&places, &|| false)?;
    let groups = if near_too {
        let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
        ml::library_near_duplicates(&library, &cat, ml::DupOptions::default())?
    } else {
        vec![]
    };
    if out::json() {
        return out::emit("duplicates", &DuplicatesOut { places, exact, near: near(&library, &groups) });
    }
    println!("Looked in: {}", places.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
    let extra: usize = exact.iter().map(|g| g.files.len() - 1).sum();
    println!("{} photos are in more than one place ({extra} extra copies). Nothing was changed.", exact.len());
    for g in &exact {
        println!("\n  keep  {}  ({})", g.files[0], g.keep);
        for f in &g.files[1..] {
            println!("  copy  {f}");
        }
    }
    for g in &groups {
        println!("\n  look-alikes (≥ {:.3})", g.similarity);
        for (i, m) in g.members.iter().enumerate() {
            println!("  {} {}", if i == g.best { "keep" } else { "    " }, library.join(m).display());
        }
    }
    Ok(())
}

pub fn stats(library: Option<PathBuf>) -> Result<()> {
    let library = library_or_default(library)?;
    let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
    let s = shotseer::stats::of(&cat, &collections::Marks::load(&library));
    if out::json() {
        return out::emit("stats", &s);
    }
    let pct = |r: Option<f32>| r.map(|r| format!("{:.0}% kept", r * 100.0)).unwrap_or_else(|| "not flagged".into());
    println!(
        "{} photos, {} clips ({} to {}); {} picks, {} rejects: {}",
        s.photos,
        s.clips,
        s.first.as_deref().unwrap_or("?"),
        s.last.as_deref().unwrap_or("?"),
        s.picks,
        s.rejects,
        pct(s.keep_rate)
    );
    for (title, list) in [("Cameras", &s.cameras), ("Lenses", &s.lenses), ("Focal lengths", &s.focal_lengths)] {
        println!("\n{title}:");
        for u in list.iter().take(15) {
            println!("  {:>6}  {}  ({})", u.photos, u.name, pct(u.keep_rate));
        }
    }
    Ok(())
}

#[derive(Serialize, JsonSchema, Default)]
pub struct CatalogOut {
    pub library: Option<PathBuf>,
    pub files: usize,
    pub shots: usize,
    pub reattached: Option<ReattachOut>,
    /// --offline: the catalogued libraries that aren't plugged in.
    pub offline: Vec<OfflineOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct OfflineOut {
    pub root: PathBuf,
    pub last_seen: String,
    pub days: Vec<(String, usize)>,
    pub files: usize,
}

pub fn catalog(library: Option<PathBuf>, offline: bool) -> Result<()> {
    let dir = catalog::default_dir();
    if offline {
        let off = catalog::offline_libraries_in(&dir);
        let mut o = CatalogOut::default();
        if off.is_empty() {
            say!("Every catalogued library is plugged in.");
        }
        for c in off {
            let days = catalog::offline_days(&c);
            if !out::json() {
                println!("{} (offline; last seen {}): {} days, {} files", c.root.display(), c.seen, days.len(), c.files.len());
                for d in days.iter().take(10) {
                    println!("  {}  {} shots", d.name, d.shots);
                }
            }
            o.offline.push(OfflineOut {
                root: c.root.clone(),
                last_seen: c.seen.clone(),
                days: days.iter().map(|d| (d.name.clone(), d.shots)).collect(),
                files: c.files.len(),
            });
        }
        if out::json() {
            out::emit("catalog", &o)?;
        }
        return Ok(());
    }
    let library = library_or_default(library)?;
    let t = std::time::Instant::now();
    // A scan: photos moved outside Shotseer get their state back first.
    let r = shotseer::photo_state::reattach::run(&library, shotseer::photo_state::reattach::Mode::Apply)?;
    print_reattached(&r, false);
    let c = catalog::Catalog::refresh_in(&dir, &library)?;
    say!("Catalogued {} files ({} shots) of {} in {:.1?}", c.files.len(), c.shots().len(), library.display(), t.elapsed());
    if out::json() {
        out::emit(
            "catalog",
            &CatalogOut {
                library: Some(library),
                files: c.files.len(),
                shots: c.shots().len(),
                reattached: Some(ReattachOut::of(&r, false)),
                offline: vec![],
            },
        )?;
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct ReattachOut {
    pub dry_run: bool,
    /// State carried (or that would be) from the old path to the new one (library-relative).
    pub moved: Vec<(String, String)>,
    /// Left alone: the same content is in more than one file.
    pub ambiguous: Vec<String>,
    /// Photos with edits or marks that are missing and were never seen moving.
    pub unknown: Vec<String>,
    /// Photos that took their marks and edit from their own sidecar.
    pub from_sidecars: usize,
    pub errors: Vec<String>,
}

impl ReattachOut {
    fn of(r: &shotseer::photo_state::reattach::Reattached, dry_run: bool) -> ReattachOut {
        ReattachOut {
            dry_run,
            moved: r.moved.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
            ambiguous: r.ambiguous.iter().map(ToString::to_string).collect(),
            unknown: r.unknown.iter().map(ToString::to_string).collect(),
            from_sidecars: r.from_sidecars,
            errors: r.errors.clone(),
        }
    }
}

/// What a re-attach did, as the CLI says it (quietly: nothing when nothing happened).
pub fn print_reattached(r: &shotseer::photo_state::reattach::Reattached, dry_run: bool) {
    if dry_run {
        for (f, t) in &r.moved {
            say!("  {f} → {t}");
        }
        say!("Would reattach edits for {} photos moved outside Shotseer (dry run: nothing changed)", r.moved.len());
    } else if let Some(n) = r.note() {
        say!("{n}");
    }
    if r.from_sidecars > 0 {
        say!("Took marks and edits from the sidecars of {} photos that arrived without them", r.from_sidecars);
    }
    if !r.ambiguous.is_empty() {
        say!(
            "Left alone ({} photos): the same content is in more than one file, so it isn't clear which one they moved to:",
            r.ambiguous.len()
        );
        for a in &r.ambiguous {
            say!("  {a}");
        }
    }
    for e in &r.errors {
        eprintln!("warning: {e}");
    }
}

/// Find photos moved or renamed outside Shotseer and carry their edits, marks, faces and the rest
/// to where they are now.
pub fn reattach(library: Option<PathBuf>, dry_run: bool) -> Result<()> {
    use shotseer::photo_state::reattach::{Mode, run};
    let library = library_or_default(library)?;
    let r = run(&library, if dry_run { Mode::DryRun } else { Mode::Apply })?;
    print_reattached(&r, dry_run);
    if r.moved.is_empty() && r.ambiguous.is_empty() && r.from_sidecars == 0 && !dry_run {
        say!("Nothing moved outside Shotseer.");
    }
    if !r.unknown.is_empty() {
        say!("{} photos with edits or marks are missing and were never seen moving (deleted, or on another drive).", r.unknown.len());
    }
    if out::json() {
        out::emit("reattach", &ReattachOut::of(&r, dry_run))?;
    }
    Ok(())
}

#[derive(clap::Args)]
pub struct IptcArgs {
    /// IPTC title ("" clears it).
    #[arg(long)]
    title: Option<String>,
    /// Caption / description ("" clears it).
    #[arg(long)]
    caption: Option<String>,
    /// Headline ("" clears it).
    #[arg(long)]
    headline: Option<String>,
    /// Creator ("" clears it).
    #[arg(long)]
    creator: Option<String>,
    /// Copyright notice ("" clears it).
    #[arg(long)]
    copyright: Option<String>,
    /// Sublocation (IPTC Location; "" clears it).
    #[arg(long)]
    location: Option<String>,
    /// City ("" clears it).
    #[arg(long)]
    city: Option<String>,
    /// State or province ("" clears it).
    #[arg(long)]
    state: Option<String>,
    /// Country ("" clears it).
    #[arg(long)]
    country: Option<String>,
    /// ISO country code ("AU").
    #[arg(long)]
    country_code: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct KeywordsOut {
    pub dry_run: bool,
    pub photos: Vec<PhotoMeta>,
}

#[derive(Serialize, JsonSchema)]
pub struct PhotoMeta {
    pub file: PathBuf,
    /// The keywords it has now (or would have).
    pub keywords: Vec<String>,
    /// Its IPTC fields now (or would have).
    #[schemars(with = "serde_json::Value")]
    pub iptc: serde_json::Value,
}

pub fn keywords(files: Vec<PathBuf>, add: Vec<String>, remove: Vec<String>, clear: bool, iptc: IptcArgs, dry_run: bool) -> Result<()> {
    if files.is_empty() {
        return Err(fail(Code::Usage, "name the photos"));
    }
    let fields = [
        &iptc.title,
        &iptc.caption,
        &iptc.headline,
        &iptc.creator,
        &iptc.copyright,
        &iptc.location,
        &iptc.city,
        &iptc.state,
        &iptc.country,
        &iptc.country_code,
    ];
    let iptc_given = fields.iter().any(|v| v.is_some());
    let mut o = KeywordsOut { dry_run, photos: vec![] };
    for f in files {
        let f = std::fs::canonicalize(&f).map_err(|_| fail(Code::NotFound, format!("{} isn't there", f.display())))?;
        let root = shotseer::library::root_of(&f)
            .ok_or_else(|| fail(Code::NotALibrary, format!("{} is not in a shotseer library", f.display())))?;
        let rel = f.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
        // What it will have: worked out first, so a dry run shows exactly what a real run writes.
        let mut kw: Vec<String> = if clear { vec![] } else { shotseer::library::load_keywords(&root).remove(&rel).unwrap_or_default() };
        let gone: Vec<String> = remove.iter().map(|k| k.to_lowercase()).collect();
        kw.retain(|k| !gone.contains(&k.to_lowercase()));
        kw.extend(add.iter().cloned());
        let mut cur = shotseer::library::load_iptc(&root).remove(&rel).unwrap_or_default();
        // An empty value ("") clears that field.
        for (field, v) in [
            (&mut cur.title, &iptc.title),
            (&mut cur.caption, &iptc.caption),
            (&mut cur.headline, &iptc.headline),
            (&mut cur.creator, &iptc.creator),
            (&mut cur.copyright, &iptc.copyright),
            (&mut cur.location, &iptc.location),
            (&mut cur.city, &iptc.city),
            (&mut cur.state, &iptc.state),
            (&mut cur.country, &iptc.country),
            (&mut cur.country_code, &iptc.country_code),
        ] {
            if let Some(v) = v {
                *field = Some(v.trim().to_string()).filter(|s| !s.is_empty());
            }
        }
        let (now, i) = if dry_run {
            let mut seen = std::collections::HashSet::new();
            let kw: Vec<String> =
                kw.iter().filter_map(|k| shotseer::xmp::clean_keyword(k)).filter(|k| seen.insert(k.to_lowercase())).collect();
            (kw, cur)
        } else {
            if clear || !add.is_empty() || !remove.is_empty() {
                shotseer::library::set_keywords(&f, &kw)?;
            }
            if iptc_given {
                shotseer::library::set_iptc(&f, &cur)?;
            }
            (
                shotseer::library::load_keywords(&root).remove(&rel).unwrap_or_default(),
                shotseer::library::load_iptc(&root).remove(&rel).unwrap_or_default(),
            )
        };
        say!(
            "{}{}: {}{}",
            if dry_run { "would be " } else { "" },
            f.display(),
            if now.is_empty() { "no keywords".into() } else { now.join(", ") },
            if i.is_empty() { String::new() } else { format!("; {}", serde_json::to_string(&i)?) }
        );
        o.photos.push(PhotoMeta { file: f, keywords: now, iptc: serde_json::to_value(&i)? });
    }
    if out::json() {
        out::emit("keywords", &o)?;
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct MarkOut {
    pub dry_run: bool,
    /// Each photo's marks after (or, on a dry run, as they would be).
    pub photos: Vec<MarkedOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct MarkedOut {
    pub file: PathBuf,
    pub flag: Option<String>,
    pub stars: Option<u8>,
    pub label: Option<String>,
}

/// `shotseer mark`: set flags, stars and labels as the app does (records, change times, sidecars).
pub fn mark(files: Vec<PathBuf>, flag: Option<FlagArg>, stars: Option<u8>, label: Option<LabelArg>, dry_run: bool) -> Result<()> {
    if flag.is_none() && stars.is_none() && label.is_none() {
        return Err(fail(Code::Usage, "say what to set: --flag, --stars or --label"));
    }
    let flag = flag.map(|f| match f {
        FlagArg::Pick => Some("pick"),
        FlagArg::Reject => Some("reject"),
        FlagArg::None => None,
    });
    let label = label.map(|l| match l {
        LabelArg::None => None,
        l => Some(format!("{l:?}")),
    });
    let mut o = MarkOut { dry_run, photos: vec![] };
    for f in files {
        let f = std::fs::canonicalize(&f).map_err(|_| fail(Code::NotFound, format!("{} isn't there", f.display())))?;
        let root = shotseer::library::root_of(&f)
            .ok_or_else(|| fail(Code::NotALibrary, format!("{} is not in a shotseer library", f.display())))?;
        let rel = f.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
        if !dry_run {
            if let Some(fl) = flag {
                shotseer::library::set_flag(&f, fl)?;
            }
            if let Some(n) = stars {
                shotseer::library::set_rating(&f, n)?;
            }
            if let Some(l) = &label {
                shotseer::library::set_label(&f, l.as_deref())?;
            }
        }
        let now = |m: Option<String>, given: Option<Option<&str>>| match given {
            Some(g) => g.map(str::to_string),
            None => m,
        };
        let m = MarkedOut {
            flag: now(shotseer::library::load_flags(&root).remove(&rel), flag),
            stars: match stars {
                Some(0) => None,
                Some(n) => Some(n),
                None => shotseer::library::load_ratings(&root).remove(&rel),
            },
            label: now(shotseer::library::load_labels(&root).remove(&rel), label.as_ref().map(|l| l.as_deref())),
            file: f,
        };
        say!(
            "{}{}: {} {} {}",
            if dry_run { "would be " } else { "" },
            m.file.display(),
            m.flag.as_deref().unwrap_or("unflagged"),
            m.stars.map(|n| "★".repeat(n as usize)).unwrap_or_else(|| "no stars".into()),
            m.label.as_deref().unwrap_or("no label")
        );
        o.photos.push(m);
    }
    if out::json() {
        out::emit("mark", &o)?;
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct CompletionsOut {
    pub shell: String,
    pub script: String,
}

/// `shotseer completions <shell>`: the script on stdout (under --json, inside an object).
pub fn completions(shell: clap_complete::Shell) -> Result<()> {
    let mut buf = vec![];
    clap_complete::generate(shell, &mut crate::command(), "shotseer", &mut buf);
    if out::json() {
        return out::emit("completions", &CompletionsOut { shell: shell.to_string(), script: String::from_utf8_lossy(&buf).into_owned() });
    }
    use std::io::Write as _;
    std::io::stdout().write_all(&buf)?;
    Ok(())
}
