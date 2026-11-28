//! Finding and organising a library (`search`, `similar`, `collections`, `catalog`, `keywords`).

use crate::*;
use siftshot::{catalog, collections, ml};

/// The library to work on: the one given, else the photo library in Settings.
pub(crate) fn library_or_default(library: Option<PathBuf>) -> Result<PathBuf> {
    let l =
        library.or(Settings::load().photos.dest).ok_or_else(|| anyhow::anyhow!("no library: pass --library or set the photo library"))?;
    anyhow::ensure!(l.join(siftshot::library::STATE_DIR).is_dir(), "{} isn't a siftshot library (or isn't plugged in)", l.display());
    Ok(l)
}

pub fn search(phrase: Vec<String>, library: Option<PathBuf>, n: usize, json: bool) -> Result<()> {
    let library = library_or_default(library)?;
    let input = phrase.join(" ");
    let t = std::time::Instant::now();
    let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
    let lib = library.clone();
    let text = move |t: &str| collections::text_files(&lib, t, 2000);
    let a = siftshot::find::search(&library, &cat, &input, chrono::Local::now().date_naive(), &text)?;
    if json {
        let rows: Vec<serde_json::Value> = a
            .found
            .iter()
            .take(n)
            .map(|f| {
                serde_json::json!({
                    "files": f.files.iter().map(|r| library.join(r)).collect::<Vec<_>>(),
                    "taken": f.taken, "band": f.band, "why": f.why, "score": f.score,
                })
            })
            .collect();
        let out = serde_json::json!({
            "query": a.parsed.query, "understood": a.parsed.understood,
            "photos": a.shots, "analysed": a.analysed, "matches": a.found.len(), "results": rows,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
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
        println!("  {}", library.join(&f.files[0]).display());
    }
    Ok(())
}

pub fn similar(file: Option<PathBuf>, n: usize, duplicates: bool, library: Option<PathBuf>, window: u64, min: f32) -> Result<()> {
    if duplicates {
        let library = library_or_default(library)?;
        let dir = catalog::default_dir();
        let cat = catalog::Catalog::refresh_in(&dir, &library)?;
        let o = ml::DupOptions { window_ms: window as i64 * 1000, min_cos: min };
        let groups = ml::library_near_duplicates(&library, &cat, o)?;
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
    let file = file.ok_or_else(|| anyhow::anyhow!("name a photo, or pass --duplicates"))?;
    let file = std::fs::canonicalize(&file).unwrap_or(file);
    let root = siftshot::library::root_of(&file).ok_or_else(|| anyhow::anyhow!("{} is not in a siftshot library", file.display()))?;
    let rel = file.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
    let store = ml::Store::open(&root)?;
    for h in ml::similar(&store, &rel, n)? {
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
        name: String,
        #[command(flatten)]
        q: QueryArgs,
    },
    /// The shots in a collection (by name or id), or in an unsaved query.
    Show {
        name: Option<String>,
        #[command(flatten)]
        q: QueryArgs,
    },
    /// Delete a collection (by name or id).
    Remove { name: String },
}

#[derive(clap::Args, Default)]
pub struct QueryArgs {
    /// pick, reject or none (repeat for any of them).
    #[arg(long = "flag")]
    flags: Vec<String>,
    /// At least this many stars.
    #[arg(long)]
    stars: Option<u8>,
    /// Red, Yellow, Green, Blue, Purple or none.
    #[arg(long = "label")]
    labels: Vec<String>,
    /// Shot on or after (YYYY-MM-DD).
    #[arg(long)]
    from: Option<String>,
    /// Shot on or before (YYYY-MM-DD).
    #[arg(long)]
    to: Option<String>,
    #[arg(long = "camera")]
    cameras: Vec<String>,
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
    /// A person id (face identities).
    #[arg(long = "person")]
    people: Vec<String>,
}

impl QueryArgs {
    fn query(self) -> collections::Query {
        collections::Query {
            flags: self.flags,
            min_stars: self.stars,
            labels: self.labels,
            from: self.from,
            to: self.to,
            cameras: self.cameras,
            lenses: self.lenses,
            folder: self.folder,
            keywords: self.keywords,
            words: self.words,
            text: self.text,
            people: self.people,
            sharp: self.sharp,
            ..Default::default()
        }
    }
}

pub fn collections(cmd: CollectionsCmd, library: Option<PathBuf>) -> Result<()> {
    let library = library_or_default(library)?;
    let find = |name: &str| collections::load(&library).into_iter().find(|c| c.id == name || c.name.eq_ignore_ascii_case(name));
    match cmd {
        CollectionsCmd::List => {
            for c in collections::load(&library) {
                println!("{}  {}  {}", c.id, c.name, serde_json::to_string(&c.query)?);
            }
        }
        CollectionsCmd::Add { name, q } => {
            let id = find(&name).map(|c| c.id).unwrap_or_default();
            let c = collections::put(&library, collections::Collection { id, name, query: q.query() })?;
            println!("Saved {} ({})", c.name, c.id);
        }
        CollectionsCmd::Show { name, q } => {
            let query = match name {
                Some(n) => find(&n).ok_or_else(|| anyhow::anyhow!("no collection {n:?}"))?.query,
                None => q.query(),
            };
            let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
            let lib = library.clone();
            let text = move |t: &str| collections::text_files(&lib, t, 2000);
            let people = siftshot::find::Directory::load(&library);
            let shots = siftshot::find::run(&library, &cat, &query, &text, &people)?;
            println!("{} photos", shots.len());
            for s in shots {
                println!("  {}", library.join(&s.files[0]).display());
            }
        }
        CollectionsCmd::Remove { name } => {
            let c = find(&name).ok_or_else(|| anyhow::anyhow!("no collection {name:?}"))?;
            collections::remove(&library, &c.id)?;
            println!("Removed {}", c.name);
        }
    }
    Ok(())
}

pub fn duplicates(places: Vec<PathBuf>, library: Option<PathBuf>, near: bool, json: bool) -> Result<()> {
    let library = library_or_default(library)?;
    let places = siftshot::duplicates::default_places(&library, &places);
    let exact = siftshot::duplicates::exact(&places, &|| false)?;
    let near = if near {
        let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
        ml::library_near_duplicates(&library, &cat, ml::DupOptions::default())?
    } else {
        vec![]
    };
    if json {
        let near: Vec<serde_json::Value> = near
            .iter()
            .map(|g| serde_json::json!({ "files": g.members.iter().map(|m| library.join(m)).collect::<Vec<_>>(), "keep": g.best, "similarity": g.similarity }))
            .collect();
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "places": places, "exact": exact, "near": near }))?);
        return Ok(());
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
    for g in &near {
        println!("\n  look-alikes (≥ {:.3})", g.similarity);
        for (i, m) in g.members.iter().enumerate() {
            println!("  {} {}", if i == g.best { "keep" } else { "    " }, library.join(m).display());
        }
    }
    Ok(())
}

pub fn stats(library: Option<PathBuf>, json: bool) -> Result<()> {
    let library = library_or_default(library)?;
    let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &library)?;
    let s = siftshot::stats::of(&cat, &collections::Marks::load(&library));
    if json {
        println!("{}", serde_json::to_string_pretty(&s)?);
        return Ok(());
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

pub fn catalog(library: Option<PathBuf>, offline: bool) -> Result<()> {
    let dir = catalog::default_dir();
    if offline {
        let off = catalog::offline_libraries_in(&dir);
        if off.is_empty() {
            println!("Every catalogued library is plugged in.");
        }
        for c in off {
            let days = catalog::offline_days(&c);
            println!("{} (offline; last seen {}): {} days, {} files", c.root.display(), c.seen, days.len(), c.files.len());
            for d in days.iter().take(10) {
                println!("  {}  {} shots", d.name, d.shots);
            }
        }
        return Ok(());
    }
    let library = library_or_default(library)?;
    let t = std::time::Instant::now();
    // A scan: photos moved outside Siftshot get their state back first.
    let r = siftshot::photo_state::reattach::run(&library, siftshot::photo_state::reattach::Mode::Apply)?;
    print_reattached(&r, false);
    let c = catalog::Catalog::refresh_in(&dir, &library)?;
    println!("Catalogued {} files ({} shots) of {} in {:.1?}", c.files.len(), c.shots().len(), library.display(), t.elapsed());
    Ok(())
}

/// What a re-attach did, as the CLI says it (quietly: nothing when nothing happened).
pub fn print_reattached(r: &siftshot::photo_state::reattach::Reattached, dry_run: bool) {
    if dry_run {
        for (f, t) in &r.moved {
            println!("  {f} → {t}");
        }
        println!("Would reattach edits for {} photos moved outside Siftshot (dry run: nothing changed)", r.moved.len());
    } else if let Some(n) = r.note() {
        println!("{n}");
    }
    if r.from_sidecars > 0 {
        println!("Took marks and edits from the sidecars of {} photos that arrived without them", r.from_sidecars);
    }
    if !r.ambiguous.is_empty() {
        println!(
            "Left alone ({} photos): the same content is in more than one file, so it isn't clear which one they moved to:",
            r.ambiguous.len()
        );
        for a in &r.ambiguous {
            println!("  {a}");
        }
    }
    for e in &r.errors {
        eprintln!("warning: {e}");
    }
}

/// Find photos moved or renamed outside Siftshot and carry their edits, marks, faces and the rest
/// to where they are now.
pub fn reattach(library: Option<PathBuf>, dry_run: bool) -> Result<()> {
    use siftshot::photo_state::reattach::{Mode, run};
    let library = library_or_default(library)?;
    let r = run(&library, if dry_run { Mode::DryRun } else { Mode::Apply })?;
    print_reattached(&r, dry_run);
    if r.moved.is_empty() && r.ambiguous.is_empty() && r.from_sidecars == 0 && !dry_run {
        println!("Nothing moved outside Siftshot.");
    }
    if !r.unknown.is_empty() {
        println!("{} photos with edits or marks are missing and were never seen moving (deleted, or on another drive).", r.unknown.len());
    }
    Ok(())
}

#[derive(clap::Args)]
pub struct IptcArgs {
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    caption: Option<String>,
    #[arg(long)]
    headline: Option<String>,
    #[arg(long)]
    creator: Option<String>,
    #[arg(long)]
    copyright: Option<String>,
    /// Sublocation (IPTC Location).
    #[arg(long)]
    location: Option<String>,
    #[arg(long)]
    city: Option<String>,
    #[arg(long)]
    state: Option<String>,
    #[arg(long)]
    country: Option<String>,
    /// ISO country code ("AU").
    #[arg(long)]
    country_code: Option<String>,
}

pub fn keywords(files: Vec<PathBuf>, add: Vec<String>, remove: Vec<String>, clear: bool, iptc: IptcArgs) -> Result<()> {
    anyhow::ensure!(!files.is_empty(), "name the photos");
    let iptc_given = [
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
    ]
    .iter()
    .any(|v| v.is_some());
    for f in files {
        let f = std::fs::canonicalize(&f).unwrap_or(f);
        let root = siftshot::library::root_of(&f).ok_or_else(|| anyhow::anyhow!("{} is not in a siftshot library", f.display()))?;
        let rel = f.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
        if clear {
            siftshot::library::set_keywords(&f, &[])?;
        }
        let now = if !add.is_empty() || !remove.is_empty() {
            siftshot::library::edit_keywords(&f, &add, &remove)?
        } else {
            siftshot::library::load_keywords(&root).remove(&rel).unwrap_or_default()
        };
        if iptc_given {
            let mut cur = siftshot::library::load_iptc(&root).remove(&rel).unwrap_or_default();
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
            siftshot::library::set_iptc(&f, &cur)?;
        }
        let i = siftshot::library::load_iptc(&root).remove(&rel).unwrap_or_default();
        println!(
            "{}: {}{}",
            f.display(),
            if now.is_empty() { "no keywords".into() } else { now.join(", ") },
            if i.is_empty() { String::new() } else { format!("; {}", serde_json::to_string(&i)?) }
        );
    }
    Ok(())
}
