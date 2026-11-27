//! Culling a day: stacks (bursts, brackets), sharpness, misfires and suggested picks.

use crate::prelude::*;

// ---------- culling ----------

/// The face engine, loaded once it's there (None while the face models aren't installed: no
/// face checks; tried again next time, so installing the component turns them on).
fn face_engine() -> Option<&'static siftshot::faces::Engine> {
    static E: std::sync::OnceLock<siftshot::faces::Engine> = std::sync::OnceLock::new();
    if let Some(e) = E.get() {
        return Some(e);
    }
    let e = siftshot::faces::Engine::load()?;
    Some(E.get_or_init(|| e))
}

/// Folders whose faces are being measured now (one pass per folder at a time).
static FACE_PASSES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Measure faces for `todo` in the background, then tell the day view to cull `day` again.
fn measure_faces_later(app: AppHandle, day: String, todo: Vec<PathBuf>) {
    {
        let mut running = FACE_PASSES.lock().unwrap_or_else(|p| p.into_inner());
        if running.contains(&day) {
            return;
        }
        running.push(day.clone());
    }
    std::thread::spawn(move || {
        use rayon::prelude::*;
        if let Some(engine) = face_engine() {
            let fresh: Vec<(PathBuf, Option<siftshot::cull::Signals>)> =
                todo.par_iter().map(|p| (p.clone(), siftshot::cull::measure_with(p, Some(engine)))).collect();
            let state = app.state::<AppState>();
            let mut guard = state.cull_cache.lock().unwrap_or_else(|p| p.into_inner());
            let cache = guard.get_or_insert_with(siftshot::cull::Cache::load);
            let mut stored = 0;
            for (p, s) in fresh {
                if let Some(s) = s {
                    cache.put(&p, s);
                    stored += 1;
                }
            }
            cache.save();
            drop(guard);
            FACE_PASSES.lock().unwrap_or_else(|p| p.into_inner()).retain(|d| *d != day);
            // Only when something new is known (an unreadable file must not loop the view).
            if stored > 0 {
                let _ = CullFacesEvent(day).emit(&app);
            }
        }
    });
}

/// [stream V: taste retrain] Retrain the taste model in the background when what it learns from
/// changed (one run at a time; a no-op when nothing changed).
fn retrain_taste_later(root: PathBuf) {
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = siftshot::ml::retrain_if_stale(&root) {
            eprintln!("siftshot: retraining the taste model failed: {e:#}");
        }
        RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn cull_day(app: AppHandle, path: String) -> Res<Vec<CullDto>> {
    tauri::async_runtime::spawn_blocking(move || {
        let items = siftshot::browse::day_items(Path::new(&path));
        let shots: Vec<(String, PathBuf)> = shots_from(&items)
            .iter()
            .filter(|(_, f)| !f.iter().any(|i| i.kind.is_video()))
            .filter_map(|(id, f)| siftshot::cull::primary(f).map(|p| (id.clone(), p)))
            .collect();
        let paths: Vec<PathBuf> = shots.iter().map(|(_, p)| p.clone()).collect();
        let state = app.state::<AppState>();
        let (signals, faces_todo) = {
            let mut guard = state.cull_cache.lock().unwrap_or_else(|p| p.into_inner());
            let cache = guard.get_or_insert_with(siftshot::cull::Cache::load);
            let s = siftshot::cull::measure_all(&paths, cache);
            cache.save();
            let todo = face_engine().map(|e| cache.faces_todo(&paths, e)).unwrap_or_default();
            (s, todo)
        };
        // Faces take longer than the classical measures: they fill in afterwards, and the day
        // view asks again when "cull-faces" names its folder.
        if !faces_todo.is_empty() {
            measure_faces_later(app.clone(), path.clone(), faces_todo);
        }
        let mut report = siftshot::cull::analyse(&signals, &siftshot::cull::Options::default());
        let root = siftshot::library::root_of(Path::new(&path).join("x").as_path());
        // [stream V: taste retrain] Imports and flag changes both end in a re-cull: retrain then.
        if let Some(root) = &root {
            retrain_taste_later(root.clone());
        }
        // With a taste model, star only the day's strongest moments (about the share you usually keep).
        if let Some(root) = &root
            && let (Some(taste), Ok(store)) = (siftshot::ml::Taste::load(root), siftshot::ml::Store::open(root))
        {
            let scores: Vec<Option<f32>> = paths.iter().map(|p| store.get(p).map(|e| taste.score(&e))).collect();
            let mut cand: Vec<(usize, f32)> = report
                .verdicts
                .iter()
                .enumerate()
                .filter(|(i, v)| v.pick && scores[*i].is_some())
                .map(|(i, _)| (i, scores[i].unwrap()))
                .collect();
            if !cand.is_empty() {
                cand.sort_by(|a, b| b.1.total_cmp(&a.1));
                let keep = siftshot::ml::keep_count(paths.len(), Some(&taste)); // [stream V: learned share]
                let top: std::collections::HashSet<usize> = cand.iter().take(keep).map(|c| c.0).collect();
                for (i, v) in report.verdicts.iter_mut().enumerate() {
                    if scores[i].is_some() {
                        v.pick = v.pick && top.contains(&i);
                    }
                }
            }
        }
        let exported = root.as_ref().map(|r| siftshot::picks::exported_originals(r)).unwrap_or_default();
        let marks = root.map(|r| {
            let m = (siftshot::library::load_flags(&r), siftshot::library::load_ratings(&r), siftshot::library::load_labels(&r));
            (r, m)
        });
        Ok(shots
            .iter()
            .zip(report.verdicts)
            .enumerate()
            .map(|(i, ((id, p), v))| {
                let st = v.stack;
                let rel = marks.as_ref().and_then(|(root, _)| Some(p.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/")));
                let (flag, rating, label) = match (&marks, &rel) {
                    (Some((_, (f, r, l))), Some(rel)) => (f.get(rel).cloned(), r.get(rel).copied().unwrap_or(0), l.get(rel).cloned()),
                    _ => (None, 0, None),
                };
                CullDto {
                    id: id.clone(),
                    stack: st,
                    stack_size: st.map(|k| report.stacks[k].members.len()).unwrap_or(1),
                    best: st.map(|k| report.stacks[k].best == i).unwrap_or(true),
                    blurry: v.blurry,
                    misfire: v.misfire,
                    eyes_closed: v.eyes_closed,
                    soft_face: v.soft_face,
                    pick: v.pick,
                    reasons: v.reasons,
                    exported: rel.as_ref().is_some_and(|r| exported.contains(r)),
                    flag,
                    rating,
                    label,
                    path: p.display().to_string(),
                }
            })
            .collect())
    })
    .await
    .map_err(err)?
}
