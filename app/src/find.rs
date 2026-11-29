//! Finding and organising the library (stream LIB): search by any phrase, find similar,
//! near-duplicates, smart collections, keywords/IPTC, and browsing an unplugged library.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! find_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            find::search,
            find::find_similar,
            find::near_duplicates,
            find::duplicates,
            find::aesthetic_hint,
            find::collections_list,
            find::collection_save,
            find::collection_remove,
            find::collection_shots,
            find::photo_info,
            find::edit_keywords,
            find::keyword_sheet,
            find::set_keyword_suggestions,
            find::set_iptc,
            find::offline_libraries,
            find::offline_day,
        ] $($rest)*)
    };
}
pub(crate) use find_commands;
use siftshot::{catalog, collections, ml};

type Job = (String, std::sync::mpsc::Sender<anyhow::Result<Vec<f32>>>);

/// The text encoder lives on its own thread (MLX arrays stay on the thread that made them),
/// kept while searches come in and released a minute after the last one (T18).
static TEXT: Mutex<Option<std::sync::mpsc::Sender<Job>>> = Mutex::new(None);
const TEXT_IDLE: Duration = Duration::from_secs(60);

fn embed_phrase(q: &str) -> anyhow::Result<Vec<f32>> {
    for _ in 0..2 {
        let tx = {
            let mut g = TEXT.lock().unwrap_or_else(|p| p.into_inner());
            g.get_or_insert_with(|| {
                let (tx, rx) = std::sync::mpsc::channel::<Job>();
                std::thread::spawn(move || {
                    let mut enc: Option<anyhow::Result<ml::TextEncoder>> = None;
                    loop {
                        match rx.recv_timeout(TEXT_IDLE) {
                            Ok((q, reply)) => {
                                let e = enc.get_or_insert_with(ml::TextEncoder::load);
                                let r = match e {
                                    Ok(e) => e.embed(&[q.as_str()]).map(|mut v| v.remove(0)),
                                    Err(err) => Err(anyhow::anyhow!("{err:#}")),
                                };
                                let _ = reply.send(r);
                            }
                            Err(_) => {
                                // Idle (or the app is closing): let go of the model.
                                let mut g = TEXT.lock().unwrap_or_else(|p| p.into_inner());
                                // A job that arrived meanwhile is answered before leaving.
                                if let Ok((q, reply)) = rx.try_recv() {
                                    drop(g);
                                    let e = enc.get_or_insert_with(ml::TextEncoder::load);
                                    let r = match e {
                                        Ok(e) => e.embed(&[q.as_str()]).map(|mut v| v.remove(0)),
                                        Err(err) => Err(anyhow::anyhow!("{err:#}")),
                                    };
                                    let _ = reply.send(r);
                                    continue;
                                }
                                *g = None;
                                return;
                            }
                        }
                    }
                });
                tx
            })
            .clone()
        };
        let (rtx, rrx) = std::sync::mpsc::channel();
        if tx.send((q.to_string(), rtx)).is_ok()
            && let Ok(r) = rrx.recv()
        {
            return r;
        }
    }
    anyhow::bail!("the text encoder stopped")
}

/// Shots for library files (relative paths), in the given order; files that are gone are left out.
fn shots_for(lib: &Path, files: &[Vec<String>]) -> Vec<Shot> {
    let mut shots: Vec<Shot> = files
        .iter()
        .filter_map(|f| {
            let items: Vec<Item> = f.iter().filter_map(|r| Item::from_path(&lib.join(r))).collect();
            let first = items.first()?;
            let refs: Vec<&Item> = items.iter().collect();
            Some(make_shot(&first.group, &refs))
        })
        .collect();
    siftshot::browse::fill_marks(&mut shots); // your marks travel with every result (D2, R18)
    shots
}

/// The AI's phrase search for queries: SigLIP 2's text encoder, else the shown tag the words name
/// (its probability as the score), else nothing (the rest of the search still works, J4-02). Over
/// the library's photos and its clips (G-X5: a clip by its best moment).
fn phrase_hits(lib: &Path, t: &str) -> anyhow::Result<Vec<collections::PhraseHit>> {
    if ml::text_available() {
        return collections::phrase_hits_for(lib, &embed_phrase(t)?, 2000);
    }
    let Some(tg) = crate::ai::tagger() else { return Ok(vec![]) };
    collections::tag_hits_for(lib, tg, t, 600)
}

/// One result: the shot, how it matched and where its words were found.
#[derive(Serialize, specta::Type)]
pub(crate) struct FoundShot {
    shot: Shot,
    band: collections::Band,
    why: Vec<collections::Why>,
    /// A clip found by what's in it: the moment (seconds) it opens at (G-X5).
    at: Option<f64>,
}

/// What the search box found (J4-01, J4-06, J4-10, G-X1).
#[derive(Serialize, specta::Type)]
pub(crate) struct Searched {
    /// The query as read: save it as a smart collection as it is.
    query: collections::Query,
    /// How each part was read, shown as chips.
    understood: Vec<siftshot::find::Understood>,
    results: Vec<FoundShot>,
    /// Photos in the library, and how many the AI has analysed (a partial index is said, J4-10).
    photos: usize,
    analysed: usize,
    /// Clips indexed by what's in them (G-X5), photo and video libraries.
    clips: usize,
    /// What reads text in photos here ("Apple Vision", "Windows OCR"); None: nothing on this computer.
    text_reader: Option<String>,
    /// "phrase" (SigLIP text encoder), "tags" (tag vocabulary only) or "off" (no AI installed).
    ai: String,
}

fn found_shots(lib: &Path, found: Vec<collections::Found>) -> Vec<FoundShot> {
    let mut out: Vec<FoundShot> = found
        .into_iter()
        .filter_map(|f| {
            let root = f.library.as_deref().unwrap_or(lib);
            let items: Vec<Item> = f.files.iter().filter_map(|r| Item::from_path(&root.join(r))).collect();
            let first = items.first()?;
            let refs: Vec<&Item> = items.iter().collect();
            Some(FoundShot { shot: make_shot(&first.group, &refs), band: f.band, why: f.why, at: f.at })
        })
        .collect();
    let mut shots: Vec<Shot> = out.iter().map(|f| f.shot.clone()).collect();
    siftshot::browse::fill_marks(&mut shots); // your marks travel with every result (D2, R18)
    for (f, s) in out.iter_mut().zip(shots) {
        f.shot = s;
    }
    out
}

/// The search box: "sharp picks of Anna at the beach, 85mm, 2025" read into filters and words;
/// what you wrote (names, keywords, captions, places, text in pictures) first, then what the
/// pictures look like. Works without the AI, from the catalog.
#[tauri::command]
#[specta::specta]
pub(crate) async fn search(query: String) -> Res<Searched> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &lib).map_err(err)?;
        let l2 = lib.clone();
        let text = move |t: &str| phrase_hits(&l2, t);
        let mut a = siftshot::find::search(&lib, &cat, &query, chrono::Local::now().date_naive(), &text).map_err(err)?;
        // G-X5: the video library's clips too, when it's a library of its own.
        if let Some(v) = Settings::load().videos.dest.filter(|v| *v != lib && v.join(siftshot::library::STATE_DIR).is_dir())
            && let Ok(vcat) = catalog::Catalog::refresh_in(&catalog::default_dir(), &v)
        {
            let vl = v.clone();
            let vtext = move |t: &str| phrase_hits(&vl, t);
            siftshot::find::also_in(&mut a, &v, &vcat, &vtext).map_err(err)?;
        }
        let ai = if ml::text_available() {
            "phrase"
        } else if crate::ai::tagger().is_some() && ml::available() {
            "tags"
        } else {
            "off"
        };
        Ok(Searched {
            query: a.parsed.query,
            understood: a.parsed.understood,
            results: found_shots(&lib, a.found),
            photos: a.shots,
            analysed: a.analysed,
            clips: a.clips,
            text_reader: siftshot::ocr::reader_name().map(String::from),
            ai: ai.into(),
        })
    })
    .await
    .map_err(err)?
}

/// Shots that look like this one, most alike first.
#[tauri::command]
#[specta::specta]
pub(crate) async fn find_similar(path: String) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let root = siftshot::library::root_of(&p).ok_or("not in a library")?;
        let rel = p.strip_prefix(&root).map_err(err)?.to_string_lossy().replace('\\', "/");
        let store = ml::Store::open(&root).map_err(err)?;
        let hits = ml::similar(&store, &rel, 200).map_err(err)?;
        let files: Vec<Vec<String>> = hits.into_iter().map(|h| vec![h.rel]).collect();
        Ok(shots_for(&root, &files))
    })
    .await
    .map_err(err)?
}

/// Near-duplicates across the library, each group with the shot to keep.
#[tauri::command]
#[specta::specta]
pub(crate) async fn near_duplicates() -> Res<Vec<ml::DupGroup>> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &lib).map_err(err)?;
        ml::library_near_duplicates(&lib, &cat, ml::DupOptions::default()).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Stream G (G-X6): how the photo looks as a picture (Apple's aesthetics, macOS 15+), apart from
/// the technical checks; None where the cull has no such score (other systems, not analysed yet).
#[tauri::command]
#[specta::specta]
pub(crate) async fn aesthetic_hint(app: AppHandle, path: String) -> Option<siftshot::find::AestheticHint> {
    tauri::async_runtime::spawn_blocking(move || {
        let key = siftshot::cull::key_of(Path::new(&path));
        let state = app.state::<crate::AppState>();
        let mut guard = state.cull_cache.lock().unwrap_or_else(|p| p.into_inner());
        let cache = guard.get_or_insert_with(siftshot::cull::Cache::load);
        let s = cache.lookup(&[key]).pop().flatten()?;
        siftshot::find::aesthetic_hint(s.scene.as_ref())
    })
    .await
    .ok()
    .flatten()
}

/// Look-alikes in the library, as shots (marks shown and changed), with the one to keep.
#[derive(Serialize, specta::Type)]
pub(crate) struct NearGroup {
    shots: Vec<Shot>,
    best: usize,
    similarity: f32,
}

/// The same photo in several places (G-X3).
#[derive(Serialize, specta::Type)]
pub(crate) struct Duplicates {
    /// Where Siftshot looked: the library, other libraries plugged in, the cards in.
    places: Vec<String>,
    exact: Vec<siftshot::duplicates::ExactGroup>,
    near: Vec<NearGroup>,
    /// Look-alikes need the AI's index.
    near_available: bool,
}

/// Exact copies across the library, other plugged-in libraries and `places` (cards); look-alikes in
/// the library when the AI has indexed it. Nothing is changed.
#[tauri::command]
#[specta::specta]
pub(crate) async fn duplicates(places: Vec<String>) -> Res<Duplicates> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let extra: Vec<PathBuf> = places.into_iter().map(PathBuf::from).collect();
        let places = siftshot::duplicates::default_places(&lib, &extra);
        let exact = siftshot::duplicates::exact(&places, &|| false).map_err(err)?;
        let near_available = ml::available();
        let near = if near_available {
            let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &lib).map_err(err)?;
            ml::library_near_duplicates(&lib, &cat, ml::DupOptions::default())
                .map_err(err)?
                .into_iter()
                .filter_map(|g| {
                    let files: Vec<Vec<String>> = g.members.iter().map(|m| vec![m.clone()]).collect();
                    let shots = shots_for(&lib, &files);
                    (shots.len() == g.members.len()).then_some(NearGroup { shots, best: g.best, similarity: g.similarity })
                })
                .collect()
        } else {
            vec![]
        };
        Ok(Duplicates { places: places.iter().map(|p| p.display().to_string()).collect(), exact, near, near_available })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) fn collections_list() -> Vec<collections::Collection> {
    photo_library().map(|l| collections::load(&l)).unwrap_or_default()
}

#[tauri::command]
#[specta::specta]
pub(crate) fn collection_save(collection: collections::Collection) -> Res<collections::Collection> {
    collections::put(&photo_library().ok_or("Set a photo library first")?, collection).map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn collection_remove(id: String) -> Res<bool> {
    collections::remove(&photo_library().ok_or("Set a photo library first")?, &id).map_err(err)
}

/// The shots matching a (saved or unsaved) query, with how each matched.
#[tauri::command]
#[specta::specta]
pub(crate) async fn collection_shots(query: collections::Query) -> Res<Vec<FoundShot>> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &lib).map_err(err)?;
        let l2 = lib.clone();
        let text = move |t: &str| phrase_hits(&l2, t);
        let people = siftshot::find::Directory::load(&lib);
        let found = siftshot::find::run(&lib, &cat, &query, &text, &people).map_err(err)?;
        Ok(found_shots(&lib, found))
    })
    .await
    .map_err(err)?
}

/// A photo's keywords and IPTC fields.
#[derive(Serialize, specta::Type)]
pub(crate) struct PhotoInfo {
    keywords: Vec<String>,
    iptc: siftshot::library::Iptc,
}

#[tauri::command]
#[specta::specta]
pub(crate) fn photo_info(path: String) -> Res<PhotoInfo> {
    let p = PathBuf::from(&path);
    let root = siftshot::library::root_of(&p).ok_or("not in a library")?;
    let rel = p.strip_prefix(&root).map_err(err)?.to_string_lossy().replace('\\', "/");
    Ok(PhotoInfo {
        keywords: siftshot::library::load_keywords(&root).remove(&rel).unwrap_or_default(),
        iptc: siftshot::library::load_iptc(&root).remove(&rel).unwrap_or_default(),
    })
}

/// Add and remove keywords on photos (written to their Lightroom sidecars when that's on).
#[tauri::command]
#[specta::specta]
pub(crate) async fn edit_keywords(paths: Vec<String>, add: Vec<String>, remove: Vec<String>) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        // Lightroom users type `Places > Sydney`: the same keyword as `Places|Sydney`.
        let norm = |v: &[String]| v.iter().map(|k| collections::keyword_path(k)).filter(|k| !k.is_empty()).collect::<Vec<_>>();
        let (add, remove) = (norm(&add), norm(&remove));
        for p in paths {
            siftshot::library::edit_keywords(Path::new(&p), &add, &remove).map_err(err)?;
        }
        Ok(())
    })
    .await
    .map_err(err)?
}

/// The keyword sheet for some photos (J10-15, G-X2): what they have, and a few suggestions.
#[derive(Serialize, specta::Type)]
pub(crate) struct KeywordSheet {
    have: Vec<siftshot::keywords::KeywordUse>,
    suggested: Vec<siftshot::keywords::KeywordUse>,
    /// Every keyword in the library, for completing what's typed.
    library: Vec<siftshot::keywords::KeywordUse>,
    /// Suggestions are on in this library (and the AI has analysed the photos).
    suggest_on: bool,
    ai: bool,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn keyword_sheet(paths: Vec<String>) -> Res<KeywordSheet> {
    tauri::async_runtime::spawn_blocking(move || {
        let p0 = PathBuf::from(paths.first().ok_or("No photos")?);
        let root = siftshot::library::root_of(&p0).ok_or("not in a library")?;
        let rel = |p: &str| Path::new(p).strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).ok();
        let rels: Vec<String> = paths.iter().filter_map(|p| rel(p)).collect();
        let all = siftshot::library::load_keywords(&root);
        let have = siftshot::keywords::of(&all, &rels);
        let every: Vec<String> = all.keys().cloned().collect();
        let library = siftshot::keywords::of(&all, &every);
        let suggest_on = siftshot::keywords::library_settings(&root).suggest_keywords;
        let ai = crate::ai::tagger().is_some();
        let suggested = match (suggest_on, crate::ai::tagger(), ml::Store::open(&root)) {
            (true, Some(t), Ok(store)) => {
                let described: Vec<Vec<ml::TagScore>> =
                    paths.iter().filter_map(|p| store.get(Path::new(p))).map(|e| t.describe(&e)).collect();
                siftshot::keywords::suggest(&described, &have)
            }
            _ => vec![],
        };
        Ok(KeywordSheet { have, suggested, library, suggest_on, ai })
    })
    .await
    .map_err(err)?
}

/// Keyword suggestions on or off for the photo library (kept with the library).
#[tauri::command]
#[specta::specta]
pub(crate) fn set_keyword_suggestions(on: bool) -> Res<()> {
    let lib = photo_library().ok_or("Set a photo library first")?;
    siftshot::keywords::set_library_settings(&lib, &siftshot::keywords::LibrarySettings { suggest_keywords: on }).map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn set_iptc(path: String, iptc: siftshot::library::Iptc) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || siftshot::library::set_iptc(Path::new(&path), &iptc).map_err(err)).await.map_err(err)?
}

/// A library that isn't plugged in, browsable from its catalog.
#[derive(Serialize, specta::Type)]
pub(crate) struct OfflineLibrary {
    id: String,
    root: String,
    /// When it was last seen (RFC 3339).
    seen: String,
    days: Vec<catalog::OfflineDay>,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn offline_libraries() -> Vec<OfflineLibrary> {
    tauri::async_runtime::spawn_blocking(|| {
        catalog::offline_libraries_in(&catalog::default_dir())
            .into_iter()
            .map(|c| OfflineLibrary { days: catalog::offline_days(&c), id: c.id, root: c.root.display().to_string(), seen: c.seen })
            .collect()
    })
    .await
    .unwrap_or_default()
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn offline_day(id: String, day: String) -> Vec<catalog::OfflineShot> {
    tauri::async_runtime::spawn_blocking(move || catalog::offline_shots(&catalog::Catalog::load_in(&catalog::default_dir(), &id), &day))
        .await
        .unwrap_or_default()
}

/// Stream G (G-X4): read the text in photos not read yet (race bibs, signs), so search finds them.
/// Only where this computer has a reader (Apple Vision on macOS); elsewhere nothing happens.
pub(crate) fn read_text_in_photos() {
    let (Some(lib), Some(reader)) = (photo_library(), siftshot::ocr::reader()) else { return };
    let cat = match catalog::Catalog::refresh_in(&catalog::default_dir(), &lib) {
        Ok(c) => c,
        Err(e) => return tracing::warn!("siftshot: text in photos not read: {e:#}"),
    };
    let rels: Vec<String> =
        cat.shots().into_iter().filter_map(|(_, f)| f.iter().find(|r| r.kind != "video").map(|r| r.rel.clone())).collect();
    match siftshot::ocr::index(&lib, &rels, reader.as_ref(), &|| false) {
        Ok(n) if n > 0 => tracing::info!("siftshot: read the text in {n} photos"),
        Ok(_) => {}
        Err(e) => tracing::warn!("siftshot: text in photos not read: {e:#}"),
    }
}

/// Keep the photo library's catalog current (after indexing), so it can be browsed unplugged.
pub(crate) fn refresh_catalog() {
    if let Some(lib) = photo_library()
        && let Err(e) = catalog::Catalog::refresh_in(&catalog::default_dir(), &lib)
    {
        tracing::warn!("siftshot: library catalog not refreshed: {e:#}");
    }
}
