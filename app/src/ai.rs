//! Local AI in the app: status, tags, search, and indexing new shots in the background.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! ai_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            ai::ai_status,
            ai::shot_tags,
            ai::search_tag,
        ] $($rest)*)
    };
}
pub(crate) use ai_commands;

// ---------- local AI: tags, search, taste ----------

pub(crate) fn photo_library() -> Option<PathBuf> {
    Settings::load().photos.dest.filter(|d| d.is_dir())
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn ai_status() -> Res<AiStatus> {
    tauri::async_runtime::spawn_blocking(ai_status_now).await.map_err(err)
}

fn ai_status_now() -> AiStatus {
    let lib = photo_library();
    AiStatus {
        available: shotseer::ml::available(),
        indexed: lib.as_ref().and_then(|l| shotseer::ml::Store::open(l).ok()).map(|s| s.count()).unwrap_or(0),
        models_dir: shotseer::ml::models_dir().display().to_string(),
        taste: lib.as_ref().and_then(|l| shotseer::ml::Taste::load(l)).map(|t| (t.trained_on, t.picks)),
    }
}

pub(crate) static TAGGER: std::sync::OnceLock<Option<shotseer::ml::Tagger>> = std::sync::OnceLock::new();
pub(crate) fn tagger() -> Option<&'static shotseer::ml::Tagger> {
    TAGGER.get_or_init(|| shotseer::ml::Tagger::load().ok()).as_ref()
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn shot_tags(path: String) -> Vec<shotseer::ml::TagScore> {
    tauri::async_runtime::spawn_blocking(move || shot_tags_now(path)).await.unwrap_or_default()
}

fn shot_tags_now(path: String) -> Vec<shotseer::ml::TagScore> {
    let p = PathBuf::from(&path);
    let Some(root) = shotseer::library::root_of(&p) else { return vec![] };
    let (Ok(store), Some(t)) = (shotseer::ml::Store::open(&root), tagger()) else { return vec![] };
    store.get(&p).map(|e| t.describe(&e)).unwrap_or_default()
}

/// Find shots by tag across the whole library ("surfing", "sunset", "salsa").
#[tauri::command]
#[specta::specta]
pub(crate) async fn search_tag(query: String) -> Res<SearchResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        search_tag_now(&lib, &query)
    })
    .await
    .map_err(err)?
}

/// The tag search (also the phrase search's fallback without a text encoder).
pub(crate) fn search_tag_now(lib: &Path, query: &str) -> Res<SearchResult> {
    let t = tagger().ok_or("Local AI isn't installed")?;
    let q = query.trim().to_lowercase();
    // Search the tags that are shown; "salsa" finds the merged "partner dancing".
    let Some(name) = shotseer::ml::shown_name_for(t, &q) else {
        return Ok(SearchResult { tag: None, shots: vec![], by_text: false });
    };
    let store = shotseer::ml::Store::open(lib).map_err(err)?;
    // Streamed through the vector index with a top-k heap: no per-query load of every vector.
    let hits: Vec<(f32, PathBuf)> =
        shotseer::ml::search_tag(&store, t, &name, 600).map_err(err)?.into_iter().map(|(p, rel)| (p, lib.join(rel))).collect();
    let items: Vec<Item> = hits.iter().filter_map(|(_, p)| Item::from_path(p)).collect();
    let mut shots: Vec<Shot> = items.iter().map(|i| make_shot(&i.group, &[i])).collect();
    // Keep relevance order.
    let order: HashMap<String, usize> = hits.iter().enumerate().map(|(k, (_, p))| (p.display().to_string(), k)).collect();
    shots.sort_by_key(|s| order.get(&s.thumb).copied().unwrap_or(usize::MAX));
    shotseer::browse::fill_marks(&mut shots); // your marks, for the loupe (R18)
    Ok(SearchResult { tag: Some(name), shots, by_text: false })
}

/// Index new shots in the background (after imports, and at startup).
pub(crate) static INDEXING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set when new shots arrive while an index run is already going, so it runs once more after.
pub(crate) static INDEX_AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn spawn_indexer(app: AppHandle) {
    if INDEXING.swap(true, Ordering::SeqCst) {
        INDEX_AGAIN.store(true, Ordering::SeqCst);
        crate::people::spawn_people(app.clone());
        return;
    }
    std::thread::spawn(move || {
        loop {
            INDEX_AGAIN.store(false, Ordering::SeqCst);
            let Some(lib) = photo_library() else { break };
            // Photos moved outside Shotseer get their state back before anything prunes it (MOVE).
            reattach(&app, &lib);
            crate::people::spawn_people(app.clone()); // stream PEOPLE: faces of new shots too (when switched on)
            crate::find::read_text_in_photos(); // stream G (G-X4): text in pictures, where there's a reader
            let ai = shotseer::ml::available();
            if !ai && !test_clip_frames() {
                break;
            }
            if ai {
                let _ = shotseer::ml::index_library(&lib, None, |d, total| {
                    let _ = AiProgressEvent(d, total).emit(&app);
                });
                let _ = AiProgressEvent(0usize, 0usize).emit(&app);
            }
            index_clips(&app, &lib); // stream G2 (G-X5): clips by what's in them, after the photos
            // stream LIB: the catalog behind smart collections and offline browsing.
            crate::find::refresh_catalog();
            if !INDEX_AGAIN.load(Ordering::SeqCst) {
                break;
            }
        }
        INDEXING.store(false, Ordering::SeqCst);
    });
}

/// UI test hook (only under `SHOTSEER_TEST_INSTANCE`): `SHOTSEER_TEST_CLIP_FRAMES=1` indexes clips
/// with a stand-in for the AI that sees only colour (`ml::ColourFrames`: red frames read as the tag
/// "sunset"), so clip search runs end to end where no model is installed.
fn test_clip_frames() -> bool {
    std::env::var_os("SHOTSEER_TEST_INSTANCE").is_some() && std::env::var("SHOTSEER_TEST_CLIP_FRAMES").as_deref() == Ok("1")
}

/// Stream G2 (G-X5): index the clips of the photo library and of the video library (when it's a
/// library of its own), one clip at a time with ffmpeg at a low priority (`ml::clips`). Resumes at
/// the next run where it stopped; tells open searches when clips became findable.
fn index_clips(app: &AppHandle, photos: &Path) {
    let videos = Settings::load().videos.dest.filter(|v| v.as_path() != photos && v.join(shotseer::library::STATE_DIR).is_dir());
    for lib in std::iter::once(photos.to_path_buf()).chain(videos) {
        let load = || -> anyhow::Result<Box<dyn shotseer::ml::FrameEmbedder>> {
            if test_clip_frames() {
                Ok(Box::new(shotseer::ml::ColourFrames::new()?))
            } else {
                Ok(Box::new(shotseer::ml::Embedder::load()?))
            }
        };
        match shotseer::ml::index_clips(&lib, None, load, &|| false, |_, _| {}) {
            Ok(0) => {}
            Ok(n) => {
                tracing::info!("shotseer: indexed {n} clips by what's in them");
                let _ = ClipsIndexedEvent(n).emit(app);
            }
            Err(e) => tracing::warn!("shotseer: clips not indexed: {e:#}"),
        }
    }
}

/// Re-attach photos moved or renamed outside Shotseer; a quiet note when any were.
pub(crate) fn reattach(app: &AppHandle, lib: &Path) {
    match shotseer::photo_state::reattach::run(lib, shotseer::photo_state::reattach::Mode::Apply) {
        Ok(r) => {
            for e in &r.errors {
                tracing::warn!("shotseer: re-attaching: {e}");
            }
            if let Some(n) = r.note() {
                let _ = ReattachedEvent(n).emit(app);
            }
        }
        Err(e) => tracing::warn!("shotseer: re-attaching: {e:#}"),
    }
}

/// The photo library's import ledger changed (e.g. an import from the command line): index it.
pub(crate) fn ledger_stamp() -> Option<std::time::SystemTime> {
    let lib = photo_library()?;
    std::fs::metadata(lib.join(shotseer::library::STATE_DIR).join("imported.tsv")).ok()?.modified().ok()
}
