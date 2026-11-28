//! Culling a day: stacks (bursts, brackets), sharpness, misfires and suggested picks.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! cull_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            cull::cull_day,
            cull::cull_cancel,
        ] $($rest)*)
    };
}
pub(crate) use cull_commands;
use std::sync::atomic::AtomicBool;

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
                    // Faces a request failed on stay unmeasured (measured again on the next cull).
                    stored += s.faces.is_some() as usize;
                    cache.put(&p, s);
                }
            }
            cache.save();
            drop(guard);
            FACE_PASSES.lock().unwrap_or_else(|p| p.into_inner()).retain(|d| *d != day);
            // Only when new faces are known (an unreadable file, or a face engine that keeps
            // failing, must not loop the view).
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

/// Each day's cancel flag while it is being analysed: leaving the day (`cull_cancel`) or analysing it
/// again (a tethered batch, faces arriving) stops the pass in progress; what it measured is kept.
static RUNS: Mutex<Vec<(String, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

/// Register a new pass for `day`, cancelling the one before it.
fn start_run(day: &str) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let mut runs = RUNS.lock().unwrap_or_else(|p| p.into_inner());
    for (d, f) in runs.iter() {
        if d == day {
            f.store(true, Ordering::Relaxed);
        }
    }
    runs.retain(|(d, _)| d != day);
    runs.push((day.to_string(), flag.clone()));
    flag
}

fn end_run(day: &str, flag: &Arc<AtomicBool>) {
    RUNS.lock().unwrap_or_else(|p| p.into_inner()).retain(|(d, f)| !(d == day && Arc::ptr_eq(f, flag)));
}

/// Stop analysing a day (the day view was left).
#[tauri::command]
#[specta::specta]
pub(crate) fn cull_cancel(path: String) {
    for (d, f) in RUNS.lock().unwrap_or_else(|p| p.into_inner()).iter() {
        if *d == path {
            f.store(true, Ordering::Relaxed);
        }
    }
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
        // The cache is locked only to look up and to store; photos are measured outside it, so marks,
        // other days and the face pass never wait for this one (R9).
        let cancel = start_run(&path);
        let measured = siftshot::cull::measure_day(&state.cull_cache, &paths, &cancel, siftshot::cull::measure);
        end_run(&path, &cancel);
        let signals = measured.map_err(|_| "Analysis cancelled.".to_string())?;
        let faces_todo = face_engine()
            .map(|e| {
                state.cull_cache.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|c| c.faces_todo(&paths, e)).unwrap_or_default()
            })
            .unwrap_or_default();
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
        Ok(shots
            .iter()
            .zip(report.verdicts)
            .enumerate()
            .map(|(i, ((id, _), v))| {
                let st = v.stack;
                CullDto {
                    id: id.clone(),
                    stack: st,
                    stack_size: st.map(|k| report.stacks[k].members.len()).unwrap_or(1),
                    best: st.map(|k| report.stacks[k].best == i).unwrap_or(true),
                    blurry: v.blurry,
                    misfire: v.misfire,
                    eyes_closed: v.eyes_closed,
                    soft_face: v.soft_face,
                    suggested: v.pick,
                    reasons: v.reasons,
                }
            })
            .collect())
    })
    .await
    .map_err(err)?
}
