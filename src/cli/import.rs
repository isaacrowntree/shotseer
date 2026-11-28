//! Importing cards and folders, and waiting for cards (`import`, `organize`, `watch`).

use crate::*;

pub fn run_import(source: Option<PathBuf>, o: Overrides, dry_run: bool, yes: bool, mode: Mode, recursive: bool) -> Result<()> {
    let source = match source {
        Some(s) => s,
        None => match card::find_cards().as_slice() {
            [one] => one.clone(),
            [] => bail!("no camera card found — insert one or pass a folder"),
            many => bail!("several cards found, pick one: {many:?}"),
        },
    };
    let mut settings = Settings::load();
    o.apply(&mut settings);
    let items = card::scan_with(&source, recursive);
    let has = |video: bool| items.iter().any(|i| i.kind.is_video() == video);
    // First run: ask for any missing destination the card actually needs.
    if has(false) && settings.photos.enabled && settings.photos.dest.is_none() && !o.no_photos {
        settings.photos.dest = ask_path("Where should PHOTOS go?");
        settings.photos.enabled = settings.photos.dest.is_some();
    }
    if has(true) && settings.videos.enabled && settings.videos.dest.is_none() && !o.no_videos {
        settings.videos.dest = ask_path("Where should VIDEOS go? (usually a different drive)");
        settings.videos.enabled = settings.videos.dest.is_some();
    }
    let mut opts = PlanOptions::from_settings(&settings);
    opts.mode = mode;
    o.one_off(&mut opts);
    println!("Scanning {} …", source.display());
    let plan = plan::build_from_items(&source, items, &opts)?;
    println!("{}", plan.describe());
    if dry_run {
        for c in plan.copies.iter().take(20) {
            println!("  {} → {}", c.item.path.display(), c.target.display());
        }
        if plan.copies.len() > 20 {
            println!("  … and {} more", plan.copies.len() - 20);
        }
        let dups = plan.skipped.iter().filter(|(_, s)| matches!(s, plan::Skip::Duplicate(_))).count();
        println!("(dry run — nothing changed; {dups} duplicates already in library)");
        return Ok(());
    }
    if mode == Mode::Copy {
        settings.save()?; // remember destinations / preset only for real card imports
    }
    if plan.copies.is_empty() {
        println!("Nothing new to import.");
        return Ok(());
    }
    if !plan.fits() {
        bail!("not enough free space — see above");
    }
    let verb = if mode == Mode::Move { "Move" } else { "Import" };
    if !yes && settings.confirm && !ask(&format!("{verb} {} files?", plan.copies.len())) {
        return Ok(());
    }
    let progress = std::sync::Arc::new(Progress::default());
    let p2 = progress.clone();
    let worker = std::thread::spawn(move || plan::execute(plan, &p2));
    while !worker.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(500));
        print!(
            "\r  {}/{} files, {} / {}   ",
            progress.files_done.load(Ordering::Relaxed),
            progress.files_total.load(Ordering::Relaxed),
            human_bytes(progress.bytes_done.load(Ordering::Relaxed)),
            human_bytes(progress.bytes_total.load(Ordering::Relaxed)),
        );
        std::io::stdout().flush().ok();
    }
    let Ok(out) = worker.join() else { bail!("the import stopped with an internal error (see above)") };
    println!("\nDone: {} files, {}.", out.copied, human_bytes(out.bytes));
    for (p, e) in &out.errors {
        eprintln!("  FAILED {}: {e}", p.display());
    }
    if !out.errors.is_empty() {
        bail!("{} files failed (re-run to retry just those)", out.errors.len());
    }
    Ok(())
}

pub fn watch() -> Result<()> {
    println!("Waiting for a camera card… (Ctrl+C to stop)");
    let mut seen: Vec<PathBuf> = card::find_cards();
    if !seen.is_empty() {
        println!("Already inserted: {seen:?} — re-insert, or run `siftshot import`.");
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let now = card::find_cards();
        for c in now.iter().filter(|c| !seen.contains(c)) {
            println!("\nCard at {}", c.display());
            if let Err(e) = run_import(Some(c.clone()), Overrides::default(), false, false, Mode::Copy, true) {
                eprintln!("error: {e:#}");
            }
            println!("\nWaiting for a camera card…");
        }
        seen = now;
    }
}
