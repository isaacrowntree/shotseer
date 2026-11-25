//! Old dumps and exports (`merge`, `exports-reorg`).

use crate::*;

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
        if !yes && !ask(&format!("Move every file in {} back and restore the Lightroom catalog?", log.display())) {
            return Ok(());
        }
        let (n, errors) = merge::undo(&log)?;
        println!("Moved {n} files back.");
        for (p, e) in &errors {
            eprintln!("  FAILED {}: {e}", p.display());
        }
        return Ok(());
    }
    let library = library
        .or_else(|| scan.first().map(|s| s.join("Library")))
        .ok_or_else(|| anyhow::anyhow!("give --library (or --scan so it defaults to <scan>\\Library)"))?;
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
    println!("Library:  {}\nExports:  {}", library.display(), exports.display());
    println!("Dumps ({}):", dumps.len());
    for d in &dumps {
        println!("  {}", d.display());
    }
    for n in &named {
        println!("  named:   {}", n.display());
    }
    for e in &export_folders {
        println!("  exports: {}", e.display());
    }
    let settings = Settings::load();
    let o = merge::MergeOptions::new(library.clone(), exports.clone(), &settings);
    println!("Reading files…");
    let plan = merge::plan_merge_named(&dumps, &named, &export_folders, &o)?;
    let gb = |b: u64| human_bytes(b);
    let dup_bytes = plan.duplicate_bytes(); // exact copies only: twins held beside them may be the only copy
    let mut days: Vec<String> = plan.originals.copies.iter().filter_map(|c| c.target.parent().map(|p| p.display().to_string())).collect();
    days.sort();
    days.dedup();
    let cross: u64 = plan.originals.copies.iter().filter(|c| drive(&c.item.path) != lib_drive).map(|c| c.item.size).sum();
    println!();
    println!("Originals → library:   {} files, {} into {} day folders", plan.originals.copies.len(), gb(plan.original_bytes()), days.len());
    if cross > 0 {
        println!(
            "    {} of that comes from other drives (copied, verified, then removed); {} free on the library drive",
            gb(cross),
            siftshot::plan::free_space(&library).map(gb).unwrap_or("?".into())
        );
    }
    println!("Exports → exports:     {} files, {}", plan.exports.len(), gb(plan.export_bytes()));
    let held = plan.duplicates.len() - plan.exact_duplicates().count();
    println!("Duplicates left as is: {} files, {}", plan.exact_duplicates().count(), gb(dup_bytes));
    if held > 0 {
        println!("    + {held} JPEG/.xmp twins staying beside their duplicate RAWs (not duplicates themselves)");
    }
    if !plan.already_imported.is_empty() {
        println!("Already organised:     {} files (the library has them), left as is", plan.already_imported.len());
    }
    println!("Videos left as is:     {} files", plan.left.len());
    if let Some(c) = &lightroom {
        let cat = siftshot::lightroom::Catalog::open_read_only(c)?;
        let tracked = plan.originals.copies.iter().filter(|x| cat.contains(&x.item.path)).count()
            + plan.exports.iter().filter(|(f, _)| cat.contains(f)).count();
        let dup_tracked = plan.duplicates.iter().filter(|(f, _)| cat.contains(f)).count();
        println!(
            "Lightroom ({} photos): {} of the moving files are in it and will be relinked{}",
            cat.file_count(),
            tracked,
            if dup_tracked > 0 { format!("; {dup_tracked} duplicates it tracks stay where they are") } else { String::new() }
        );
        if siftshot::lightroom::lock_file(c).exists() {
            println!("    Lightroom is open right now: quit it before running the merge.");
        }
    }
    if verbose || dry_run {
        let show = if verbose { usize::MAX } else { 12 };
        println!("\nSample of planned moves:");
        for c in plan.originals.copies.iter().take(show) {
            println!("  {} → {}", c.item.path.display(), c.target.display());
        }
        for (f, t) in plan.exports.iter().take(show) {
            println!("  {} → {}", f.display(), t.display());
        }
    }
    if dry_run {
        println!("\n(dry run: nothing changed)");
        return Ok(());
    }
    if !yes && !ask("Run the merge?") {
        return Ok(());
    }
    let progress = std::sync::Arc::new(Progress::default());
    let p2 = progress.clone();
    let lr = lightroom.clone();
    let worker = std::thread::spawn(move || merge::execute(plan, &o, lr.as_deref(), &p2));
    while !worker.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        print!(
            "\r  {}/{} originals, {}   ",
            progress.files_done.load(Ordering::Relaxed),
            progress.files_total.load(Ordering::Relaxed),
            human_bytes(progress.bytes_done.load(Ordering::Relaxed))
        );
        std::io::stdout().flush().ok();
    }
    let out = worker.join().unwrap()?;
    println!("\nMoved {} originals and {} exports.", out.moved, out.exports_moved);
    if let Some(r) = &out.relink {
        println!(
            "Lightroom: relinked {} photos ({} new folders). Catalog backup: {}",
            r.relinked,
            r.new_folders,
            r.backup.as_ref().map(|b| b.display().to_string()).unwrap_or_default()
        );
    }
    println!("Undo log: {}", out.log.display());
    for (p, e) in out.errors.iter().take(20) {
        eprintln!("  FAILED {}: {e}", p.display());
    }
    if !out.errors.is_empty() {
        bail!("{} files failed; they were left where they were", out.errors.len());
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
    println!("Matching exports to originals…");
    let idx = siftshot::picks::index_originals(library);
    let all_picks = siftshot::picks::match_exports(exports, &idx);
    let originals: HashMap<PathBuf, PathBuf> = all_picks.iter().filter_map(|p| Some((p.export.clone(), p.original.clone()?))).collect();
    let settings = Settings::load();
    let plan = siftshot::exports::plan(exports, name_days.then_some(library), &originals, settings.day_starts_at_hour);
    println!("\n{} shoots → {}\\{{year}}\\{{date}} {{name}}", plan.shoots.len(), exports.display());
    for sh in &plan.shoots {
        println!(
            "  {:55} → {}  ({} files{})",
            sh.from.display().to_string(),
            sh.to.display(),
            sh.files,
            if sh.date == chrono::NaiveDate::MIN { ", no shot dates" } else { "" }
        );
    }
    let loose = plan.moves.len() - plan.shoots.iter().map(|s| s.files).sum::<usize>();
    println!("Loose exports filed by shot date: {loose}");
    println!("Left where they are (no date / not photos): {}", plan.left.len());
    if verbose {
        for l in &plan.left {
            println!("    {}", l.display());
        }
    }
    if name_days {
        println!("Library days named after their shoot: {}", plan.day_renames.len());
        for (f, t) in plan.day_renames.iter().take(if verbose { usize::MAX } else { 15 }) {
            println!("  {} → {}", f.file_name().unwrap().to_string_lossy(), t.file_name().unwrap().to_string_lossy());
        }
    }
    if name_days && !plan.ambiguous_days.is_empty() {
        println!("Days exported to several shoots, left unnamed: {}", plan.ambiguous_days.len());
        for (d, n) in plan.ambiguous_days.iter().take(if verbose { usize::MAX } else { 8 }) {
            println!("  {d}: {}", n.join(" / "));
        }
    }
    if dry_run {
        println!("\n(dry run: nothing changed)");
        return Ok(());
    }
    if let Some(c) = lightroom
        && siftshot::lightroom::lock_file(c).exists()
    {
        bail!("Lightroom is open. Quit it first.");
    }
    if !yes && !ask("Run it?") {
        return Ok(());
    }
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
    // Day renames: move the folder, record each file for Lightroom and undo, keep siftshot's indexes.
    let store = siftshot::ml::Store::open(library).ok();
    // Per-photo records keyed by library path: flags, ratings, labels, edits.
    let mut records: Vec<(PathBuf, serde_json::Map<String, serde_json::Value>)> = siftshot::library::PER_PHOTO
        .iter()
        .map(|n| state.join(n))
        .chain([siftshot::develop::edits_path(library)])
        .filter_map(|p| Some((p.clone(), serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?)))
        .collect();
    for (from, to) in &plan.day_renames {
        if to.exists() {
            continue;
        }
        let files: Vec<PathBuf> =
            walkdir::WalkDir::new(from).into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.into_path()).collect();
        std::fs::rename(from, to)?;
        let rel = |p: &std::path::Path| p.strip_prefix(library).unwrap().to_string_lossy().replace('\\', "/");
        for f in files {
            let t = to.join(f.strip_prefix(from).unwrap());
            writeln!(log, "{}\t{}", f.display(), t.display())?;
            for (_, map) in &mut records {
                if let Some(v) = map.remove(&rel(&f)) {
                    map.insert(rel(&t), v);
                }
            }
            moves.push((f, t));
        }
        // The folder has moved: a failed AI index update (re-embedded later) must not stop the
        // flags and other records, and the export record, from following it.
        if let Some(st) = &store
            && let Err(e) = st.rename_prefix(&rel(from), &rel(to))
        {
            eprintln!("  warning: AI index not updated for {}: {e:#}", to.display());
        }
    }
    for (p, map) in &records {
        std::fs::write(p, serde_json::to_vec_pretty(map)?)?;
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
    if let Some(c) = lightroom {
        let mut cat = siftshot::lightroom::Catalog::open_for_relink(c)?;
        let r = siftshot::lightroom::relink(&mut cat, &moves, &[library.to_path_buf(), exports.to_path_buf()])?;
        println!("Lightroom: relinked {} photos. Backup: {}", r.relinked, backup.unwrap().display());
    }
    println!("Moved {} files; {} failed. Undo log: {}", moves.len(), errors, log_path.display());
    Ok(())
}
