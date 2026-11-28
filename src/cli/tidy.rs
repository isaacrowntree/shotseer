//! Old dumps and exports (`merge`, `exports-reorg`).

use crate::*;
use crate::cli::import::FailedOut;
use schemars::JsonSchema;
use serde::Serialize;

/// `merge --json`: the plan (every move), and after a real run what happened; `undo` for --undo.
#[derive(Serialize, JsonSchema, Default)]
pub struct MergeOut {
    pub library: Option<PathBuf>,
    pub exports: Option<PathBuf>,
    pub dumps: Vec<PathBuf>,
    pub dry_run: bool,
    pub originals: usize,
    pub original_bytes: u64,
    /// Library day folders that receive originals.
    pub days: Vec<String>,
    pub export_files: usize,
    pub export_bytes: u64,
    /// Exact duplicates left where they are.
    pub duplicates: usize,
    pub already_organised: usize,
    pub videos_left: usize,
    /// With --lightroom: how many of the moving files the catalog has (relinked on a real run).
    pub lightroom_tracked: Option<usize>,
    pub moves: Vec<crate::cli::import::CopyOut>,
    pub result: Option<MergeResult>,
    pub undo: Option<UndoOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct MergeResult {
    pub moved: usize,
    pub exports_moved: usize,
    pub relinked: Option<usize>,
    pub catalog_backup: Option<PathBuf>,
    pub undo_log: PathBuf,
    pub failed: Vec<FailedOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct UndoOut {
    pub moved_back: usize,
    pub failed: Vec<FailedOut>,
}

fn failed(e: &[(PathBuf, String)]) -> Vec<FailedOut> {
    e.iter().map(|(p, e)| FailedOut { file: p.clone(), error: e.clone() }).collect()
}

#[derive(Serialize, JsonSchema)]
pub struct ReorgOut {
    pub dry_run: bool,
    pub shoots: Vec<ShootOut>,
    /// Every file that moves (or would).
    pub moves: Vec<MoveOut>,
    /// With --name-days: library day folders renamed after their shoot.
    pub day_renames: Vec<MoveOut>,
    /// Left where they are (no date / not photos).
    pub left: Vec<PathBuf>,
    pub moved: usize,
    pub failed: usize,
    pub relinked: Option<usize>,
    pub undo_log: Option<PathBuf>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShootOut {
    pub from: PathBuf,
    pub to: PathBuf,
    pub files: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct MoveOut {
    pub from: PathBuf,
    pub to: PathBuf,
}

#[allow(clippy::too_many_arguments)]
pub fn run_merge(
    scan: Vec<PathBuf>,
    mut dumps: Vec<PathBuf>,
    named: Vec<PathBuf>,
    export_folders: Vec<PathBuf>,
    library: Option<PathBuf>,
    exports: Option<PathBuf>,
    lightroom: Option<PathBuf>,
    undo: Option<PathBuf>,
    verbose: bool,
    dry_run: bool,
    yes: bool,
) -> Result<()> {
    use siftshot::merge;
    if let Some(log) = undo {
        out::confirm(&format!("Move every file in {} back and restore the Lightroom catalog?", log.display()), yes)?;
        let (n, errors) = merge::undo(&log)?;
        say!("Moved {n} files back.");
        for (p, e) in &errors {
            eprintln!("  FAILED {}: {e}", p.display());
        }
        if out::json() {
            let mo = MergeOut { undo: Some(UndoOut { moved_back: n, failed: failed(&errors) }), ..MergeOut::default() };
            out::emit("merge", &mo)?;
        }
        if !errors.is_empty() {
            return Err(fail(Code::PartlyFailed, format!("{} files couldn't be moved back", errors.len())));
        }
        return Ok(());
    }
    let library = library
        .or_else(|| scan.first().map(|s| s.join("Library")))
        .ok_or_else(|| fail(Code::NoLibrary, "give --library (or --scan so it defaults to <scan>\\Library)"))?;
    let exports = exports.unwrap_or_else(|| library.parent().unwrap_or(&library).join("Exports"));
    let found = merge::find_dumps(&scan, &[library.clone(), exports.clone()]);
    for d in found {
        if !dumps.contains(&d) {
            dumps.push(d);
        }
    }
    // Same-drive dumps first: those move by rename, and copies elsewhere become the duplicates.
    let drive = |p: &PathBuf| p.components().next().map(|c| c.as_os_str().to_owned());
    let lib_drive = drive(&library);
    // Library drive first (renames; their copies elsewhere become the duplicates), camera order within.
    dumps.sort_by_key(|d| {
        let n = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let num: u32 = n.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(u32::MAX);
        (drive(d) != lib_drive, d.parent().map(PathBuf::from), num, n)
    });
    say!("Library:  {}\nExports:  {}", library.display(), exports.display());
    say!("Dumps ({}):", dumps.len());
    for d in &dumps {
        say!("  {}", d.display());
    }
    for n in &named {
        say!("  named:   {}", n.display());
    }
    for e in &export_folders {
        say!("  exports: {}", e.display());
    }
    let settings = Settings::load();
    let o = merge::MergeOptions::new(library.clone(), exports.clone(), &settings);
    say!("Reading files…");
    let plan = merge::plan_merge_named(&dumps, &named, &export_folders, &o)?;
    let gb = |b: u64| human_bytes(b);
    let dup_bytes = plan.duplicate_bytes(); // exact copies only: twins held beside them may be the only copy
    let mut days: Vec<String> = plan.originals.copies.iter().filter_map(|c| c.target.parent().map(|p| p.display().to_string())).collect();
    days.sort();
    days.dedup();
    let cross: u64 = plan.originals.copies.iter().filter(|c| drive(&c.item.path) != lib_drive).map(|c| c.item.size).sum();
    say!();
    say!("Originals → library:   {} files, {} into {} day folders", plan.originals.copies.len(), gb(plan.original_bytes()), days.len());
    if cross > 0 {
        say!(
            "    {} of that comes from other drives (copied, verified, then removed); {} free on the library drive",
            gb(cross),
            siftshot::plan::free_space(&library).map(gb).unwrap_or("?".into())
        );
    }
    say!("Exports → exports:     {} files, {}", plan.exports.len(), gb(plan.export_bytes()));
    let held = plan.duplicates.len() - plan.exact_duplicates().count();
    say!("Duplicates left as is: {} files, {}", plan.exact_duplicates().count(), gb(dup_bytes));
    if held > 0 {
        say!("    + {held} JPEG/.xmp twins staying beside their duplicate RAWs (not duplicates themselves)");
    }
    if !plan.already_imported.is_empty() {
        say!("Already organised:     {} files (the library has them), left as is", plan.already_imported.len());
    }
    say!("Videos left as is:     {} files", plan.left.len());
    let mut mo = MergeOut {
        library: Some(library.clone()),
        exports: Some(exports.clone()),
        dumps: dumps.clone(),
        dry_run,
        originals: plan.originals.copies.len(),
        original_bytes: plan.original_bytes(),
        days: days.clone(),
        export_files: plan.exports.len(),
        export_bytes: plan.export_bytes(),
        duplicates: plan.exact_duplicates().count(),
        already_organised: plan.already_imported.len(),
        videos_left: plan.left.len(),
        moves: plan
            .originals
            .copies
            .iter()
            .map(|c| (c.item.path.clone(), c.target.clone()))
            .chain(plan.exports.iter().cloned())
            .map(|(from, to)| super::import::CopyOut { bytes: std::fs::metadata(&from).map(|m| m.len()).unwrap_or(0), from, to })
            .collect(),
        ..MergeOut::default()
    };
    if let Some(c) = &lightroom {
        let cat = siftshot::lightroom::Catalog::open_read_only(c)?;
        let tracked = plan.originals.copies.iter().filter(|x| cat.contains(&x.item.path)).count()
            + plan.exports.iter().filter(|(f, _)| cat.contains(f)).count();
        let dup_tracked = plan.duplicates.iter().filter(|(f, _)| cat.contains(f)).count();
        say!(
            "Lightroom ({} photos): {} of the moving files are in it and will be relinked{}",
            cat.file_count(),
            tracked,
            if dup_tracked > 0 { format!("; {dup_tracked} duplicates it tracks stay where they are") } else { String::new() }
        );
        mo.lightroom_tracked = Some(tracked);
        if siftshot::lightroom::lock_file(c).exists() {
            say!("    Lightroom is open right now: quit it before running the merge.");
        }
    }
    if (verbose || dry_run) && !out::json() {
        let show = if verbose { usize::MAX } else { 12 };
        say!("\nSample of planned moves:");
        for c in plan.originals.copies.iter().take(show) {
            say!("  {} → {}", c.item.path.display(), c.target.display());
        }
        for (f, t) in plan.exports.iter().take(show) {
            say!("  {} → {}", f.display(), t.display());
        }
    }
    if dry_run {
        say!("\n(dry run: nothing changed)");
        if out::json() {
            out::emit("merge", &mo)?;
        }
        return Ok(());
    }
    out::confirm("Run the merge?", yes)?;
    let progress = std::sync::Arc::new(Progress::default());
    let p2 = progress.clone();
    let lr = lightroom.clone();
    let worker = std::thread::spawn(move || merge::execute(plan, &o, lr.as_deref(), &p2));
    while !worker.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        out::progress(&format!(
            "  {}/{} originals, {}",
            progress.files_done.load(Ordering::Relaxed),
            progress.files_total.load(Ordering::Relaxed),
            human_bytes(progress.bytes_done.load(Ordering::Relaxed))
        ));
    }
    out::end_progress();
    let Ok(out) = worker.join() else { bail!("tidying stopped with an internal error (see above)") };
    let out = out?;
    say!("Moved {} originals and {} exports.", out.moved, out.exports_moved);
    if let Some(r) = &out.relink {
        say!(
            "Lightroom: relinked {} photos ({} new folders). Catalog backup: {}",
            r.relinked,
            r.new_folders,
            r.backup.as_ref().map(|b| b.display().to_string()).unwrap_or_default()
        );
    }
    say!("Undo log: {}", out.log.display());
    for (p, e) in out.errors.iter().take(20) {
        eprintln!("  FAILED {}: {e}", p.display());
    }
    mo.result = Some(MergeResult {
        moved: out.moved,
        exports_moved: out.exports_moved,
        relinked: out.relink.as_ref().map(|r| r.relinked),
        catalog_backup: out.relink.as_ref().and_then(|r| r.backup.clone()),
        undo_log: out.log.clone(),
        failed: failed(&out.errors),
    });
    if crate::cli::out::json() {
        crate::cli::out::emit("merge", &mo)?;
    }
    if !out.errors.is_empty() {
        return Err(fail(Code::PartlyFailed, format!("{} files failed; they were left where they were", out.errors.len())));
    }
    Ok(())
}

pub fn run_exports_reorg(
    exports: &std::path::Path,
    library: &std::path::Path,
    name_days: bool,
    lightroom: Option<&std::path::Path>,
    verbose: bool,
    dry_run: bool,
    yes: bool,
) -> Result<()> {
    use std::collections::HashMap;
    say!("Matching exports to originals…");
    let idx = siftshot::picks::index_originals(library);
    let all_picks = siftshot::picks::match_exports(exports, &idx);
    let originals: HashMap<PathBuf, PathBuf> = all_picks.iter().filter_map(|p| Some((p.export.clone(), p.original.clone()?))).collect();
    let settings = Settings::load();
    let plan = siftshot::exports::plan(exports, name_days.then_some(library), &originals, settings.day_starts_at_hour);
    say!("\n{} shoots → {}\\{{year}}\\{{date}} {{name}}", plan.shoots.len(), exports.display());
    for sh in &plan.shoots {
        say!(
            "  {:55} → {}  ({} files{})",
            sh.from.display().to_string(),
            sh.to.display(),
            sh.files,
            if sh.date == chrono::NaiveDate::MIN { ", no shot dates" } else { "" }
        );
    }
    let loose = plan.moves.len() - plan.shoots.iter().map(|s| s.files).sum::<usize>();
    say!("Loose exports filed by shot date: {loose}");
    say!("Left where they are (no date / not photos): {}", plan.left.len());
    if verbose && !out::json() {
        for l in &plan.left {
            say!("    {}", l.display());
        }
    }
    if name_days {
        say!("Library days named after their shoot: {}", plan.day_renames.len());
        for (f, t) in plan.day_renames.iter().take(if verbose { usize::MAX } else { 15 }) {
            say!("  {} → {}", siftshot::util::name(f), siftshot::util::name(t));
        }
    }
    if name_days && !plan.ambiguous_days.is_empty() {
        say!("Days exported to several shoots, left unnamed: {}", plan.ambiguous_days.len());
        for (d, n) in plan.ambiguous_days.iter().take(if verbose { usize::MAX } else { 8 }) {
            say!("  {d}: {}", n.join(" / "));
        }
    }
    let mut o = ReorgOut {
        dry_run,
        shoots: plan
            .shoots
            .iter()
            .map(|sh| ShootOut { from: exports.join(&sh.from), to: sh.to.clone(), files: sh.files })
            .collect(),
        moves: plan.moves.iter().map(|(f, t)| MoveOut { from: f.clone(), to: t.clone() }).collect(),
        day_renames: plan.day_renames.iter().map(|(f, t)| MoveOut { from: f.clone(), to: t.clone() }).collect(),
        left: plan.left.clone(),
        moved: 0,
        failed: 0,
        relinked: None,
        undo_log: None,
    };
    if dry_run {
        say!("\n(dry run: nothing changed)");
        if out::json() {
            out::emit("exports-reorg", &o)?;
        }
        return Ok(());
    }
    if let Some(c) = lightroom
        && siftshot::lightroom::lock_file(c).exists()
    {
        return Err(fail_hint(Code::CatalogOpen, "Lightroom has the catalog open.", "Quit Lightroom, then run it again."));
    }
    out::confirm("Run it?", yes)?;
    // Record export → original before anything moves (and keep it current after).
    siftshot::picks::save_record(library, &all_picks)?;
    let backup = lightroom.map(siftshot::lightroom::backup).transpose()?;
    let state = library.join(siftshot::library::STATE_DIR);
    std::fs::create_dir_all(&state)?;
    let log_path = state.join(format!("exports-reorg-{}.tsv", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    let mut log = std::io::BufWriter::new(std::fs::File::create(&log_path)?);
    use std::io::Write as _;
    writeln!(log, "# siftshot exports re-org. Undo with: siftshot merge --undo \"{}\"", log_path.display())?;
    if let (Some(c), Some(b)) = (lightroom, &backup) {
        writeln!(log, "# catalog\t{}\t{}", c.display(), b.display())?;
    }
    let mut moves = vec![];
    let mut errors = 0;
    for (f, t) in &plan.moves {
        match siftshot::merge::move_file(f, t, true) {
            Ok(()) => {
                writeln!(log, "{}\t{}", f.display(), t.display())?;
                moves.push((f.clone(), t.clone()));
            }
            Err(e) => {
                errors += 1;
                eprintln!("  FAILED {}: {e:#}", f.display());
            }
        }
    }
    // Day renames: move the folder, record each file for Lightroom and undo; every per-photo
    // store follows through the registry (`photo_state`).
    for (from, to) in &plan.day_renames {
        if to.exists() {
            continue;
        }
        let files: Vec<PathBuf> =
            walkdir::WalkDir::new(from).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
        std::fs::rename(from, to)?;
        for f in files {
            let t = to.join(siftshot::util::rel(&f, from));
            writeln!(log, "{}\t{}", f.display(), t.display())?;
            moves.push((f, t));
        }
        let rel = |p: &std::path::Path| siftshot::relpath::RelPath::from_abs(library, p);
        // The folder has moved: a store that can't follow is reported, and the rest still follow.
        if let (Some(f), Some(t)) = (rel(from), rel(to)) {
            for e in siftshot::photo_state::rekey(library, &siftshot::photo_state::Moves::folder(f, t)) {
                eprintln!("  warning: siftshot's records didn't follow to {}: {e}", to.display());
            }
        }
    }
    siftshot::picks::update_record(library, &moves)?;
    log.flush()?;
    drop(log);
    for sh in &plan.shoots {
        // Remove the now-empty old shoot folders (only if empty).
        let old = exports.join(&sh.from);
        let mut dirs: Vec<PathBuf> =
            walkdir::WalkDir::new(&old).into_iter().flatten().filter(|e| e.file_type().is_dir()).map(|e| e.into_path()).collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for d in dirs {
            let _ = std::fs::remove_dir(d);
        }
    }
    if let (Some(c), Some(backup)) = (lightroom, &backup) {
        let mut cat = siftshot::lightroom::Catalog::open_for_relink(c)?;
        let r = siftshot::lightroom::relink(&mut cat, &moves, &[library.to_path_buf(), exports.to_path_buf()])?;
        say!("Lightroom: relinked {} photos. Backup: {}", r.relinked, backup.display());
        o.relinked = Some(r.relinked);
    }
    say!("Moved {} files; {} failed. Undo log: {}", moves.len(), errors, log_path.display());
    o.moved = moves.len();
    o.failed = errors;
    o.undo_log = Some(log_path.clone());
    if out::json() {
        out::emit("exports-reorg", &o)?;
    }
    if errors > 0 {
        return Err(fail(Code::PartlyFailed, format!("{errors} files failed; they were left where they were")));
    }
    Ok(())
}
