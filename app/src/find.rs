//! Finding and organising the library (stream LIB): search by any phrase, find similar,
//! near-duplicates, smart collections, keywords/IPTC, and browsing an unplugged library.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! find_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            find::search_any,
            find::find_similar,
            find::near_duplicates,
            find::collections_list,
            find::collection_save,
            find::collection_remove,
            find::collection_shots,
            find::photo_info,
            find::edit_keywords,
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

/// Search the library by any phrase (SigLIP 2's text encoder); without it, by the tag the words name.
#[tauri::command]
#[specta::specta]
pub(crate) async fn search_any(query: String) -> Res<SearchResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let q = query.trim().to_string();
        if q.is_empty() {
            return Ok(SearchResult { tag: None, shots: vec![], by_text: false });
        }
        if ml::text_available() {
            let v = embed_phrase(&q).map_err(err)?;
            let store = ml::Store::open(&lib).map_err(err)?;
            let hits = ml::search_text(&store, &v, 600).map_err(err)?;
            let files: Vec<Vec<String>> = hits.into_iter().map(|h| vec![h.rel]).collect();
            return Ok(SearchResult { tag: None, shots: shots_for(&lib, &files), by_text: true });
        }
        search_tag_now(&lib, &q)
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

/// The shots matching a (saved or unsaved) query.
#[tauri::command]
#[specta::specta]
pub(crate) async fn collection_shots(query: collections::Query) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let cat = catalog::Catalog::refresh_in(&catalog::default_dir(), &lib).map_err(err)?;
        let marks = collections::Marks::load(&lib);
        let l2 = lib.clone();
        let text = move |t: &str| -> anyhow::Result<Vec<String>> {
            let store = ml::Store::open(&l2)?;
            if ml::text_available() {
                return Ok(ml::search_text(&store, &embed_phrase(t)?, 2000)?.into_iter().map(|h| h.rel).collect());
            }
            collections::text_files(&l2, t, 2000)
        };
        // PEOPLE plugs its identities in here (collections::People).
        let files = collections::evaluate(&cat, &marks, &query, &text, &collections::NoPeople).map_err(err)?;
        Ok(shots_for(&lib, &files))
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
        for p in paths {
            siftshot::library::edit_keywords(Path::new(&p), &add, &remove).map_err(err)?;
        }
        Ok(())
    })
    .await
    .map_err(err)?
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

/// Keep the photo library's catalog current (after indexing), so it can be browsed unplugged.
pub(crate) fn refresh_catalog() {
    if let Some(lib) = photo_library()
        && let Err(e) = catalog::Catalog::refresh_in(&catalog::default_dir(), &lib)
    {
        tracing::warn!("siftshot: library catalog not refreshed: {e:#}");
    }
}
