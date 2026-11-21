//! Local AI in the app: status, tags, search, and indexing new shots in the background.

use crate::prelude::*;

// ---------- local AI: tags, search, taste ----------

#[derive(Serialize)]
pub(crate) struct AiStatus {
    pub(crate) available: bool,
    pub(crate) indexed: usize,
    pub(crate) models_dir: String,
    pub(crate) taste: Option<(usize, usize)>,
}

pub(crate) fn photo_library() -> Option<PathBuf> {
    Settings::load().photos.dest.filter(|d| d.is_dir())
}

#[tauri::command]
pub(crate) fn ai_status() -> AiStatus {
    let lib = photo_library();
    AiStatus {
        available: siftshot::ml::available(),
        indexed: lib.as_ref().and_then(|l| siftshot::ml::Store::open(l).ok()).map(|s| s.count()).unwrap_or(0),
        models_dir: siftshot::ml::models_dir().display().to_string(),
        taste: lib.as_ref().and_then(|l| siftshot::ml::Taste::load(l)).map(|t| (t.trained_on, t.picks)),
    }
}

pub(crate) static TAGGER: std::sync::OnceLock<Option<siftshot::ml::Tagger>> = std::sync::OnceLock::new();
pub(crate) fn tagger() -> Option<&'static siftshot::ml::Tagger> {
    TAGGER.get_or_init(|| siftshot::ml::Tagger::load().ok()).as_ref()
}

#[tauri::command]
pub(crate) fn shot_tags(path: String) -> Vec<siftshot::ml::TagScore> {
    let p = PathBuf::from(&path);
    let Some(root) = siftshot::library::root_of(&p) else { return vec![] };
    let (Ok(store), Some(t)) = (siftshot::ml::Store::open(&root), tagger()) else { return vec![] };
    store.get(&p).map(|e| t.describe(&e)).unwrap_or_default()
}

#[derive(Serialize)]
pub(crate) struct SearchResult {
    pub(crate) tag: Option<String>,
    pub(crate) shots: Vec<Shot>,
}

/// Find shots by tag across the whole library ("surfing", "sunset", "salsa").
#[tauri::command]
pub(crate) async fn search_tag(query: String) -> Res<SearchResult> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = photo_library().ok_or("Set a photo library first")?;
        let t = tagger().ok_or("Local AI isn't installed")?;
        let q = query.trim().to_lowercase();
        // Search the tags that are shown; "salsa" finds the merged "partner dancing".
        let Some(name) = siftshot::ml::shown_name_for(t, &q) else {
            return Ok(SearchResult { tag: None, shots: vec![] });
        };
        let store = siftshot::ml::Store::open(&lib).map_err(err)?;
        let mut hits: Vec<(f32, PathBuf)> = store
            .all()
            .into_iter()
            .filter_map(|(rel, v)| {
                let p = t.describe(&v).into_iter().find(|s| s.tag == name)?.p;
                Some((p, lib.join(rel)))
            })
            .collect();
        hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
        hits.truncate(600);
        let items: Vec<Item> = hits.iter().filter_map(|(_, p)| Item::from_path(p)).collect();
        let mut shots: Vec<Shot> = items.iter().map(|i| make_shot(&i.group, &[i])).collect();
        // Keep relevance order.
        let order: HashMap<String, usize> = hits.iter().enumerate().map(|(k, (_, p))| (p.display().to_string(), k)).collect();
        shots.sort_by_key(|s| order.get(&s.thumb).copied().unwrap_or(usize::MAX));
        Ok(SearchResult { tag: Some(name), shots })
    })
    .await
    .map_err(err)?
}

/// Index new shots in the background (after imports, and at startup).
pub(crate) static INDEXING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set when new shots arrive while an index run is already going, so it runs once more after.
pub(crate) static INDEX_AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn spawn_indexer(app: AppHandle) {
    if INDEXING.swap(true, Ordering::SeqCst) {
        INDEX_AGAIN.store(true, Ordering::SeqCst);
        return;
    }
    std::thread::spawn(move || {
        loop {
            INDEX_AGAIN.store(false, Ordering::SeqCst);
            let Some(lib) = photo_library() else { break };
            if !siftshot::ml::available() {
                break;
            }
            let _ = siftshot::ml::index_library(&lib, None, |d, total| {
                let _ = app.emit("ai-progress", (d, total));
            });
            let _ = app.emit("ai-progress", (0usize, 0usize));
            if !INDEX_AGAIN.load(Ordering::SeqCst) {
                break;
            }
        }
        INDEXING.store(false, Ordering::SeqCst);
    });
}

/// The photo library's import ledger changed (e.g. an import from the command line): index it.
pub(crate) fn ledger_stamp() -> Option<std::time::SystemTime> {
    let lib = photo_library()?;
    std::fs::metadata(lib.join(siftshot::library::STATE_DIR).join("imported.tsv")).ok()?.modified().ok()
}
