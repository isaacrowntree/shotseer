//! Tidy up: merging old camera dumps and exports into the library (with Lightroom kept in sync).

use crate::prelude::*;

// ---------- commands: tidy up old imports ----------

#[derive(Serialize)]
pub(crate) struct OldImports {
    pub(crate) library: Option<String>,
    pub(crate) exports: Option<String>,
    pub(crate) dumps: Vec<String>,
    pub(crate) export_folders: Vec<String>,
    pub(crate) catalogs: Vec<String>,
    pub(crate) lightroom: Option<String>,
}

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
pub(crate) async fn find_old_imports(app: AppHandle) -> Res<OldImports> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let (lib, exp) = library_and_exports(&s);
        let skip: Vec<PathBuf> = lib.iter().chain(exp.iter()).cloned().collect();
        let cards: Vec<PathBuf> = app.state::<AppState>().cards.lock().unwrap().clone();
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
        let lightroom = s.lightroom.clone().or_else(|| (catalogs.len() == 1).then(|| catalogs[0].clone()));
        let st = |p: &PathBuf| p.display().to_string();
        Ok(OldImports {
            library: lib.as_ref().map(st),
            exports: exp.as_ref().map(st),
            dumps: dumps.iter().map(st).collect(),
            export_folders: export_folders.iter().map(st).collect(),
            catalogs: catalogs.iter().map(st).collect(),
            lightroom: lightroom.as_ref().map(st),
        })
    })
    .await
    .map_err(err)?
}

#[derive(Serialize)]
pub(crate) struct DumpSummary {
    pub(crate) path: String,
    pub(crate) originals: usize,
    pub(crate) original_bytes: u64,
    pub(crate) exports: usize,
    pub(crate) duplicates: usize,
    pub(crate) videos_left: usize,
}

#[derive(Serialize)]
pub(crate) struct MergeSummary {
    pub(crate) library: String,
    pub(crate) exports_root: String,
    pub(crate) dumps: Vec<DumpSummary>,
    pub(crate) originals: usize,
    pub(crate) original_bytes: u64,
    pub(crate) days: usize,
    pub(crate) exports: usize,
    pub(crate) export_bytes: u64,
    pub(crate) duplicates: usize,
    pub(crate) duplicate_bytes: u64,
    pub(crate) videos_left: usize,
    pub(crate) cross_drive_bytes: u64,
    pub(crate) library_free: Option<u64>,
    pub(crate) lightroom: Option<String>,
    pub(crate) lightroom_total: usize,
    pub(crate) lightroom_tracked: usize,
    pub(crate) lightroom_open: bool,
    pub(crate) sample: Vec<(String, String)>,
}

#[tauri::command]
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
        let size = |f: &Path| std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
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
        for (f, _) in &plan.duplicates {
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
        let summary = MergeSummary {
            library: library.clone(),
            exports_root: exports.clone(),
            originals: plan.originals.copies.len(),
            original_bytes: plan.original_bytes(),
            days: days.len(),
            exports: plan.exports.len(),
            export_bytes: plan.export_bytes(),
            duplicates: plan.duplicates.len(),
            duplicate_bytes: plan.duplicates.iter().map(|(f, _)| size(f)).sum(),
            videos_left: plan.left.len(),
            cross_drive_bytes: plan.originals.copies.iter().filter(|c| drive(&c.item.path) != lib_drive).map(|c| c.item.size).sum(),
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
        *app.state::<AppState>().merge_plan.lock().unwrap() = Some((plan, o, lightroom.map(PathBuf::from)));
        Ok(summary)
    })
    .await
    .map_err(err)?
}

#[derive(Serialize, Clone)]
pub(crate) struct MergeDone {
    pub(crate) moved: usize,
    pub(crate) exports_moved: usize,
    pub(crate) errors: Vec<(String, String)>,
    pub(crate) log: Option<String>,
    pub(crate) relinked: Option<usize>,
    pub(crate) backup: Option<String>,
    pub(crate) failed: Option<String>,
}

#[tauri::command]
pub(crate) fn run_merge(app: AppHandle, state: State<AppState>) -> Res<()> {
    let Some((plan, o, lr)) = state.merge_plan.lock().unwrap().take() else {
        return Err("Check the plan again before merging.".into());
    };
    if let Some(c) = &lr
        && siftshot::lightroom::lock_file(c).exists()
    {
        *state.merge_plan.lock().unwrap() = Some((plan, o, lr.clone()));
        return Err("Lightroom is open. Quit Lightroom, then merge.".into());
    }
    let progress = Arc::new(Progress::default());
    *state.progress.lock().unwrap() = Some(progress.clone());
    let app2 = app.clone();
    std::thread::spawn(move || {
        let ticker = {
            let (app, p) = (app2.clone(), progress.clone());
            std::thread::spawn(move || {
                while Arc::strong_count(&p) > 2 {
                    let _ = app.emit(
                        "merge-progress",
                        ProgressDto {
                            files_done: p.files_done.load(Ordering::Relaxed),
                            files_total: p.files_total.load(Ordering::Relaxed),
                            bytes_done: p.bytes_done.load(Ordering::Relaxed),
                            bytes_total: p.bytes_total.load(Ordering::Relaxed),
                            current: p.current.lock().unwrap().clone(),
                        },
                    );
                    std::thread::sleep(Duration::from_millis(300));
                }
            })
        };
        let result = siftshot::merge::execute(plan, &o, lr.as_deref(), &progress);
        *app2.state::<AppState>().progress.lock().unwrap() = None;
        drop(progress);
        let _ = ticker.join();
        let done = match result {
            Ok(out) => MergeDone {
                moved: out.moved,
                exports_moved: out.exports_moved,
                errors: out.errors.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect(),
                log: Some(out.log.display().to_string()),
                relinked: out.relink.as_ref().map(|r| r.relinked),
                backup: out.relink.as_ref().and_then(|r| r.backup.as_ref()).map(|b| b.display().to_string()),
                failed: None,
            },
            Err(e) => {
                MergeDone { moved: 0, exports_moved: 0, errors: vec![], log: None, relinked: None, backup: None, failed: Some(err(e)) }
            }
        };
        let _ = app2.emit("merge-done", done);
    });
    Ok(())
}

#[tauri::command]
pub(crate) async fn undo_merge(log: String) -> Res<(usize, Vec<(String, String)>)> {
    tauri::async_runtime::spawn_blocking(move || {
        let (n, errs) = siftshot::merge::undo(Path::new(&log)).map_err(err)?;
        Ok((n, errs.into_iter().map(|(p, e)| (p.display().to_string(), e)).collect()))
    })
    .await
    .map_err(err)?
}
