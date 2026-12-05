//! Tidy up: merging old camera dumps and exports into the library (with Lightroom kept in sync).

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! tidy_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            tidy::list_merges,
            tidy::lightroom_catalogs,
            tidy::pick_catalog,
            tidy::lightroom_held_choice,
            tidy::rejects_to_trash_preview,
            tidy::rejects_to_trash,
            tidy::put_back,
            tidy::sidecars_preview,
            tidy::sidecars_write,
            tidy::storage_report,
            tidy::clear_cache,
            tidy::find_old_imports,
            tidy::plan_old_imports,
            tidy::run_merge,
            tidy::undo_merge,
        ] $($rest)*)
    };
}
pub(crate) use tidy_commands;

// ---------- commands: tidy up old imports ----------

pub(crate) fn library_and_exports(s: &Settings) -> (Option<PathBuf>, Option<PathBuf>) {
    let lib = s.photos.dest.clone();
    let exp = s.exports.clone().or_else(|| lib.as_ref().map(|l| l.parent().unwrap_or(l).join("Exports")));
    (lib, exp)
}

/// Where old dumps tend to be: beside the library, and `Photos`/`Pictures` at each drive's top.
pub(crate) fn dump_search_roots(lib: Option<&Path>) -> Vec<PathBuf> {
    // SIFTSHOT_DUMP_ROOTS (";"-separated) confines the search (tests).
    if let Ok(v) = std::env::var("SIFTSHOT_DUMP_ROOTS") {
        return v.split(';').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    let mut roots = vec![];
    if let Some(l) = lib {
        roots.push(l.parent().unwrap_or(l).to_path_buf());
    }
    for r in card::candidate_roots() {
        for n in ["Photos", "Pictures", "DCIM"] {
            let p = r.join(n);
            if p.is_dir() && !roots.contains(&p) {
                roots.push(p);
            }
        }
    }
    if let Some(p) = dirs::picture_dir()
        && !roots.contains(&p)
    {
        roots.push(p);
    }
    roots
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn find_old_imports(app: AppHandle) -> Res<OldImports> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let (lib, exp) = library_and_exports(&s);
        let skip: Vec<PathBuf> = lib.iter().chain(exp.iter()).cloned().collect();
        let cards: Vec<PathBuf> = app.state::<AppState>().cards.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let roots = dump_search_roots(lib.as_deref());
        let dumps: Vec<PathBuf> =
            siftshot::merge::find_dumps(&roots, &skip).into_iter().filter(|d| !cards.iter().any(|c| d.starts_with(c))).collect();
        // Export folders sit next to dumps.
        let mut export_folders: Vec<PathBuf> = vec![];
        for d in &dumps {
            if let Some(parent) = d.parent() {
                for n in ["Export", "Exports"] {
                    let e = parent.join(n);
                    if e.is_dir() && !export_folders.contains(&e) && exp.as_ref() != Some(&e) {
                        export_folders.push(e);
                    }
                }
            }
        }
        let catalogs = if std::env::var_os("SIFTSHOT_DUMP_ROOTS").is_some() { vec![] } else { siftshot::config::find_lightroom_catalogs() };
        let mut catalogs = catalogs;
        if let Some(c) = &s.lightroom
            && !catalogs.contains(c)
        {
            catalogs.insert(0, c.clone()); // the saved choice, wherever it is
        }
        let lightroom = siftshot::config::lightroom_catalog(&s);
        let st = |p: &PathBuf| p.display().to_string();
        Ok(OldImports {
            library: lib.as_ref().map(st),
            exports: exp.as_ref().map(st),
            dumps: dumps.iter().map(st).collect(),
            export_folders: export_folders.iter().map(st).collect(),
            catalogs: catalogs.iter().map(st).collect(),
            lightroom: lightroom.as_ref().map(st),
            merges: lib.as_deref().map(siftshot::merge::list_logs).unwrap_or_default(),
        })
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn plan_old_imports(
    app: AppHandle,
    dumps: Vec<String>,
    named: Vec<String>,
    export_folders: Vec<String>,
    library: String,
    exports: String,
    lightroom: Option<String>,
) -> Res<MergeSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let p = |v: &[String]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        let (dumps, named, export_folders) = (p(&dumps), p(&named), p(&export_folders));
        let o = siftshot::merge::MergeOptions::new(PathBuf::from(&library), PathBuf::from(&exports), &s);
        let plan = siftshot::merge::plan_merge_named(&dumps, &named, &export_folders, &o).map_err(err)?;
        let drive = |p: &Path| p.components().next().map(|c| c.as_os_str().to_owned());
        let lib_drive = drive(Path::new(&library));
        let mut per: Vec<DumpSummary> = dumps
            .iter()
            .chain(&named)
            .map(|d| DumpSummary {
                path: d.display().to_string(),
                originals: 0,
                original_bytes: 0,
                exports: 0,
                duplicates: 0,
                videos_left: 0,
            })
            .collect();
        let find = |per: &mut Vec<DumpSummary>, f: &Path| -> Option<usize> { per.iter().position(|d| f.starts_with(&d.path)) };
        for c in &plan.originals.copies {
            if let Some(i) = find(&mut per, &c.item.path) {
                per[i].originals += 1;
                per[i].original_bytes += c.item.size;
            }
        }
        for (f, _) in &plan.exports {
            if let Some(i) = find(&mut per, f) {
                per[i].exports += 1;
            }
        }
        for (f, _) in plan.exact_duplicates() {
            if let Some(i) = find(&mut per, f) {
                per[i].duplicates += 1;
            }
        }
        for f in &plan.left {
            if let Some(i) = find(&mut per, f) {
                per[i].videos_left += 1;
            }
        }
        let mut days: Vec<&Path> = plan.originals.copies.iter().filter_map(|c| c.target.parent()).collect();
        days.sort();
        days.dedup();
        let (lr_total, lr_tracked, lr_open) = match &lightroom {
            Some(c) => {
                let cat = siftshot::lightroom::Catalog::open_read_only(Path::new(c)).map_err(err)?;
                let tracked = plan.originals.copies.iter().filter(|x| cat.contains(&x.item.path)).count()
                    + plan.exports.iter().filter(|(f, _)| cat.contains(f)).count();
                (cat.file_count(), tracked, siftshot::lightroom::lock_file(Path::new(c)).exists())
            }
            None => (0, 0, false),
        };
        let cross: Vec<&siftshot::plan::Copy> = plan
            .originals
            .copies
            .iter()
            .filter(|c| drive(&c.item.path) != lib_drive || !same_drive(&c.item.path, Path::new(&library)))
            .collect();
        let mut cross_from: Vec<String> =
            cross.iter().filter_map(|c| per.iter().find(|d| c.item.path.starts_with(&d.path)).map(|d| d.path.clone())).collect();
        cross_from.sort();
        cross_from.dedup();
        let summary = MergeSummary {
            moved_in_place: plan.originals.copies.len() - cross.len(),
            cross_drive: cross.len(),
            cross_drive_from: cross_from,
            originals_removed: o.removes_copied_originals(),
            backup: o.backup.as_ref().map(|b| b.display().to_string()),
            backup_present: o.backup_present().is_some(),
            library: library.clone(),
            exports_root: exports.clone(),
            originals: plan.originals.copies.len(),
            original_bytes: plan.original_bytes(),
            days: days.len(),
            exports: plan.exports.len(),
            export_bytes: plan.export_bytes(),
            duplicates: plan.exact_duplicates().count(),
            duplicate_bytes: plan.duplicate_bytes(), // exact copies only: twins held beside them may be the only copy
            videos_left: plan.left.len(),
            cross_drive_bytes: cross.iter().map(|c| c.item.size).sum(),
            library_free: siftshot::plan::free_space(Path::new(&library)),
            lightroom: lightroom.clone(),
            lightroom_total: lr_total,
            lightroom_tracked: lr_tracked,
            lightroom_open: lr_open,
            sample: plan
                .originals
                .copies
                .iter()
                .step_by((plan.originals.copies.len() / 8).max(1))
                .take(8)
                .map(|c| (c.item.path.display().to_string(), c.target.display().to_string()))
                .collect(),
            dumps: per,
        };
        *app.state::<AppState>().merge_plan.lock().unwrap_or_else(|p| p.into_inner()) = Some((plan, o, lightroom.map(PathBuf::from)));
        Ok(summary)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) fn run_merge(app: AppHandle, state: State<AppState>) -> Res<()> {
    let Some((plan, o, lr)) = state.merge_plan.lock().unwrap_or_else(|p| p.into_inner()).take() else {
        return Err("Check the plan again before merging.".into());
    };
    if let Some(c) = &lr
        && siftshot::lightroom::lock_file(c).exists()
    {
        *state.merge_plan.lock().unwrap_or_else(|p| p.into_inner()) = Some((plan, o, lr.clone()));
        return Err("Lightroom is open. Quit Lightroom, then merge.".into());
    }
    // The catalog chosen here is the one every rename and tidy-up keeps in step from now on.
    if let Some(c) = &lr {
        let mut s = Settings::load();
        if s.lightroom.as_ref() != Some(c) || s.lightroom_none {
            s.lightroom = Some(c.clone());
            s.lightroom_none = false;
            let _ = s.save();
        }
    }
    let progress = Arc::new(Progress::default());
    {
        let mut slot = state.progress.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_some() {
            *state.merge_plan.lock().unwrap_or_else(|p| p.into_inner()) = Some((plan, o, lr));
            return Err("An import is running. Merge when it's finished.".into());
        }
        *slot = Some(progress.clone());
    }
    let app2 = app.clone();
    std::thread::spawn(move || {
        let ticker = {
            let (app, p) = (app2.clone(), progress.clone());
            std::thread::spawn(move || {
                while Arc::strong_count(&p) > 2 {
                    let _ = MergeProgressEvent(ProgressDto {
                        files_done: p.files_done.load(Ordering::Relaxed),
                        files_total: p.files_total.load(Ordering::Relaxed),
                        bytes_done: p.bytes_done.load(Ordering::Relaxed),
                        bytes_total: p.bytes_total.load(Ordering::Relaxed),
                        current: p.current.lock().unwrap_or_else(|p| p.into_inner()).clone(),
                    })
                    .emit(&app);
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
        };
        // A panic mid-merge must still free the slot and tell the UI (the undo log covers what moved).
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| siftshot::merge::execute(plan, &o, lr.as_deref(), &progress)))
                .unwrap_or_else(|_| {
                    Err(anyhow::anyhow!("the merge stopped unexpectedly; what moved is in the merge log (Undo puts it back)"))
                });
        *app2.state::<AppState>().progress.lock().unwrap_or_else(|p| p.into_inner()) = None;
        drop(progress);
        let _ = ticker.join();
        let done = match result {
            Ok(out) => MergeDone {
                moved: out.moved,
                kept: out.kept_sources.len(),
                backed_up: out.backed_up,
                days: out.days.clone(),
                photo_backup: o.backup_present().map(|b| b.display().to_string()),
                stopped: out.stopped,
                exports_moved: out.exports_moved,
                errors: out.errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect(),
                log: Some(out.log.display().to_string()),
                relinked: out.relink.as_ref().map(|r| r.relinked),
                backup: out.relink.as_ref().and_then(|r| r.backup.as_ref()).map(|b| b.display().to_string()),
                failed: None,
            },
            Err(e) => MergeDone {
                moved: 0,
                kept: 0,
                backed_up: 0,
                days: vec![],
                photo_backup: None,
                stopped: false,
                exports_moved: 0,
                errors: vec![],
                log: None,
                relinked: None,
                backup: None,
                failed: Some(err(e).to_string()),
            },
        };
        let _ = MergeDoneEvent(done).emit(&app2);
    });
    Ok(())
}

/// Same drive as the library (a rename), by device on Unix and drive letter elsewhere.
fn same_drive(a: &Path, b: &Path) -> bool {
    let existing = |p: &Path| p.ancestors().find(|x| x.exists()).map(Path::to_path_buf);
    let (Some(a), Some(b)) = (existing(a), existing(b)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((std::fs::metadata(&a), std::fs::metadata(&b)), (Ok(x), Ok(y)) if x.dev() == y.dev())
    }
    #[cfg(not(unix))]
    {
        a.components().next() == b.components().next()
    }
}

/// Past tidy-ups of the library, newest first, each with Undo (read from the merge logs).
#[tauri::command]
#[specta::specta]
pub(crate) fn list_merges() -> Vec<siftshot::merge::MergeLog> {
    Settings::load().photos.dest.as_deref().map(siftshot::merge::list_logs).unwrap_or_default()
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn undo_merge(log: String) -> Res<(usize, Vec<(String, String)>)> {
    tauri::async_runtime::spawn_blocking(move || {
        let (n, errs) = siftshot::merge::undo(Path::new(&log)).map_err(err)?;
        Ok((n, errs.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect()))
    })
    .await
    .map_err(err)?
}

// ---------- Settings › Lightroom (J10-02, J6-07) ----------

/// Lightroom Classic catalogs found on this computer (for the Settings picker), the saved one first.
#[tauri::command]
#[specta::specta]
pub(crate) async fn lightroom_catalogs() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(|| {
        let s = Settings::load();
        let mut v = if std::env::var_os("SIFTSHOT_TEST_INSTANCE").is_some() { vec![] } else { siftshot::config::find_lightroom_catalogs() };
        if let Some(c) = &s.lightroom
            && !v.contains(c)
        {
            v.insert(0, c.clone());
        }
        v.iter().map(|p| p.display().to_string()).collect()
    })
    .await
    .unwrap_or_default()
}

/// Choose a Lightroom Classic catalog file (.lrcat) anywhere.
#[tauri::command]
#[specta::specta]
pub(crate) async fn pick_catalog(app: AppHandle) -> Option<String> {
    let r = app
        .dialog()
        .file()
        .set_title("Choose your Lightroom Classic catalog")
        .add_filter("Lightroom Classic catalog", &["lrcat"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string());
    crate::platform::leave_cards();
    r
}

/// Tell the UI when a sidecar is held because Lightroom already has the photo (J6-02), or when
/// one couldn't be written (J6-03).
pub(crate) fn watch_lightroom_held(app: &AppHandle) {
    let app = app.clone();
    let app2 = app.clone();
    siftshot::xmp::on_held(move |p| {
        let _ = LightroomHeldEvent(p.display().to_string()).emit(&app);
    });
    siftshot::xmp::on_failed(move |p, why| {
        let _ = LightroomFailedEvent(p.display().to_string(), why.to_string()).emit(&app2);
    });
}

/// The user's answer to "Lightroom already has these photos": `write` writes the held sidecars
/// now and from then on; otherwise only photos Lightroom doesn't have get one. Saved in Settings.
#[tauri::command]
#[specta::specta]
pub(crate) async fn lightroom_held_choice(write: bool) -> Res<(usize, Vec<(String, String)>)> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = Settings::load();
        s.xmp.in_catalog = if write { siftshot::config::InCatalog::Write } else { siftshot::config::InCatalog::New };
        s.save().map_err(err)?;
        let (n, errors) = siftshot::xmp::release_held(write);
        Ok((n, errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect()))
    })
    .await
    .map_err(err)?
}

// ---------- Move rejects to the Trash (J9-05) ----------

/// The rejects of a view, from local paths: day folders (a day, a month's, a year's, the library's)
/// and shots (search results, a collection, the selection).
fn rejects_of(days: &[String], shots: &[String]) -> Result<siftshot::trash::Rejects, Problem> {
    let paths = |v: &[String]| -> Result<Vec<std::path::PathBuf>, Problem> {
        v.iter().map(|p| local_path(p).ok_or_else(|| Problem::said("Not a local folder."))).collect()
    };
    Ok(siftshot::trash::rejects_of(&paths(days)?, &paths(shots)?))
}

/// What "Move Rejects to Trash" would send from a view: (shots, files, bytes). Reads only.
#[tauri::command]
#[specta::specta]
pub(crate) async fn rejects_to_trash_preview(days: Vec<String>, shots: Vec<String>) -> Res<(usize, usize, u64)> {
    tauri::async_runtime::spawn_blocking(move || {
        let r = rejects_of(&days, &shots)?;
        Ok((r.shots, r.files.len(), r.bytes))
    })
    .await
    .map_err(err)?
}

/// Send a view's rejects (whole shots: RAW, JPEG, sidecar) to the OS Trash / Recycle Bin, a logged
/// batch per library. Their flags and edits are kept, so Put Back brings them back as they were.
#[tauri::command]
#[specta::specta]
pub(crate) async fn rejects_to_trash(days: Vec<String>, shots: Vec<String>) -> Res<siftshot::trash::Trashed> {
    tauri::async_runtime::spawn_blocking(move || siftshot::trash::send_rejects(&rejects_of(&days, &shots)?).map_err(err))
        .await
        .map_err(err)?
}

/// Put a batch back from the Trash (its log from `rejects_to_trash`).
#[tauri::command]
#[specta::specta]
pub(crate) async fn put_back(log: String) -> Res<(usize, Vec<(String, String)>)> {
    tauri::async_runtime::spawn_blocking(move || siftshot::trash::put_back(Path::new(&log)).map_err(err)).await.map_err(err)?
}

// ---------- Lightroom sidecars for a day, on demand (J6-04) ----------

/// What "Write Lightroom sidecars" would do for a folder. Reads only.
#[tauri::command]
#[specta::specta]
pub(crate) async fn sidecars_preview(dir: String) -> Res<siftshot::xmp::SidecarSummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = local_path(&dir).ok_or("Not a local folder.")?;
        siftshot::xmp::preview_dir(&dir).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Bring Lightroom's marks in, then write a folder's sidecars. Returns (sidecars written, photos
/// given Lightroom's marks, each failure with its reason).
#[tauri::command]
#[specta::specta]
pub(crate) async fn sidecars_write(dir: String) -> Res<(usize, usize, Vec<(String, String)>)> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = local_path(&dir).ok_or("Not a local folder.")?;
        siftshot::xmp::write_dir(&dir).map_err(err)
    })
    .await
    .map_err(err)?
}

// ---------- Settings › Storage (J9-13) ----------

/// What takes space: the photo and video libraries and the exports folder (by kind, with each
/// drive's free space), then Siftshot's caches and downloads. Walks the folders (reads only).
#[tauri::command]
#[specta::specta]
pub(crate) async fn storage_report() -> (Vec<siftshot::storage::LibraryUse>, Vec<siftshot::storage::CacheUse>) {
    tauri::async_runtime::spawn_blocking(|| {
        let s = Settings::load();
        let (lib, exports) = library_and_exports(&s);
        let mut dirs: Vec<PathBuf> = vec![];
        for d in [lib, s.videos.dest.clone(), exports].into_iter().flatten() {
            if !dirs.iter().any(|x| d.starts_with(x)) {
                dirs.push(d);
            }
        }
        (dirs.iter().map(|d| siftshot::storage::library_use(d)).collect(), siftshot::storage::caches())
    })
    .await
    .unwrap_or_default()
}

/// Clear one of Siftshot's caches (rebuilt as needed). Returns the bytes freed.
#[tauri::command]
#[specta::specta]
pub(crate) async fn clear_cache(id: String) -> Res<u64> {
    tauri::async_runtime::spawn_blocking(move || siftshot::storage::clear_in(&siftshot::storage::caches(), &id).map_err(err))
        .await
        .map_err(err)?
}
