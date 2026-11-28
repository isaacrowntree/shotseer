//! People (`people setup|index|list|name|merge|forget`): ADR 0018.

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::people::{self, Store};

fn library(l: Option<PathBuf>) -> Result<PathBuf> {
    match l.or_else(|| Settings::load().photos.dest) {
        Some(l) if l.is_dir() => Ok(l),
        Some(l) => Err(fail(Code::NotALibrary, format!("{} isn't there", l.display()))),
        None => Err(fail_hint(Code::NoLibrary, "No photo library.", "Pass one, or set it in Siftshot ▸ Settings.")),
    }
}

fn open(l: Option<PathBuf>) -> Result<(PathBuf, Store)> {
    let lib = library(l)?;
    if !Store::path(&lib).exists() {
        return Err(fail_hint(Code::NotFound, format!("No people found in {} yet.", lib.display()), "siftshot people index"));
    }
    let st = Store::open(&lib)?;
    Ok((lib, st))
}

fn person(st: &Store, who: &str) -> Result<i64> {
    people::find_person(st, who).map_err(|e| fail(Code::NotFound, format!("{e:#}")))
}

#[derive(Serialize, JsonSchema)]
pub struct SetupOut {
    pub enabled: bool,
    pub commercial: Option<bool>,
    /// The identity model People uses ("ArcFace", "SFace").
    pub model: Option<String>,
    pub dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct IndexOut {
    pub photos: u32,
    pub faces: u32,
    pub reembedded: u32,
    pub persons: u32,
    pub model: Option<String>,
    pub backend: String,
    pub note: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct PeopleOut {
    pub people: Vec<PersonOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct PersonOut {
    pub id: i64,
    pub name: Option<String>,
    pub photos: u32,
    pub hidden: bool,
}

/// `name`, `merge`, `forget`: who changed (or would).
#[derive(Serialize, JsonSchema)]
pub struct ChangeOut {
    /// The person kept or changed.
    pub person: Option<i64>,
    pub name: Option<String>,
    /// merge: the people folded into `person`; forget: who was forgotten.
    pub others: Vec<i64>,
    /// forget: faces removed (or that would be).
    pub faces: Option<usize>,
    /// forget --all.
    pub all: bool,
    pub dry_run: bool,
}

pub fn run(cmd: PeopleCmd) -> Result<()> {
    match cmd {
        PeopleCmd::Setup { state, commercial, yes, dry_run } => {
            let mut s = Settings::load();
            match state {
                OnOff::Off => s.people.enabled = false,
                OnOff::On => {
                    let c = match commercial {
                        Some(YesNo::Yes) => true,
                        Some(YesNo::No) => false,
                        None => {
                            return Err(fail(Code::Usage, "answer --commercial yes|no: do you use siftshot for paid or commercial work?"));
                        }
                    };
                    s.people.enabled = true;
                    s.people.commercial = Some(c);
                    s.people.arcface_terms = None;
                    if !c && !dry_run {
                        eprintln!("{}", siftshot::components::ARCFACE_TERMS);
                        out::confirm("Accept and use ArcFace?", yes)
                            .map_err(|e| e.context("People not switched on (answer --commercial yes to use SFace, Apache-2.0, instead)"))?;
                        s.people.arcface_terms = Some(format!(
                            "{} @ {}",
                            siftshot::components::ARCFACE_TERMS_VERSION,
                            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
                        ));
                    }
                }
            }
            if !dry_run {
                s.save()?;
            }
            let m = people::model::wanted(&s.people);
            say!(
                "People {} {}{}.{}",
                if dry_run { "would be" } else { "is" },
                if s.people.enabled { "on" } else { "off" },
                if s.people.enabled { format!(", using {}", m.name()) } else { String::new() },
                if s.people.enabled { " Install its model with: siftshot components --install" } else { "" }
            );
            if out::json() {
                out::emit(
                    "people setup",
                    &SetupOut {
                        enabled: s.people.enabled,
                        commercial: s.people.commercial,
                        model: s.people.enabled.then(|| m.name().to_string()),
                        dry_run,
                    },
                )?;
            }
        }
        PeopleCmd::Index { library: l, limit } => {
            let lib = library(l)?;
            let s = Settings::load().people;
            if !s.enabled {
                return Err(fail_hint(Code::Usage, "People is off.", "siftshot people setup on --commercial yes|no"));
            }
            let t = std::time::Instant::now();
            let r = people::index_library(&lib, &s, limit, |d, total| {
                if d % 64 == 0 || d == total {
                    out::progress(&format!("  photos {d}/{total}"));
                }
                true
            })?;
            out::end_progress();
            if let Some(n) = &r.note {
                say!("{n}");
            }
            say!(
                "{} photos, {} faces ({} re-embedded) with {} on {} in {:.0}s; {} people.",
                r.photos,
                r.faces,
                r.reembedded,
                r.model.map(|m| m.name()).unwrap_or("?"),
                r.backend,
                t.elapsed().as_secs_f32(),
                r.persons
            );
            if out::json() {
                out::emit(
                    "people index",
                    &IndexOut {
                        photos: r.photos,
                        faces: r.faces,
                        reembedded: r.reembedded,
                        persons: r.persons,
                        model: r.model.map(|m| m.name().to_string()),
                        backend: r.backend.clone(),
                        note: r.note.clone(),
                    },
                )?;
            }
        }
        PeopleCmd::List { library: l, all } => {
            let (_, st) = open(l)?;
            let list: Vec<PersonOut> = people::persons(&st)?
                .into_iter()
                .filter(|p| all || !p.hidden)
                .map(|p| PersonOut { id: p.id, name: p.name, photos: p.photos, hidden: p.hidden })
                .collect();
            if out::json() {
                return out::emit("people list", &PeopleOut { people: list });
            }
            for p in list {
                println!(
                    "#{:<5} {:<30} {:>6} photos{}",
                    p.id,
                    p.name.as_deref().unwrap_or("(no name)"),
                    p.photos,
                    if p.hidden { "  hidden" } else { "" }
                );
            }
        }
        PeopleCmd::Name { person: who, name, library: l, dry_run } => {
            let (_, st) = open(l)?;
            let id = person(&st, &who)?;
            if !dry_run {
                st.rename(id, Some(&name))?;
                names_changed(&st, &[id]);
            }
            let shown = if name.trim().is_empty() { "unnamed".to_string() } else { format!("{:?}", name.trim()) };
            say!("#{id} {} {shown}", if dry_run { "would be" } else { "is" });
            if out::json() {
                let name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
                out::emit("people name", &ChangeOut { person: Some(id), name, others: vec![], faces: None, all: false, dry_run })?;
            }
        }
        PeopleCmd::Merge { persons, library: l, dry_run } => {
            let (_, st) = open(l)?;
            if persons.len() < 2 {
                return Err(fail(Code::Usage, "name at least two people to merge"));
            }
            let ids: Vec<i64> = persons.iter().map(|p| person(&st, p)).collect::<Result<_>>()?;
            if !dry_run {
                st.merge(ids[0], &ids[1..])?;
                names_changed(&st, &ids[..1]);
            }
            say!("{} into #{}", if dry_run { "Would merge" } else { "Merged" }, ids[0]);
            if out::json() {
                let name = st.person(ids[0])?.and_then(|p| p.name);
                out::emit(
                    "people merge",
                    &ChangeOut { person: Some(ids[0]), name, others: ids[1..].to_vec(), faces: None, all: false, dry_run },
                )?;
            }
        }
        PeopleCmd::Forget { person: who, all, library: l, yes, dry_run } => {
            let lib = library(l)?;
            if all {
                if dry_run {
                    say!("Would delete every face, person and name found in {} and switch People off.", lib.display());
                } else {
                    out::confirm(&format!("Delete every face, person and name found in {}? Photos stay as they are.", lib.display()), yes)?;
                    let mut s = Settings::load();
                    s.people.enabled = false;
                    s.save()?;
                    people::store::forget_all(&lib)?;
                    say!("Every face, vector, crop and name in {} is deleted, and People is off.", lib.display());
                }
                if out::json() {
                    out::emit("people forget", &ChangeOut { person: None, name: None, others: vec![], faces: None, all: true, dry_run })?;
                }
            } else {
                let Some(who) = who else { return Err(fail(Code::Usage, "name a person, or --all")) };
                let (_, st) = open(Some(lib.clone()))?;
                let id = person(&st, &who)?;
                let photos: Vec<PathBuf> = st.photos_of(id)?.into_iter().map(|r| st.abs(&r)).collect();
                let n = if dry_run {
                    say!("Would forget #{id} ({} photos).", photos.len());
                    None
                } else {
                    let n = st.forget_person(id)?;
                    for p in &photos {
                        siftshot::xmp::after_change(p, siftshot::xmp::Force::default());
                    }
                    say!("Forgot #{id} and {n} faces.");
                    Some(n)
                };
                if out::json() {
                    out::emit("people forget", &ChangeOut { person: None, name: None, others: vec![id], faces: n, all: false, dry_run })?;
                }
            }
        }
    }
    Ok(())
}

/// Person names go into the XMP sidecars when that's on.
fn names_changed(st: &Store, persons: &[i64]) {
    if !Settings::load().people.xmp_names {
        return;
    }
    for &p in persons {
        for r in st.photos_of(p).unwrap_or_default() {
            siftshot::xmp::after_change(&st.abs(&r), siftshot::xmp::Force::default());
        }
    }
}
