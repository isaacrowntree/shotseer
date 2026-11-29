//! Culling a day: stacks (bursts, brackets), sharpness, misfires and suggested picks.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! cull_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            cull::cull_day,
            cull::cull_cancel,
            cull::stack_photos,
            cull::unstack_photos,
            cull::coverage_day,
            cull::coverage_set,
            cull::clocks_match,
            cull::clocks_reset,
            cull::clocks_restore,
            cull::clips_copy,
            cull::clips_reveal,
            cull::cull_live,
            cull::profile_info,
            cull::profile_reset,
            cull::profile_export,
            cull::profile_import,
            cull::profile_learning,
            cull::match_set,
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

/// J3-12: `cull-progress` for one day and stage, at most every 150 ms (the last photo always).
fn progress_for(app: &AppHandle, day: &str, stage: &'static str) -> impl Fn(usize, usize) + Sync + use<> {
    let last: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let (app, day) = (app.clone(), day.to_string());
    move |done, of| {
        let mut l = last.lock().unwrap_or_else(|p| p.into_inner());
        if done < of && l.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(150)) {
            return;
        }
        *l = Some(std::time::Instant::now());
        let _ = CullProgressEvent(day.clone(), stage.to_string(), done, of).emit(&app);
    }
}

/// Measure faces for `todo` (of the day's `total` photos) in the background, then tell the day view
/// to cull `day` again.
fn measure_faces_later(app: AppHandle, day: String, todo: Vec<PathBuf>, total: usize) {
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
            let progress = progress_for(&app, &day, "faces");
            let done = std::sync::atomic::AtomicUsize::new(total.saturating_sub(todo.len()));
            progress(done.load(Ordering::Relaxed), total);
            let fresh: Vec<(PathBuf, Option<siftshot::cull::Signals>)> = todo
                .par_iter()
                .map(|p| {
                    let s = siftshot::cull::measure_with(p, Some(engine));
                    progress((done.fetch_add(1, Ordering::Relaxed) + 1).min(total), total);
                    (p.clone(), s)
                })
                .collect();
            // Always the last word for this stage, whatever order the threads reported in.
            let _ = CullProgressEvent(day.clone(), "faces".into(), total, total).emit(&app);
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
            tracing::warn!("siftshot: retraining the taste model failed: {e:#}");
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
        // The day's own shots and stacks (the grid's grouping: the analysis ranks inside it, J3-01).
        let day: Vec<siftshot::browse::Shot> =
            siftshot::browse::shots_in(Path::new(&path)).into_iter().filter(|s| s.kind != "video").collect();
        let items = siftshot::browse::day_items(Path::new(&path));
        let files = shots_from(&items);
        let by_id: std::collections::HashMap<&str, PathBuf> =
            files.iter().filter_map(|(id, f)| siftshot::cull::primary(f).map(|p| (id.as_str(), p))).collect();
        let shots: Vec<(siftshot::cullday::DayShot, PathBuf)> = day
            .iter()
            .filter_map(|s| {
                let p = by_id.get(s.id.as_str())?.clone();
                Some((siftshot::cullday::DayShot { id: s.id.clone(), stack: s.stack.clone(), tool_output: s.made_by.is_some() }, p))
            })
            .collect();
        let paths: Vec<PathBuf> = shots.iter().map(|(_, p)| p.clone()).collect();
        let state = app.state::<AppState>();
        // The cache is locked only to look up and to store; photos are measured outside it, so marks,
        // other days and the face pass never wait for this one (R9).
        let cancel = start_run(&path);
        let progress = progress_for(&app, &path, "focus");
        let measured = siftshot::cull::measure_day(&state.cull_cache, &paths, &cancel, siftshot::cull::measure, &progress);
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
            measure_faces_later(app.clone(), path.clone(), faces_todo, paths.len());
        }
        let root = siftshot::library::root_of(Path::new(&path).join("x").as_path());
        // [stream V: taste retrain] Imports and flag changes both end in a re-cull: retrain then.
        if let Some(root) = &root {
            retrain_taste_later(root.clone());
        }
        // With a taste model, suggest only the day's strongest moments (about the share you usually keep).
        let taste = root.as_ref().and_then(|root| {
            let (taste, store) = (siftshot::ml::Taste::load(root)?, siftshot::ml::Store::open(root).ok()?);
            let scores: Vec<Option<f32>> = paths.iter().map(|p| store.get(p).map(|e| taste.score(&e))).collect();
            let keep = siftshot::ml::keep_count(paths.len(), Some(&taste)); // [stream V: learned share]
            Some((scores, keep))
        });
        // People's names for the faces of group shots (E-A3), when People is on.
        let people = root.as_ref().and_then(|r| siftshot::people::Store::open(r).ok().map(|s| (r.clone(), s)));
        let name = |i: usize, rect: [f32; 4]| -> Option<String> { siftshot::coverage::name_at(people.as_ref()?, &paths[i], rect) };
        let day_shots: Vec<siftshot::cullday::DayShot> = shots.into_iter().map(|(d, _)| d).collect();
        Ok(siftshot::cullday::verdicts(&day_shots, &signals, taste.as_ref().map(|(s, k)| (s.as_slice(), *k)), &name))
    })
    .await
    .map_err(err)?
}

// ---------- stacks (ADR 0019), coverage (E-A2), camera clocks (E-A7) ----------

fn lib_of(p: &str) -> Res<PathBuf> {
    siftshot::library::root_of(Path::new(p)).ok_or_else(|| format!("{p} isn't in a library"))
}

/// Stack these photos by hand (`top` stands for them; default the first). Returns the stack id.
#[tauri::command]
#[specta::specta]
pub(crate) fn stack_photos(paths: Vec<String>, top: Option<String>) -> Res<String> {
    let first = paths.first().ok_or("Select two photos or more to stack.")?;
    let lib = lib_of(first)?;
    let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    siftshot::stacks::stack(&lib, &files, top.as_deref().map(Path::new)).map_err(err)
}

/// Take these photos out of their stacks.
#[tauri::command]
#[specta::specta]
pub(crate) fn unstack_photos(paths: Vec<String>) -> Res<()> {
    let Some(first) = paths.first() else { return Ok(()) };
    let lib = lib_of(first)?;
    let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    siftshot::stacks::unstack(&lib, &files).map_err(err)
}

/// A day's coverage list and who has a keeper, from the measurements the cull already has (a photo
/// not analysed yet counts as not seen sharp).
#[tauri::command]
#[specta::specta]
pub(crate) async fn coverage_day(app: AppHandle, day: String) -> Res<siftshot::coverage::DayCoverage> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(&day);
        let lib = lib_of(&dir.join("x").to_string_lossy())?;
        let names = siftshot::coverage::list(&lib, &dir);
        let state = app.state::<AppState>();
        let cached = |paths: &[PathBuf]| {
            // The cull analyses the RAW of a RAW+JPEG shot, which is the shot's `thumb` too.
            let keys: Vec<String> = paths.iter().map(|p| siftshot::cull::key_of(p)).collect();
            state.cull_cache.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(siftshot::cull::Cache::load).lookup(&keys)
        };
        let people =
            if names.is_empty() { vec![] } else { siftshot::coverage::check_day(&dir, Some(names.clone()), &cached).map_err(err)? };
        Ok(siftshot::coverage::DayCoverage { names, known: siftshot::coverage::known_names(&lib), people })
    })
    .await
    .map_err(err)?
}

/// Keep a day's coverage list (a typed or pasted list of names).
#[tauri::command]
#[specta::specta]
pub(crate) fn coverage_set(day: String, names: String) -> Res<Vec<String>> {
    let dir = PathBuf::from(&day);
    let lib = lib_of(&dir.join("x").to_string_lossy())?;
    let list = siftshot::coverage::parse_names(&names);
    siftshot::coverage::set_list(&lib, &dir, &list).map_err(err)?;
    Ok(list)
}

/// `reference` and `other` show the same moment from two cameras: line `other`'s clock up.
#[tauri::command]
#[specta::specta]
pub(crate) fn clocks_match(reference: String, other: String) -> Res<siftshot::timeline::LinedUp> {
    let lib = lib_of(&reference)?;
    siftshot::timeline::line_up(&lib, Path::new(&reference), Path::new(&other)).map_err(err)
}

/// Undo of [`clocks_match`]: `body`'s offset as it was (`offset_ms` None: it had none). `photo` is any
/// photo in the library.
#[tauri::command]
#[specta::specta]
pub(crate) fn clocks_restore(photo: String, body: String, offset_ms: Option<f64>) -> Res<()> {
    let lib = lib_of(&photo)?;
    siftshot::timeline::restore(&lib, &body, offset_ms.map(|v| v.round() as i64)).map_err(err)
}

/// J11-02: picked clips (and their sidecars) copied into a folder for the editor.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clips_copy(paths: Vec<String>, dest: String) -> Res<siftshot::handoff::ClipsCopied> {
    tauri::async_runtime::spawn_blocking(move || {
        let clips: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        siftshot::handoff::copy_to(&clips, Path::new(&dest)).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(err)?
}

/// J11-02: the clips selected in Finder / Explorer, ready to drag into an editor.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clips_reveal(app: AppHandle, paths: Vec<String>) -> Res<()> {
    let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).filter(|p| p.is_file()).collect();
    if files.is_empty() {
        return Err("No clips to show.".into());
    }
    app.opener().reveal_items_in_dir(files).map_err(err)
}

/// Every camera's clock as the camera wrote it again.
#[tauri::command]
#[specta::specta]
pub(crate) fn clocks_reset(day: String) -> Res<()> {
    let lib = lib_of(&Path::new(&day).join("x").to_string_lossy())?;
    siftshot::timeline::reset(&lib).map_err(err)
}

/// E-A1: score frames that just arrived from the camera (a tether batch), faces included, against
/// the rest of their day's burst: what the tether bar shows while a reshoot is still possible.
#[tauri::command]
#[specta::specta]
pub(crate) async fn cull_live(app: AppHandle, paths: Vec<String>) -> Res<Vec<siftshot::cullday::LiveCall>> {
    tauri::async_runtime::spawn_blocking(move || Ok(live_calls(&app, &paths.iter().map(PathBuf::from).collect::<Vec<_>>())))
        .await
        .map_err(err)?
}

/// [`cull_live`]'s work, through the app's cull cache: also the live publisher's judge (stream LIVEPUB).
pub(crate) fn live_calls(app: &AppHandle, files: &[PathBuf]) -> Vec<siftshot::cullday::LiveCall> {
    let state = app.state::<AppState>();
    let engine = face_engine();
    let signals = |ps: &[PathBuf]| -> Vec<Option<siftshot::cull::Signals>> {
        let keys: Vec<String> = ps.iter().map(|p| siftshot::cull::key_of(p)).collect();
        let mut have =
            state.cull_cache.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(siftshot::cull::Cache::load).lookup(&keys);
        // Measured outside the cache's lock: new frames, and frames whose faces aren't in yet.
        let id = engine.map(|e| e.id());
        let todo: Vec<usize> = (0..ps.len())
            .filter(|&i| have[i].as_ref().is_none_or(|s| id.as_ref().is_some_and(|id| s.faces.as_ref().is_none_or(|f| &f.engine != id))))
            .collect();
        use rayon::prelude::*;
        let fresh: Vec<(usize, Option<siftshot::cull::Signals>)> =
            todo.par_iter().map(|&i| (i, siftshot::cull::measure_with(&ps[i], engine))).collect();
        let mut guard = state.cull_cache.lock().unwrap_or_else(|p| p.into_inner());
        let cache = guard.get_or_insert_with(siftshot::cull::Cache::load);
        for (i, s) in fresh {
            if let Some(s) = s {
                cache.store(&keys[i], s.clone());
                have[i] = Some(s);
            }
        }
        cache.save();
        have
    };
    siftshot::cullday::live(files, &signals)
}

// ---------- the culling profile (E-A5): a file you can see, reset, move and share ----------

fn photo_library() -> Res<PathBuf> {
    Settings::load()
        .photos
        .dest
        .filter(|d| d.join(siftshot::library::STATE_DIR).is_dir())
        .ok_or_else(|| "Choose a photo library first.".to_string())
}

#[tauri::command]
#[specta::specta]
pub(crate) fn profile_info() -> Res<siftshot::ml::profile::ProfileInfo> {
    Ok(siftshot::ml::profile::info(&photo_library()?))
}

#[tauri::command]
#[specta::specta]
pub(crate) fn profile_reset() -> Res<siftshot::ml::profile::ProfileInfo> {
    let lib = photo_library()?;
    siftshot::ml::profile::reset(&lib).map_err(err)?;
    Ok(siftshot::ml::profile::info(&lib))
}

/// Save the profile to a file (a save dialog asks where). None: cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn profile_export(app: AppHandle) -> Res<Option<String>> {
    let lib = photo_library()?;
    let Some(p) = app
        .dialog()
        .file()
        .set_title("Save your culling profile")
        .set_file_name("culling.siftshot-profile")
        .add_filter("Culling profile", &["siftshot-profile", "json"])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let p = p.into_path().map_err(err)?;
    siftshot::ml::profile::export(&lib, &p).map_err(|e| format!("{e:#}"))?;
    Ok(Some(p.display().to_string()))
}

/// Use a profile from a file (another machine, a second shooter). None: cancelled.
#[tauri::command]
#[specta::specta]
pub(crate) async fn profile_import(app: AppHandle) -> Res<Option<siftshot::ml::profile::ProfileInfo>> {
    let lib = photo_library()?;
    let Some(p) = app
        .dialog()
        .file()
        .set_title("Use a culling profile")
        .add_filter("Culling profile", &["siftshot-profile", "json"])
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let p = p.into_path().map_err(err)?;
    siftshot::ml::profile::import(&lib, &p).map(Some).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
#[specta::specta]
pub(crate) fn profile_learning(on: bool) -> Res<siftshot::ml::profile::ProfileInfo> {
    let lib = photo_library()?;
    siftshot::ml::profile::set_learning(&lib, on).map_err(err)?;
    Ok(siftshot::ml::profile::info(&lib))
}

/// E-A6: give `others` the exposure, temperature and tint that make them look like `reference`
/// (their contrast, colour and crop stay). Returns each photo's edit before and after, for Undo.
#[tauri::command]
#[specta::specta]
pub(crate) async fn match_set(reference: String, others: Vec<String>) -> Res<Vec<siftshot::matchset::Matched>> {
    tauri::async_runtime::spawn_blocking(move || {
        let files: Vec<PathBuf> = others.iter().map(PathBuf::from).collect();
        siftshot::matchset::apply(Path::new(&reference), &files).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(err)?
}
