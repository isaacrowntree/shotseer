//! `siftshot lightroom import`: a Lightroom Classic catalog's work into a Siftshot library
//! (`siftshot::lightroom::import`; the catalog is only read).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::lightroom::import as lr;

#[derive(Serialize, JsonSchema)]
pub struct ImportOut {
    pub catalog: PathBuf,
    pub library: PathBuf,
    pub dry_run: bool,
    /// Lightroom had the catalog open, so a private copy was read.
    pub read_a_copy: bool,
    /// Photos in the catalog (virtual copies aside), and of those found in the library.
    pub photos: usize,
    pub matched: usize,
    /// Catalog photos the library doesn't have (Lightroom's paths). Nothing is copied: import them first.
    pub not_in_library: Vec<String>,
    /// Each catalog folder and the library folder its photos were found in (null: none found).
    pub folders: Vec<FolderOut>,
    /// Values taken from Lightroom (or that would be): photo (library-relative), kind (flag, stars,
    /// label, keywords, iptc), Siftshot's value before, Lightroom's.
    pub changes: Vec<ChangeOut>,
    /// Values Siftshot changed after Lightroom last touched the photo: kept as they are.
    pub kept: Vec<ChangeOut>,
    pub collections: Vec<CollectionOut>,
    pub virtual_copies: usize,
    /// Lightroom label names Siftshot doesn't use (a custom label set): left out.
    pub unknown_labels: Vec<String>,
    /// Parts of the catalog that couldn't be read (left out, the rest imported).
    pub notes: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct FolderOut {
    pub lightroom: String,
    pub library: Option<String>,
    pub photos: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct ChangeOut {
    pub photo: String,
    pub kind: String,
    #[schemars(with = "serde_json::Value")]
    pub siftshot: serde_json::Value,
    #[schemars(with = "serde_json::Value")]
    pub lightroom: serde_json::Value,
}

#[derive(Serialize, JsonSchema)]
pub struct CollectionOut {
    pub name: String,
    pub id: String,
    pub photos: usize,
    /// Its photos the library doesn't have.
    pub missing: usize,
    /// new, updated, same or skipped.
    pub action: String,
    pub note: Option<String>,
}

fn change(c: &lr::Change) -> ChangeOut {
    ChangeOut { photo: c.photo.clone(), kind: c.kind.clone(), siftshot: c.siftshot.clone(), lightroom: c.lightroom.clone() }
}

fn short(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "none".into(),
        serde_json::Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

pub fn import(catalog: &std::path::Path, into: Option<PathBuf>, dry_run: bool, yes: bool) -> Result<()> {
    if !catalog.is_file() {
        return Err(fail(Code::NotFound, format!("{} isn't there", catalog.display())));
    }
    let library = cli::find::library_or_default(into)?;
    let cat = lr::read(catalog)?;
    if cat.read_a_copy {
        say!("Lightroom has the catalog open: reading a copy of it (the catalog itself is never written).");
    }
    let plan = lr::plan(&cat, &library, &lr::catalog_id(catalog))?;
    let o = ImportOut {
        catalog: catalog.to_path_buf(),
        library: library.clone(),
        dry_run,
        read_a_copy: cat.read_a_copy,
        photos: cat.photos.len(),
        matched: plan.matched,
        not_in_library: plan.not_in_library.clone(),
        folders: plan
            .folders
            .iter()
            .map(|f| FolderOut { lightroom: f.lightroom.clone(), library: f.library.clone(), photos: f.photos })
            .collect(),
        changes: plan.changes.iter().map(change).collect(),
        kept: plan.kept.iter().map(change).collect(),
        collections: plan
            .collections
            .iter()
            .map(|c| CollectionOut {
                name: c.name.clone(),
                id: c.id.clone(),
                photos: c.photos,
                missing: c.missing,
                action: c.action.clone(),
                note: c.note.clone(),
            })
            .collect(),
        virtual_copies: plan.virtual_copies,
        unknown_labels: plan.unknown_labels.clone(),
        notes: plan.notes.clone(),
    };
    if !out::json() {
        println!("{}: {} photos, {} of them in {}.", catalog.display(), o.photos, o.matched, library.display());
        for f in &o.folders {
            match &f.library {
                Some(l) => println!("  folder {} → {}  ({} photos)", f.lightroom, if l.is_empty() { "(library top)" } else { l }, f.photos),
                None => println!("  folder {} → not in the library", f.lightroom),
            }
        }
        let mut by: std::collections::BTreeMap<&str, usize> = Default::default();
        for c in &o.changes {
            *by.entry(c.kind.as_str()).or_default() += 1;
        }
        let would = if dry_run { "would take" } else { "takes" };
        println!(
            "From Lightroom ({would}): {}",
            if by.is_empty() {
                "nothing new".to_string()
            } else {
                by.iter().map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ")
            }
        );
        for c in o.changes.iter().take(if dry_run { 40 } else { 0 }) {
            println!("  {} {}: {} → {}", c.photo, c.kind, short(&c.siftshot), short(&c.lightroom));
        }
        if !o.kept.is_empty() {
            println!("Kept Siftshot's ({} values changed here after Lightroom's last change):", o.kept.len());
            for c in o.kept.iter().take(20) {
                println!("  {} {}: kept {} (Lightroom: {})", c.photo, c.kind, short(&c.siftshot), short(&c.lightroom));
            }
        }
        for c in &o.collections {
            println!(
                "  collection {:?}: {} ({} photos{}){}",
                c.name,
                c.action,
                c.photos,
                if c.missing > 0 { format!(", {} not in the library", c.missing) } else { String::new() },
                c.note.as_deref().map(|n| format!(": {n}")).unwrap_or_default()
            );
        }
        if !o.not_in_library.is_empty() {
            println!(
                "{} photos aren't in the library (nothing is copied; import their folders first, then run this again).",
                o.not_in_library.len()
            );
        }
        if o.virtual_copies > 0 {
            println!("{} virtual copies left out (Siftshot has no virtual copies).", o.virtual_copies);
        }
        if !o.unknown_labels.is_empty() {
            println!("Label names Siftshot doesn't use, left out: {}", o.unknown_labels.join(", "));
        }
        for n in &o.notes {
            println!("note: {n}");
        }
    }
    if dry_run {
        say!("Dry run: nothing changed.");
        if out::json() {
            out::emit("lightroom import", &o)?;
        }
        return Ok(());
    }
    let work = !plan.changes.is_empty() || plan.collections.iter().any(|c| c.action == "new" || c.action == "updated");
    if work {
        out::confirm(
            &format!(
                "Take {} values and {} collections from Lightroom into {}?",
                plan.changes.len(),
                plan.collections.iter().filter(|c| c.action == "new" || c.action == "updated").count(),
                library.display()
            ),
            yes,
        )?;
        let a = lr::apply(plan, &library)?;
        say!("Done: {} values on {} photos, {} collections.", a.values, a.photos, a.collections);
    } else {
        say!("Nothing to change.");
    }
    if out::json() {
        out::emit("lightroom import", &o)?;
    }
    Ok(())
}
