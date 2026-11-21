//! `siftshot` command line. The desktop app (tray, import view, library) is
//! the `Siftshot` binary in `app/`.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use siftshot::plan::{self, Mode, PlanOptions, Progress, human_bytes};
use siftshot::{Settings, card};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

#[derive(Parser)]
#[command(name = "siftshot", version, about = "Idempotent camera-card importer: photos and videos into dated folders, never twice.")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Import a card (auto-detected if SOURCE is omitted) or any folder.
    Import {
        source: Option<PathBuf>,
        #[command(flatten)]
        o: Overrides,
        /// Show what would happen; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Move an existing folder (e.g. an old DCIM dump) into the dated library layout.
    /// Duplicates already in the library are left where they are and reported.
    Organize {
        source: PathBuf,
        /// Also take files from subfolders (off by default so curated folders stay put).
        #[arg(long)]
        recursive: bool,
        #[command(flatten)]
        o: Overrides,
        #[arg(long, short = 'n')]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Merge old camera dumps (100MSDCF, DCIM…) into the library, exports beside it,
    /// keeping a Lightroom Classic catalog pointing at everything that moves.
    Merge {
        /// Search these folders for camera dumps (e.g. --scan D:\Photos --scan F:\Photos).
        #[arg(long = "scan", value_name = "DIR")]
        scan: Vec<PathBuf>,
        /// Add a specific dump folder.
        #[arg(long = "dump", value_name = "DIR")]
        dumps: Vec<PathBuf>,
        /// Folders of originals that aren't camera dumps (e.g. phone shots in "Keisha");
        /// their day folders keep the folder's name.
        #[arg(long = "named", value_name = "DIR")]
        named: Vec<PathBuf>,
        /// Folders of exports to move under the exports folder as they are.
        #[arg(long = "exports-from", value_name = "DIR")]
        export_folders: Vec<PathBuf>,
        /// Library for originals (default: <first --scan>\Library).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Folder for exports (default: next to the library, \Exports).
        #[arg(long)]
        exports: Option<PathBuf>,
        /// Lightroom Classic catalog (.lrcat) to keep in sync.
        #[arg(long, value_name = "LRCAT")]
        lightroom: Option<PathBuf>,
        /// Undo a merge using its log.
        #[arg(long, value_name = "LOG")]
        undo: Option<PathBuf>,
        /// List every planned move.
        #[arg(long)]
        verbose: bool,
        #[arg(long, short = 'n')]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Find stacks (bursts, brackets), blurry frames and misfires in a folder; suggest picks.
    Cull {
        dir: PathBuf,
        /// Print the full report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Trace exports back to their originals (your picks) and report per shoot / per day.
    Picks {
        #[arg(long)]
        library: PathBuf,
        #[arg(long)]
        exports: PathBuf,
        /// Write the full match list as JSON to this file.
        #[arg(long)]
        json: Option<PathBuf>,
    },
    /// Local AI: embed the library (SigLIP 2), learn your taste from your exports and flags, tag photos.
    Index {
        library: PathBuf,
        /// Exports folder: your exported photos are your picks.
        #[arg(long)]
        exports: Option<PathBuf>,
        /// Embed at most this many new shots this run.
        #[arg(long)]
        limit: Option<usize>,
        /// Print tags for these files afterwards.
        #[arg(long = "tag", value_name = "FILE")]
        tag: Vec<PathBuf>,
    },
    /// File exports as {year}/{date} {Shoot}/… (dates from the photos) and optionally name
    /// library days after the shoots exported from them. Lightroom is kept in sync.
    ExportsReorg {
        #[arg(long)]
        exports: PathBuf,
        #[arg(long)]
        library: PathBuf,
        /// Also rename unnamed library day folders after their shoot ("2025-06-06 Afro Kiz Festival").
        #[arg(long)]
        name_days: bool,
        #[arg(long, value_name = "LRCAT")]
        lightroom: Option<PathBuf>,
        #[arg(long)]
        verbose: bool,
        #[arg(long, short = 'n')]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Wait for a camera card in the terminal and offer to import it (what the tray does).
    Watch,
    /// Show the saved presets and where they live.
    Config,
    /// Main library ⇄ travel machine over the home network (see `siftshot sync --help`).
    Sync {
        #[command(subcommand)]
        cmd: SyncCmd,
    },
    /// Check for (and with --install, fetch) the latest ffmpeg, AI runtime (CUDA on NVIDIA) and AI model.
    Components {
        #[arg(long)]
        install: bool,
    },
    /// Show what siftshot reads from files: kind, shot time and where it came from.
    Info { files: Vec<PathBuf> },
}

/// Per-run overrides. Destination and on/off choices are remembered for next time.
#[derive(Subcommand)]
enum SyncCmd {
    /// Show this computer's role, its main library / travel machines, and main libraries on the network.
    Status,
    /// Make this computer the main library (others send to it) or a travel machine, or neither.
    Role { role: String },
    /// Main library: serve travel machines (and show a pairing code) until Ctrl+C.
    Serve,
    /// Travel machine: pair with a main library using the code it shows. ADDR is host:port, or blank to find it.
    Pair { code: String, addr: Option<String> },
    /// Travel machine: send everything new to the main library, then (if you say so) free the space.
    Push {
        /// Free this machine's copies once verified: "free", "recent" (keep 30 days) or "keep".
        #[arg(long, default_value = "ask")]
        then: String,
    },
}

#[derive(clap::Args, Default)]
struct Overrides {
    /// Photo library folder.
    #[arg(long, value_name = "DIR")]
    photos: Option<PathBuf>,
    /// Video library folder.
    #[arg(long, value_name = "DIR")]
    videos: Option<PathBuf>,
    /// Skip photos this time.
    #[arg(long)]
    no_photos: bool,
    /// Skip videos this time.
    #[arg(long)]
    no_videos: bool,
    /// RAW only: leave camera JPEGs that have a RAW twin (remembered).
    #[arg(long, conflicts_with = "jpeg")]
    raw_only: bool,
    /// Keep camera JPEGs next to RAWs (remembered).
    #[arg(long)]
    jpeg: bool,
    /// Don't copy Sony video XML sidecars (remembered).
    #[arg(long)]
    no_sidecars: bool,
    /// Name the new video day folders after the event, e.g. "Grace City Church Baptisms - Malabar Beach"
    /// → 2026/2026-11-21 Grace City Church Baptisms - Malabar Beach. Prefix "YYYY-MM-DD=" to name one
    /// day only (repeatable). Photos keep plain dated folders.
    #[arg(long = "video-event", value_name = "[DATE=]NAME")]
    video_events: Vec<String>,
}

impl Overrides {
    fn apply(&self, s: &mut Settings) {
        if let Some(p) = &self.photos {
            s.photos.dest = Some(p.clone());
            s.photos.enabled = true;
        }
        if let Some(v) = &self.videos {
            s.videos.dest = Some(v.clone());
            s.videos.enabled = true;
        }
        if self.raw_only {
            s.photos.keep_companions = false;
        }
        if self.jpeg {
            s.photos.keep_companions = true;
        }
        if self.no_sidecars {
            s.videos.keep_companions = false;
        }
    }
    /// One-off switches that are not remembered.
    fn one_off(&self, o: &mut PlanOptions) {
        if self.no_photos {
            o.photos = None;
        }
        if self.no_videos {
            o.videos = None;
        }
        for e in &self.video_events {
            let (day, name) = match e.split_once('=') {
                Some((d, n)) if chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").is_ok() => (d.trim().to_string(), n),
                _ => ("*".to_string(), e.as_str()),
            };
            o.video_names.insert(day, name.trim().to_string());
        }
    }
}

fn main() {
    let cli = Cli::parse();
    let r = match cli.cmd {
        None => watch(),
        Some(Cmd::Watch) => watch(),
        Some(Cmd::Components { install }) => components(install),
        Some(Cmd::Sync { cmd }) => sync_cmd(cmd),
        Some(Cmd::Config) => {
            println!("{}\n{}", Settings::path().display(), serde_json::to_string_pretty(&Settings::load()).unwrap());
            Ok(())
        }
        Some(Cmd::Info { files }) => {
            for f in files {
                match siftshot::media::Item::from_path(&f) {
                    Some(i) => println!(
                        "{}: {:?} {} ({}) {}",
                        f.display(),
                        i.kind,
                        i.taken,
                        if i.taken_exact { "metadata" } else { "file time" },
                        human_bytes(i.size)
                    ),
                    None => println!("{}: not a media file", f.display()),
                }
                if let Some(m) = siftshot::media::read_meta(&f) {
                    println!("    {m:?}");
                }
                match siftshot::preview::embedded(&f, 0) {
                    Some(siftshot::preview::Preview::Jpeg(b)) => println!("    preview: JPEG {} KB", b.len() / 1024),
                    Some(siftshot::preview::Preview::Jxl(b)) => println!("    preview: JPEG XL {} KB", b.len() / 1024),
                    Some(siftshot::preview::Preview::Rgb { width, height, .. }) => println!("    preview: RGB {width}x{height}"),
                    None => {}
                }
            }
            Ok(())
        }
        Some(Cmd::Merge { scan, dumps, named, export_folders, library, exports, lightroom, undo, verbose, dry_run, yes }) => {
            run_merge(scan, dumps, named, export_folders, library, exports, lightroom, undo, verbose, dry_run, yes)
        }
        Some(Cmd::Cull { dir, json }) => run_cull(&dir, json),
        Some(Cmd::ExportsReorg { exports, library, name_days, lightroom, verbose, dry_run, yes }) => {
            run_exports_reorg(&exports, &library, name_days, lightroom.as_deref(), verbose, dry_run, yes)
        }
        Some(Cmd::Index { library, exports, limit, tag }) => (|| -> Result<()> {
            use siftshot::ml;
            if !ml::available() {
                bail!("local AI models are not installed in {}", ml::models_dir().display());
            }
            let t = std::time::Instant::now();
            let (n, backend) = ml::index_library(&library, limit, |d, total| {
                if d % 256 < 16 || d == total {
                    print!("\r  embedded {d}/{total}   ");
                    std::io::stdout().flush().ok();
                }
            })?;
            let secs = t.elapsed().as_secs_f32();
            println!("\nEmbedded {n} shots on {} in {:.0}s ({:.1}/s)", backend.name, secs, n as f32 / secs.max(0.001));
            if let Some(ex) = exports {
                let idx = siftshot::picks::index_originals(&library);
                let picked: std::collections::HashSet<PathBuf> =
                    siftshot::picks::match_exports(&ex, &idx).into_iter().filter_map(|p| p.original).collect();
                let (m, prec, base) = ml::train_taste(&library, &picked)?;
                println!(
                    "Taste model: {} shots, {} picks. Held-out days: {:.0}% of its top suggestions were your picks (random {:.0}%).",
                    m.trained_on,
                    m.picks,
                    100.0 * prec,
                    100.0 * base
                );
            }
            if !tag.is_empty() {
                let tagger = ml::Tagger::load()?;
                let mut emb = ml::Embedder::load()?;
                for (p, v) in tag.iter().zip(emb.embed(&tag)?) {
                    let tags: Vec<String> = v
                        .map(|v| tagger.describe(&v).into_iter().map(|t| format!("{} {:.1}%", t.tag, 100.0 * t.p)).collect())
                        .unwrap_or_default();
                    println!("  {}: {}", p.display(), tags.join(", "));
                }
            }
            Ok(())
        })(),
        Some(Cmd::Picks { library, exports, json }) => (|| -> Result<()> {
            let t = std::time::Instant::now();
            let idx = siftshot::picks::index_originals(&library);
            println!("Indexed {} originals in {:.0}s", idx.values().map(Vec::len).sum::<usize>(), t.elapsed().as_secs_f32());
            let picks = siftshot::picks::match_exports(&exports, &idx);
            let matched = picks.iter().filter(|p| p.original.is_some()).count();
            println!(
                "{} exports, {} traced to an original ({:.0}%)",
                picks.len(),
                matched,
                100.0 * matched as f32 / picks.len().max(1) as f32
            );
            let mut per: std::collections::BTreeMap<String, (usize, usize, std::collections::BTreeSet<String>)> = Default::default();
            for p in &picks {
                let e = per.entry(p.shoot.clone()).or_default();
                e.0 += 1;
                if let Some(o) = &p.original {
                    e.1 += 1;
                    if let Some(d) = o.parent().and_then(|d| d.file_name()) {
                        e.2.insert(d.to_string_lossy().into_owned());
                    }
                }
            }
            for (shoot, (n, m, days)) in &per {
                let d: Vec<_> = days.iter().take(4).cloned().collect();
                println!(
                    "  {shoot:50} {m:>4}/{n:<4} {}{}",
                    d.join(", "),
                    if days.len() > 4 { format!(" +{}", days.len() - 4) } else { String::new() }
                );
            }
            if let Some(j) = json {
                std::fs::write(&j, serde_json::to_string_pretty(&picks).unwrap_or_default())?;
            }
            siftshot::picks::save_record(&library, &picks)?;
            println!("Saved the export record to {}", siftshot::picks::record_path(&library).display());
            Ok(())
        })(),
        Some(Cmd::Import { source, o, dry_run, yes }) => run_import(source, o, dry_run, yes, Mode::Copy, true),
        Some(Cmd::Organize { source, recursive, o, dry_run, yes }) => run_import(Some(source), o, dry_run, yes, Mode::Move, recursive),
    };
    if let Err(e) = r {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn ask(q: &str) -> bool {
    print!("{q} [y/N] ");
    std::io::stdout().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

fn ask_path(q: &str) -> Option<PathBuf> {
    print!("{q} (blank = skip): ");
    std::io::stdout().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    let t = s.trim();
    (!t.is_empty()).then(|| PathBuf::from(t))
}

fn run_import(source: Option<PathBuf>, o: Overrides, dry_run: bool, yes: bool, mode: Mode, recursive: bool) -> Result<()> {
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
    let out = worker.join().unwrap();
    println!("\nDone: {} files, {}.", out.copied, human_bytes(out.bytes));
    for (p, e) in &out.errors {
        eprintln!("  FAILED {}: {e}", p.display());
    }
    if !out.errors.is_empty() {
        bail!("{} files failed (re-run to retry just those)", out.errors.len());
    }
    Ok(())
}

fn sync_cmd(cmd: SyncCmd) -> Result<()> {
    use siftshot::config::{Keep, Role};
    use siftshot::sync;
    match cmd {
        SyncCmd::Status => {
            let s = Settings::load();
            println!("This computer: {} ({:?}), id {}", s.sync.device_name, s.sync.role, siftshot::config::device_id());
            for p in &s.sync.peers {
                println!("  paired: {} {}", p.name, p.addr.as_deref().unwrap_or(""));
            }
            println!("Main libraries on the network:");
            for f in sync::discover(3) {
                println!("  {} at {}", f.name, f.addr);
            }
        }
        SyncCmd::Role { role } => {
            let mut s = Settings::load();
            s.sync.role = match role.as_str() {
                "main" => Role::Main,
                "travel" => Role::Travel,
                "none" | "standalone" => Role::Standalone,
                r => bail!("role is main, travel or none (not {r})"),
            };
            s.save()?;
            println!("This computer is now {:?}.", s.sync.role);
        }
        SyncCmd::Serve => {
            let s = Settings::load();
            if s.sync.role != Role::Main {
                bail!("make this computer the main library first: siftshot sync role main");
            }
            let pair = std::sync::Arc::new(std::sync::Mutex::new(sync::PairWindow::default()));
            let code = pair.lock().unwrap().open();
            let _mdns = sync::advertise(&s)?;
            println!("Main library \"{}\" listening on port {}. Pairing code (10 min): {code}", s.sync.device_name, sync::port());
            sync::serve(pair, std::sync::Arc::new(|e| println!("{}", serde_json::to_string(&e).unwrap_or_default())))?;
        }
        SyncCmd::Pair { code, addr } => {
            let addr = match addr {
                Some(a) => {
                    if a.contains(':') {
                        a
                    } else {
                        format!("{a}:{}", sync::PORT)
                    }
                }
                None => match sync::discover(4).as_slice() {
                    [one] => one.addr.clone(),
                    [] => bail!("no main library found on the network; give its address"),
                    many => bail!("several main libraries found, give one address: {:?}", many.iter().map(|f| &f.addr).collect::<Vec<_>>()),
                },
            };
            let p = sync::pair(&addr, &code)?;
            println!("Paired with {} ({addr}). This computer is now a travel machine.", p.name);
        }
        SyncCmd::Push { then } => {
            let s = Settings::load();
            let peer = s
                .sync
                .peers
                .first()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("not paired with a main library: siftshot sync pair <code>"))?;
            let addr = sync::locate(&peer).ok_or_else(|| anyhow::anyhow!("{} isn't on this network right now", peer.name))?;
            println!("Sending to {} at {addr}…", peer.name);
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let mut last = std::time::Instant::now();
            let rep = sync::push(
                &addr,
                &peer,
                &s,
                &mut |i, n, b, bt, what| {
                    if last.elapsed().as_millis() > 300 || i == n {
                        last = std::time::Instant::now();
                        print!("\r  {i}/{n} files  {} / {}  {:<50.50}", human_bytes(b), human_bytes(bt), what);
                        std::io::stdout().flush().ok();
                    }
                },
                &cancel,
            )?;
            let new = rep.sent.iter().filter(|x| !x.existed).count();
            println!(
                "\n{} now has all {} files ({new} sent, {}); {} failed.",
                rep.main,
                rep.sent.len(),
                human_bytes(rep.bytes_sent),
                rep.failed.len()
            );
            for (f, e) in &rep.failed {
                eprintln!("  FAILED {f}: {e}");
            }
            let keep = match then.as_str() {
                "free" => Some(Keep::Free),
                "recent" => Some(Keep::Recent),
                "keep" | "all" => Some(Keep::All),
                _ => {
                    if rep.sent.is_empty() {
                        None
                    } else if ask(&format!(
                        "Free {} on this computer ({} files the main library has verified)?",
                        human_bytes(rep.freeable()),
                        rep.sent.len()
                    )) {
                        Some(Keep::Free)
                    } else {
                        None
                    }
                }
            };
            if let Some(k) = keep {
                let (n, b) = sync::free(&s, &rep, k, s.sync.keep_days)?;
                println!("Freed {} ({n} files).", human_bytes(b));
            }
        }
    }
    Ok(())
}

fn components(install: bool) -> Result<()> {
    use siftshot::components as c;
    println!("NVIDIA GPU: {}\nChecking for the latest versions…", if c::has_nvidia() { "yes" } else { "no" });
    let rows = c::check();
    for r in &rows {
        println!(
            "\n{} [{}]\n  installed: {}\n  latest:    {}\n  download:  {}{}",
            r.title,
            r.action,
            r.installed.as_deref().unwrap_or("-"),
            r.latest.as_deref().unwrap_or("-"),
            human_bytes(r.size),
            r.note.as_deref().map(|n| format!("\n  note:      {n}")).unwrap_or_default()
        );
    }
    if !install {
        return Ok(());
    }
    let mut last = std::time::Instant::now();
    let done = c::install(&rows, &mut |id, got, total, what| {
        if !what.is_empty() || last.elapsed().as_millis() > 500 {
            last = std::time::Instant::now();
            print!("\r{id}: {} / {} {what:<40}", human_bytes(got), human_bytes(total));
            std::io::stdout().flush().ok();
        }
    })?;
    println!("\nInstalled: {}", if done.is_empty() { "nothing to do".into() } else { done.join(", ") });
    Ok(())
}

fn watch() -> Result<()> {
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

#[allow(clippy::too_many_arguments)]
fn run_merge(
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
    let dup_bytes: u64 = plan.duplicates.iter().filter_map(|(f, _)| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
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
    println!("Duplicates left as is: {} files, {}", plan.duplicates.len(), gb(dup_bytes));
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

fn run_cull(dir: &std::path::Path, json: bool) -> Result<()> {
    use siftshot::cull;
    let items = card::scan_with(dir, false);
    let mut groups: std::collections::BTreeMap<String, Vec<&siftshot::media::Item>> = Default::default();
    for i in items.iter().filter(|i| !i.kind.is_video()) {
        groups.entry(i.group.clone()).or_default().push(i);
    }
    let mut shots: Vec<(String, PathBuf)> =
        groups.values().filter_map(|f| cull::primary(f).map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), p))).collect();
    shots.sort_by_key(|(_, p)| siftshot::media::Item::from_path(p).map(|i| i.taken));
    let started = std::time::Instant::now();
    let mut cache = cull::Cache::load();
    let paths: Vec<PathBuf> = shots.iter().map(|(_, p)| p.clone()).collect();
    let signals = cull::measure_all(&paths, &mut cache);
    cache.save();
    let report = cull::analyse(&signals, &cull::Options::default());
    if json {
        let out: Vec<_> = shots
            .iter()
            .zip(&signals)
            .zip(&report.verdicts)
            .map(|(((name, path), s), v)| serde_json::json!({"name": name, "path": path, "signals": s, "verdict": v}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({"shots": out, "stacks": report.stacks}))?);
        return Ok(());
    }
    let v = &report.verdicts;
    println!(
        "{} shots in {:.1}s: {} stacks ({} bursts, {} brackets), {} picks, {} blurry, {} misfires",
        shots.len(),
        started.elapsed().as_secs_f32(),
        report.stacks.len(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Burst).count(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Bracket).count(),
        v.iter().filter(|x| x.pick).count(),
        v.iter().filter(|x| x.blurry).count(),
        v.iter().filter(|x| x.misfire).count()
    );
    for st in &report.stacks {
        let names: Vec<String> =
            st.members.iter().map(|&i| if i == st.best { format!("[{}]", shots[i].0) } else { shots[i].0.clone() }).collect();
        println!("  {:?} x{}: {}", st.kind, st.members.len(), names.join(" "));
    }
    for (i, x) in v.iter().enumerate().filter(|(_, x)| x.blurry || x.misfire) {
        println!("  {} {}: {}", if x.misfire { "MISFIRE" } else { "blurry " }, shots[i].0, x.reasons.join("; "));
    }
    Ok(())
}

fn run_exports_reorg(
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
    let mut flags = siftshot::library::load_flags(library);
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
            if let Some(v) = flags.remove(&rel(&f)) {
                flags.insert(rel(&t), v);
            }
            moves.push((f, t));
        }
        if let Some(st) = &store {
            st.rename_prefix(&rel(from), &rel(to))?;
        }
    }
    std::fs::write(state.join("flags.json"), serde_json::to_vec_pretty(&flags)?)?;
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
