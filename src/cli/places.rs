//! Places (`places status|lookup|find|list|tag`): where photos were taken and their place names
//! (ADR 0022). Lookups are offline, from the "Place names" component (GeoNames, CC BY 4.0).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::media::Kind;
use siftshot::places::{self, Outcome, Place};

fn need_index() -> Result<std::sync::Arc<places::index::Gazetteer>> {
    places::gazetteer().ok_or_else(|| {
        fail_hint(Code::NoModels, "Place names aren't installed.", format!("siftshot components --install --only {}", places::COMPONENT))
    })
}

fn print_place(p: &Place) {
    if p.km > 0.0 {
        say!("{} ({:.1} km away; {:.5}, {:.5})", p.label(), p.km, p.lat, p.lon);
    } else {
        say!("{} ({:.5}, {:.5}; {} people)", p.label(), p.lat, p.lon, p.population);
    }
}

/// `places status --json`.
#[derive(Serialize, JsonSchema)]
pub struct StatusOut {
    pub installed: bool,
    pub version: Option<String>,
    pub places: usize,
    pub attribution: &'static str,
}

/// `places lookup --json` and `places find --json`: the place, or null when there's none.
#[derive(Serialize, JsonSchema)]
pub struct PlaceOut {
    pub place: Option<Place>,
}

pub fn status() -> Result<()> {
    let i = siftshot::components::installed(places::COMPONENT);
    let g = places::gazetteer();
    let s = StatusOut {
        installed: g.is_some(),
        version: i.map(|i| i.version),
        places: g.map_or(0, |g| g.len()),
        attribution: places::ATTRIBUTION.trim(),
    };
    if out::json() {
        return out::emit("places status", &s);
    }
    if s.installed {
        say!("Place names: {} ({} places). {}", s.version.unwrap_or_default(), s.places, s.attribution);
    } else {
        say!("Place names aren't installed (siftshot components --install --only {}).", places::COMPONENT);
    }
    Ok(())
}

pub fn lookup(lat: f64, lon: f64, km: f64) -> Result<()> {
    if places::valid([lat, lon]).is_none() {
        return Err(fail(Code::Usage, "latitude is -90 to 90 and longitude -180 to 180"));
    }
    if !(km.is_finite() && km > 0.0) {
        return Err(fail(Code::Usage, "--km is a distance above 0"));
    }
    let p = need_index()?.locate([lat, lon], km);
    if out::json() {
        return out::emit("places lookup", &PlaceOut { place: p });
    }
    match &p {
        Some(p) => print_place(p),
        None => say!("No named place within {km} km."),
    }
    Ok(())
}

pub fn find(name: Vec<String>) -> Result<()> {
    let name = name.join(" ");
    let p = need_index()?.find(&name);
    if out::json() {
        return out::emit("places find", &PlaceOut { place: p });
    }
    match &p {
        Some(p) => print_place(p),
        None => say!("No place called {name:?}."),
    }
    Ok(())
}

#[derive(Serialize, JsonSchema)]
pub struct Located {
    /// The shot's main file, library-relative.
    pub file: String,
    pub taken: String,
    pub lat: f64,
    pub lon: f64,
    /// The named place nearest it (null: none near, or place names aren't installed).
    pub place: Option<Place>,
}

/// `places list --json`.
#[derive(Serialize, JsonSchema)]
pub struct ListOut {
    pub library: String,
    /// Shots in the library.
    pub shots: usize,
    /// The shots with a location.
    pub located: Vec<Located>,
    /// Place names are installed (else every `place` is null).
    pub names: bool,
}

/// Shots with a location (from the catalog) and the place nearest each.
pub fn list(library: Option<PathBuf>) -> Result<()> {
    let library = cli::find::library_or_default(library)?;
    let cat = siftshot::catalog::Catalog::refresh_in(&siftshot::catalog::default_dir(), &library)?;
    let g = places::gazetteer();
    let shots = cat.shots();
    let located: Vec<Located> = shots
        .iter()
        .filter_map(|(_, files)| {
            let r = files.iter().find(|r| r.gps.is_some())?;
            let [lat, lon] = r.gps?;
            Some(Located {
                file: files[0].rel.clone(),
                taken: r.taken.clone(),
                lat,
                lon,
                place: g.as_ref().and_then(|g| g.locate([lat, lon], places::TAG_KM)),
            })
        })
        .collect();
    let l = ListOut { library: library.display().to_string(), shots: shots.len(), names: g.is_some(), located };
    if out::json() {
        return out::emit("places list", &l);
    }
    say!("{} of {} shots have a location{}", l.located.len(), l.shots, if l.names { "" } else { " (install Place names to name them)" });
    for x in &l.located {
        let name = x.place.as_ref().map(Place::label).unwrap_or_default();
        say!("  {}  {:>9.5} {:>10.5}  {name}", x.file, x.lat, x.lon);
    }
    Ok(())
}

/// Photos and clips in `paths` (files, or folders walked).
fn media_in(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        if p.is_dir() {
            out.extend(
                walkdir::WalkDir::new(&p)
                    .into_iter()
                    .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.') && !siftshot::library::skip_dir(e))
                    .flatten()
                    .filter(|e| e.file_type().is_file())
                    .map(|e| e.into_path())
                    .filter(|p| matches!(siftshot::media::classify(p), Some(Kind::Raw | Kind::Jpeg | Kind::Rendered | Kind::Video))),
            );
        } else {
            out.push(p);
        }
    }
    // A RAW+JPEG shot is tagged once, on its RAW (where Lightroom keeps its sidecar).
    let raws: std::collections::HashSet<PathBuf> =
        out.iter().filter(|p| siftshot::media::classify(p) == Some(Kind::Raw)).map(|p| p.with_extension("")).collect();
    out.retain(|p| siftshot::media::classify(p) != Some(Kind::Jpeg) || !raws.contains(&p.with_extension("")));
    out.sort();
    out.dedup();
    out
}

/// `places tag --json`.
#[derive(Serialize, JsonSchema)]
pub struct TagOut {
    pub dry_run: bool,
    /// Photos tagged (or, on a dry run, that would be).
    pub tagged: usize,
    /// Photos that kept the place they had (set by you, Lightroom or another app).
    pub kept: usize,
    pub no_gps: usize,
    pub no_place_near: usize,
    pub photos: Vec<places::Tagging>,
}

pub fn tag(paths: Vec<PathBuf>, dry_run: bool) -> Result<()> {
    if paths.is_empty() {
        return Err(fail(Code::Usage, "name the photos or folders"));
    }
    if let Some(p) = paths.iter().find(|p| !p.exists()) {
        return Err(fail(Code::NotFound, format!("{} isn't there", p.display())));
    }
    let g = need_index()?;
    let photos = media_in(&paths);
    let done = places::tag_many(&photos, &g, dry_run)?;
    let count = |o: &[Outcome]| done.iter().filter(|t| o.contains(&t.outcome)).count();
    let r = TagOut {
        dry_run,
        tagged: count(&[Outcome::Tagged, Outcome::WouldTag]),
        kept: count(&[Outcome::HasPlace]),
        no_gps: count(&[Outcome::NoGps]),
        no_place_near: count(&[Outcome::NoPlaceNear]),
        photos: done,
    };
    if out::json() {
        return out::emit("places tag", &r);
    }
    for t in &r.photos {
        let what = match t.outcome {
            Outcome::Tagged => format!("tagged {}", t.place.as_ref().map(Place::label).unwrap_or_default()),
            Outcome::WouldTag => format!("would tag {}", t.place.as_ref().map(Place::label).unwrap_or_default()),
            Outcome::HasPlace => {
                format!("kept {} (set by {})", t.existing.as_deref().unwrap_or(""), t.existing_from.as_deref().unwrap_or("another app"))
            }
            Outcome::NoGps => "no location".into(),
            Outcome::NoPlaceNear => format!("no named place within {} km", places::TAG_KM),
        };
        say!("{}: {what}", t.path);
    }
    say!(
        "{} {}, {} kept their place, {} without a location, {} far from any place{}",
        r.tagged,
        if dry_run { "would be tagged" } else { "tagged" },
        r.kept,
        r.no_gps,
        r.no_place_near,
        if dry_run { " (dry run: nothing written)" } else { "" }
    );
    Ok(())
}
