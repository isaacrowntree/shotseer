//! People (`people setup|index|list|name|merge|forget`): ADR 0018.

use crate::*;
use siftshot::people::{self, Store};
use std::path::Path;

fn library(l: Option<PathBuf>) -> Result<PathBuf> {
    match l.or_else(|| Settings::load().photos.dest) {
        Some(l) if l.is_dir() => Ok(l),
        Some(l) => bail!("{} isn't there", l.display()),
        None => bail!("no photo library: pass one, or set it with an import first"),
    }
}

fn open(l: Option<PathBuf>) -> Result<(PathBuf, Store)> {
    let lib = library(l)?;
    if !Store::path(&lib).exists() {
        bail!("no people found in {} yet (siftshot people index)", lib.display());
    }
    let st = Store::open(&lib)?;
    Ok((lib, st))
}

fn ask(q: &str) -> bool {
    print!("{q} [y/N] ");
    std::io::stdout().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    s.trim().eq_ignore_ascii_case("y")
}

pub fn run(cmd: PeopleCmd) -> Result<()> {
    match cmd {
        PeopleCmd::Setup { state, commercial } => {
            let mut s = Settings::load();
            match state.as_str() {
                "off" => s.people.enabled = false,
                "on" => {
                    let c = match commercial.as_deref() {
                        Some("yes") => true,
                        Some("no") => false,
                        _ => bail!("answer --commercial yes|no: do you use siftshot for paid or commercial work?"),
                    };
                    s.people.enabled = true;
                    s.people.commercial = Some(c);
                    s.people.arcface_terms = None;
                    if !c {
                        println!("{}", siftshot::components::ARCFACE_TERMS);
                        if !ask("Accept and use ArcFace?") {
                            bail!("not switched on (answer --commercial yes to use SFace, Apache-2.0, instead)");
                        }
                        s.people.arcface_terms = Some(format!(
                            "{} @ {}",
                            siftshot::components::ARCFACE_TERMS_VERSION,
                            chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
                        ));
                    }
                }
                other => bail!("on or off, not {other}"),
            }
            s.save()?;
            let m = people::model::wanted(&s.people);
            println!(
                "People is {}{}. Install its model with: siftshot components --install",
                if s.people.enabled { "on" } else { "off" },
                if s.people.enabled { format!(", using {}", m.name()) } else { String::new() }
            );
        }
        PeopleCmd::Index { library: l, limit } => {
            let lib = library(l)?;
            let s = Settings::load().people;
            if !s.enabled {
                bail!("People is off: siftshot people setup on --commercial yes|no");
            }
            let t = std::time::Instant::now();
            let r = people::index_library(&lib, &s, limit, |d, total| {
                if d % 64 == 0 || d == total {
                    print!("\r  photos {d}/{total}   ");
                    std::io::stdout().flush().ok();
                }
                true
            })?;
            if let Some(n) = &r.note {
                println!("\n{n}");
            }
            println!(
                "\n{} photos, {} faces ({} re-embedded) with {} on {} in {:.0}s; {} people.",
                r.photos,
                r.faces,
                r.reembedded,
                r.model.map(|m| m.name()).unwrap_or("?"),
                r.backend,
                t.elapsed().as_secs_f32(),
                r.persons
            );
        }
        PeopleCmd::List { library: l, all } => {
            let (_, st) = open(l)?;
            for p in people::persons(&st)?.into_iter().filter(|p| all || !p.hidden) {
                println!(
                    "#{:<5} {:<30} {:>6} photos{}",
                    p.id,
                    p.name.as_deref().unwrap_or("(no name)"),
                    p.photos,
                    if p.hidden { "  hidden" } else { "" }
                );
            }
        }
        PeopleCmd::Name { person, name, library: l } => {
            let (lib, st) = open(l)?;
            let id = people::find_person(&st, &person)?;
            st.rename(id, Some(&name))?;
            names_changed(&lib, &st, &[id]);
            println!("#{id} is {}", if name.trim().is_empty() { "unnamed".to_string() } else { format!("{:?}", name.trim()) });
        }
        PeopleCmd::Merge { persons, library: l } => {
            let (lib, st) = open(l)?;
            if persons.len() < 2 {
                bail!("name at least two people to merge");
            }
            let ids: Vec<i64> = persons.iter().map(|p| people::find_person(&st, p)).collect::<Result<_>>()?;
            st.merge(ids[0], &ids[1..])?;
            names_changed(&lib, &st, &ids[..1]);
            println!("Merged into #{}", ids[0]);
        }
        PeopleCmd::Forget { person, all, library: l, yes } => {
            let lib = library(l)?;
            if all {
                if !yes && !ask(&format!("Delete every face, person and name found in {}? Photos stay as they are.", lib.display())) {
                    return Ok(());
                }
                let mut s = Settings::load();
                s.people.enabled = false;
                s.save()?;
                people::store::forget_all(&lib)?;
                println!("Every face, vector, crop and name in {} is deleted, and People is off.", lib.display());
            } else {
                let Some(who) = person else { bail!("name a person, or --all") };
                let (_, st) = open(Some(lib.clone()))?;
                let id = people::find_person(&st, &who)?;
                let photos: Vec<PathBuf> = st.photos_of(id)?.into_iter().map(|r| lib.join(r)).collect();
                let n = st.forget_person(id)?;
                for p in photos {
                    siftshot::xmp::after_change(&p, siftshot::xmp::Force::default());
                }
                println!("Forgot #{id} and {n} faces.");
            }
        }
    }
    Ok(())
}

/// Person names go into the XMP sidecars when that's on.
fn names_changed(lib: &Path, st: &Store, persons: &[i64]) {
    if !Settings::load().people.xmp_names {
        return;
    }
    for &p in persons {
        for r in st.photos_of(p).unwrap_or_default() {
            siftshot::xmp::after_change(&lib.join(r), siftshot::xmp::Force::default());
        }
    }
}
