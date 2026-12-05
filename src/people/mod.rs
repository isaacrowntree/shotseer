//! People: faces recognised across a library and grouped into persons, as a filter ("Picks with
//! Maria") and a People view (ADR 0018). Off until switched on; everything stays on this
//! computer (`<library>/.shotseer/people.db`), photos are only read, and "Forget all faces"
//! deletes every face, vector, crop and name in one go ([`store::forget_all`]).
//!
//! Pipeline per photo: the face engine (`faces`: Apple Vision on macOS, YuNet elsewhere) finds
//! faces with five points → [`align`] cuts the 112×112 crop the identity models expect → the crop
//! is kept (JPEG) and [`model::Recognizer`] turns it into a unit identity vector (ArcFace or
//! SFace, on MLX or ONNX Runtime) → [`cluster`] groups vectors into persons, incrementally.
//! Switching models re-embeds the stored crops (no photo is decoded again) and re-groups, carrying
//! names over to the groups that still match.

pub mod align;
pub mod cluster;
#[cfg(target_os = "macos")]
mod mlx_net;
pub mod model;
#[cfg(any(target_os = "macos", test, fuzzing))]
pub(crate) mod onnxpb;
pub mod store;

pub use model::{Model, Recognizer};
pub use store::{PhotoFaces, Store, TravellingFace};

use anyhow::{Context, Result, bail};
use image::RgbImage;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Photos are looked at this big (long side, px): a face 2% of the frame still has ~20 px between the eyes.
pub const DECODE: u32 = 2048;
/// Faces with less than this between the eyes (px, in the decoded photo) are too small to recognise.
pub const MIN_EYE_PX: f32 = 16.0;
/// Faces turned further than this from facing the camera (|turn − 0.5|, see `faces::Face::turn`)
/// aren't recognised: a profile's identity vector is unreliable.
pub const MAX_TURN: f32 = 0.35;

/// `SHOTSEER_PEOPLE_MODEL=arcface|sface|off` forces one step of the model chain.
fn forced() -> Option<String> {
    std::env::var("SHOTSEER_PEOPLE_MODEL").ok().filter(|v| !v.is_empty())
}

/// The identity model the settings ask for, through the fallback chain: (recognizer, why it's not
/// the one asked for). None with the sentence to show when nothing runs.
pub fn load(people: &crate::config::PeopleSettings) -> std::result::Result<(Recognizer, Option<String>), String> {
    let c = model::chain(model::wanted(people), forced().as_deref(), Recognizer::load);
    match c.got {
        Some(r) => Ok((r, c.note)),
        None => Err(c.note.unwrap_or_else(|| model::INSTALL.into())),
    }
}

/// A face found in a photo, aligned and ready to embed.
pub struct Found {
    pub rect: [f32; 4],
    pub eye_px: f32,
    pub score: f32,
    pub crop: RgbImage,
}

/// The faces in a decoded photo worth recognising (big enough, confident, not in profile),
/// each cut out as the aligned crop. An engine that fails (Vision out of resources) is an error,
/// not "no faces": the photo is looked at again next run.
pub fn find(engine: &crate::faces::Engine, img: &RgbImage) -> Result<Vec<Found>> {
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    Ok(engine
        .identity_faces(img)?
        .into_iter()
        .filter_map(|f| {
            let p = f.pts5?;
            let eye_px = ((p[1][0] - p[0][0]).powi(2) + (p[1][1] - p[0][1]).powi(2)).sqrt();
            // How far the head is turned, from the engine's own eye and nose points (as culling judges it).
            let (ex, ey) = (f.eye_l[0] - f.eye_r[0], f.eye_l[1] - f.eye_r[1]);
            let turn = ((f.nose[0] - f.eye_r[0]) * ex + (f.nose[1] - f.eye_r[1]) * ey) / (ex * ex + ey * ey).max(1e-6);
            if eye_px < MIN_EYE_PX || (turn - 0.5).abs() > MAX_TURN {
                return None;
            }
            let crop = align::crop(img, &p)?;
            Some(Found { rect: [f.rect[0] / iw, f.rect[1] / ih, f.rect[2] / iw, f.rect[3] / ih], eye_px, score: f.score, crop })
        })
        .collect())
}

/// A crop as stored (JPEG, quality 95), and back: vectors are always made from the stored crop,
/// so re-embedding after a model change gives exactly what a fresh index would.
pub fn encode_crop(c: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(c);
    out
}

pub fn decode_crop(b: &[u8]) -> Option<RgbImage> {
    image::load_from_memory_with_format(b, image::ImageFormat::Jpeg).ok().map(|i| i.to_rgb8())
}

/// What an index run did.
#[derive(Debug, Clone, Default, Serialize, specta::Type)]
pub struct IndexReport {
    /// Photos looked at, and the faces found in them.
    pub photos: u32,
    pub faces: u32,
    /// Faces whose vector was made again (another model).
    pub reembedded: u32,
    /// Persons now (with at least one face).
    pub persons: u32,
    pub model: Option<Model>,
    pub backend: String,
    /// Why the model isn't the one asked for, if it isn't.
    pub note: Option<String>,
}

/// Find, recognise and group the faces of photos not looked at yet (all of them on the first
/// run); re-embed and re-group if the model changed. `progress(done, total)` per photo; it
/// returns false to stop early (People switched off, "Forget all faces").
pub fn index_library(
    library: &Path,
    people: &crate::config::PeopleSettings,
    limit: Option<usize>,
    progress: impl FnMut(usize, usize) -> bool,
) -> Result<IndexReport> {
    let (mut rec, note) = load(people).map_err(anyhow::Error::msg)?;
    let engine = || {
        crate::faces::Engine::load()
            .ok_or_else(|| anyhow::anyhow!(crate::faces::Engine::why_off().unwrap_or_else(|| "No face detector.".into())))
    };
    index_with(library, &mut rec, note, engine, limit, progress)
}

/// [`index_library`] with the recognizer and the face engine given (tests bring their own).
pub fn index_with(
    library: &Path,
    rec: &mut Recognizer,
    note: Option<String>,
    engine: impl FnOnce() -> Result<crate::faces::Engine>,
    limit: Option<usize>,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<IndexReport> {
    std::fs::create_dir_all(library.join(crate::library::STATE_DIR))?;
    let Some(_held) = crate::util::try_lock_file(&library.join(crate::library::STATE_DIR).join("people.lock"))? else {
        bail!("another shotseer is already finding people in this library");
    };
    // Photos moved outside Shotseer keep their faces and names before the prune.
    let _ = crate::photo_state::reattach::run(library, crate::photo_state::reattach::Mode::Apply);
    let store = Store::open(library)?;
    let _ = store.prune();
    let mut report = IndexReport { model: Some(rec.model), backend: rec.backend.clone(), note, ..Default::default() };
    // Another model (or alignment rules) than the stored vectors': make them again from the crops.
    let stale = store.stale(&rec.key)?;
    let switched = !stale.is_empty() && store.faces()?.iter().any(|f| f.person.is_some());
    report.reembedded = reembed(&store, rec, stale)? as u32;
    if switched {
        regroup(&store, rec.model.join())?;
    }
    let mut todo: Vec<PathBuf> = crate::ml::library_shots(library).into_iter().filter(|p| !store.done(p)).collect();
    if let Some(l) = limit {
        todo.truncate(l);
    }
    if !todo.is_empty() {
        let engine = engine()?;
        let detector = engine.id();
        use rayon::prelude::*;
        let mut done = 0;
        // A few photos at a time: a full-size decode of a 60 MP JPEG is ~180 MB before it's shrunk.
        let per = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
        for chunk in todo.chunks(per) {
            let found: Vec<(PathBuf, Result<Vec<Found>>)> = chunk
                .par_iter()
                .map(|p| {
                    // A decoder that panics on one odd file must not stop the run; an undecodable
                    // photo has no faces (looked at again once it changes).
                    let img = std::panic::catch_unwind(|| crate::preview::decode(p, DECODE)).ok().flatten();
                    (p.clone(), img.map(|i| find(&engine, &i)).unwrap_or_else(|| Ok(vec![])))
                })
                .collect();
            for (p, faces) in found {
                done += 1;
                let faces = match faces {
                    Ok(f) => f,
                    Err(e) => {
                        // Not recorded as done: tried again next run.
                        tracing::warn!("shotseer: people: {}: {e:#}", p.display());
                        if !progress(done, todo.len()) {
                            return Ok(report);
                        }
                        continue;
                    }
                };
                let jpegs: Vec<Vec<u8>> = faces.iter().map(|f| encode_crop(&f.crop)).collect();
                let crops: Vec<RgbImage> = jpegs.iter().filter_map(|j| decode_crop(j)).collect();
                if crops.len() != jpegs.len() {
                    bail!("couldn't re-read a face crop");
                }
                let vecs = rec.embed(&crops)?;
                let rows: Vec<store::NewFace> = faces
                    .iter()
                    .zip(jpegs)
                    .zip(vecs)
                    .map(|((f, crop), vec)| store::NewFace { rect: f.rect, eye_px: f.eye_px, score: f.score, crop, vec })
                    .collect();
                report.faces += rows.len() as u32;
                store.put_photo(&p, &detector, &rec.key, rows)?;
                report.photos += 1;
                if !progress(done, todo.len()) {
                    return Ok(report);
                }
            }
        }
    }
    group_new(&store, rec.model.join())?;
    // Stream G (P-X1): names already given in another app (MWG regions in the sidecars).
    match crate::xmp::regions::take_names(&store, &todo) {
        Ok(n) if n > 0 => tracing::info!("shotseer: people: {n} named from their sidecars' face regions"),
        Ok(_) => {}
        Err(e) => tracing::warn!("shotseer: people: names from sidecars: {e:#}"),
    }
    store.drop_empty()?;
    report.persons = store.counts()?.len() as u32;
    Ok(report)
}

/// Make vectors again from stored crops (a model change); returns how many.
fn reembed(store: &Store, rec: &mut Recognizer, stale: Vec<(i64, Vec<u8>)>) -> Result<usize> {
    let mut n = 0;
    for chunk in stale.chunks(64) {
        let crops: Vec<(i64, RgbImage)> = chunk.iter().filter_map(|(id, j)| Some((*id, decode_crop(j)?))).collect();
        let imgs: Vec<RgbImage> = crops.iter().map(|c| c.1.clone()).collect();
        let vecs = rec.embed(&imgs)?;
        let rows: Vec<(i64, Vec<f32>)> = crops.iter().map(|c| c.0).zip(vecs).collect();
        store.set_vecs(&rec.key, &rows)?;
        n += rows.len();
    }
    Ok(n)
}

fn items(store: &Store, keep: impl Fn(&store::FaceRow) -> bool) -> Result<(Vec<cluster::Item>, Vec<store::FaceRow>)> {
    let not = store.rejections()?;
    let faces: Vec<store::FaceRow> = store.faces()?.into_iter().filter(|f| f.vec.is_some()).collect();
    let items = faces
        .iter()
        .map(|f| cluster::Item {
            id: f.id,
            vec: f.vec.clone().unwrap_or_default(),
            person: f.person.filter(|_| keep(f)),
            quality: f.quality(),
            not: not.get(&f.id).cloned().unwrap_or_default(),
        })
        .collect();
    Ok((items, faces))
}

/// Group faces that have no person yet (new photos join existing persons or form new ones).
pub fn group_new(store: &Store, join: f32) -> Result<()> {
    let (items, faces) = items(store, |_| true)?;
    let mut err = None;
    let out = cluster::assign(&items, join, |_| {
        store.new_person().unwrap_or_else(|e| {
            err = Some(e);
            0
        })
    });
    if let Some(e) = err {
        return Err(e);
    }
    let changes: Vec<(i64, Option<i64>)> = faces.iter().zip(out).filter(|(f, p)| f.person != *p).map(|(f, p)| (f.id, p)).collect();
    store.set_persons(&changes)
}

/// Group every face again (after a model change): faces the user placed stay put; the rest are
/// grouped afresh, and each new group takes over the person (name, cover, hidden) most of its
/// faces were in before, so names carry over where the groups still match.
pub fn regroup(store: &Store, join: f32) -> Result<()> {
    let (items, faces) = items(store, |f| f.pinned)?;
    let before: HashMap<i64, i64> = faces.iter().filter_map(|f| Some((f.id, f.person?))).collect();
    let mut taken: std::collections::HashSet<i64> = items.iter().filter_map(|i| i.person).collect();
    let mut err = None;
    let out = cluster::assign(&items, join, |members| {
        let mut votes: HashMap<i64, usize> = HashMap::new();
        for &m in members {
            if let Some(p) = before.get(&items[m].id) {
                *votes.entry(*p).or_default() += 1;
            }
        }
        let best = votes.into_iter().filter(|(p, _)| !taken.contains(p)).max_by_key(|&(p, n)| (n, std::cmp::Reverse(p)));
        let r = match best {
            Some((p, n)) if 2 * n > members.len() => store.ensure_person(p).map(|_| p),
            _ => store.new_person(),
        };
        match r {
            Ok(p) => {
                taken.insert(p);
                p
            }
            Err(e) => {
                err = Some(e);
                0
            }
        }
    });
    if let Some(e) = err {
        return Err(e);
    }
    let changes: Vec<(i64, Option<i64>)> = faces.iter().zip(out).filter(|(f, p)| f.person != *p).map(|(f, p)| (f.id, p)).collect();
    store.set_persons(&changes)?;
    store.drop_empty()?;
    Ok(())
}

/// One person as the UI and the CLI show them.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct Person {
    pub id: i64,
    pub name: Option<String>,
    pub hidden: bool,
    /// Photos they're in.
    pub photos: u32,
    /// The face shown for them: the user's choice, else their best face.
    pub cover: Option<i64>,
}

/// Every person with at least one face, most photographed first (named before unnamed at equal counts).
pub fn persons(store: &Store) -> Result<Vec<Person>> {
    let counts = store.counts()?;
    let faces = store.faces()?;
    let mut best: HashMap<i64, (f32, i64)> = HashMap::new();
    for f in &faces {
        if let Some(p) = f.person {
            let e = best.entry(p).or_insert((f32::MIN, f.id));
            if f.quality() > e.0 {
                *e = (f.quality(), f.id);
            }
        }
    }
    let mut out: Vec<Person> = store
        .persons()?
        .into_iter()
        .filter_map(|p| {
            let n = *counts.get(&p.id)?;
            Some(Person { id: p.id, cover: p.cover.or(best.get(&p.id).map(|b| b.1)), name: p.name, hidden: p.hidden, photos: n as u32 })
        })
        .collect();
    out.sort_by(|a, b| b.photos.cmp(&a.photos).then(b.name.is_some().cmp(&a.name.is_some())).then(a.id.cmp(&b.id)));
    Ok(out)
}

/// A person by name (case-insensitive) or number, for the CLI.
pub fn find_person(store: &Store, who: &str) -> Result<i64> {
    if let Ok(id) = who.trim_start_matches('#').parse::<i64>()
        && store.person(id)?.is_some()
    {
        return Ok(id);
    }
    let all = store.persons()?;
    let hits: Vec<_> = all.iter().filter(|p| p.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(who.trim()))).collect();
    match hits[..] {
        [p] => Ok(p.id),
        [] => bail!("no person called {who:?} (shotseer people list shows them)"),
        _ => bail!("{} people are called {who:?}: use their number", hits.len()),
    }
}

/// Photos (absolute paths) with every one of `persons` in them.
pub fn photos_with(library: &Path, persons: &[i64]) -> Result<Vec<PathBuf>> {
    let store = Store::open(library)?;
    let mut sets = persons.iter().map(|&p| store.photos_of(p));
    let Some(first) = sets.next() else { return Ok(vec![]) };
    let mut keep: std::collections::BTreeSet<String> = first?.into_iter().collect();
    for s in sets {
        let s: std::collections::HashSet<String> = s?.into_iter().collect();
        keep.retain(|r| s.contains(r));
    }
    Ok(keep.into_iter().map(|r| store::abs(library, &r)).collect())
}

/// Names of the persons in a photo (for XMP keywords): visible, named persons only.
pub fn names_in(store: &Store, photo: &Path) -> Result<Vec<String>> {
    let rel = store.rel(photo);
    let mut st = store.conn.prepare(
        "SELECT DISTINCT p.name FROM faces f JOIN persons p ON p.id = f.person WHERE f.rel = ?1 AND p.name IS NOT NULL AND p.hidden = 0 ORDER BY p.name",
    )?;
    st.query_map([rel], |r| r.get(0))?.collect::<rusqlite::Result<_>>().context("reading names")
}

/// The named, visible faces in a photo, with their boxes (fractions of the upright picture): for
/// the cull's coverage list and best face per person (stream E).
pub fn named_faces_in(store: &Store, photo: &Path) -> Result<Vec<([f32; 4], String)>> {
    let rel = store.rel(photo);
    let mut st = store.conn.prepare(
        "SELECT f.x, f.y, f.w, f.h, p.name FROM faces f JOIN persons p ON p.id = f.person WHERE f.rel = ?1 AND p.name IS NOT NULL AND p.hidden = 0 ORDER BY f.x",
    )?;
    st.query_map([rel], |r| Ok(([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?], r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()
        .context("reading faces")
}

#[cfg(test)]
mod tests;
