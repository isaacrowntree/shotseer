// On Windows the tray app must not open a console window; CLI use re-attaches
// to the parent console below.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, target_os = "macos"))]
mod tray;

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
    /// Wait for a Sony card in the terminal and offer to import it (what the tray does).
    Watch,
    /// Run the system-tray app (default with no arguments on Windows/macOS).
    Tray,
    /// Show the saved presets and where they live.
    Config,
    /// Show what siftshot reads from files: kind, shot time and where it came from.
    Info { files: Vec<PathBuf> },
}

/// Per-run overrides. Destination and on/off choices are remembered for next time.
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
    }
}

fn main() {
    #[cfg(windows)]
    if std::env::args().len() > 1 {
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
        }
    }
    let cli = Cli::parse();
    let r = match cli.cmd {
        None => default_mode(),
        Some(Cmd::Tray) => default_mode(),
        Some(Cmd::Watch) => watch(),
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
            }
            Ok(())
        }
        Some(Cmd::Import { source, o, dry_run, yes }) => run_import(source, o, dry_run, yes, Mode::Copy, true),
        Some(Cmd::Organize { source, recursive, o, dry_run, yes }) => run_import(Some(source), o, dry_run, yes, Mode::Move, recursive),
    };
    if let Err(e) = r {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn default_mode() -> Result<()> {
    tray::run()
}
#[cfg(not(any(windows, target_os = "macos")))]
fn default_mode() -> Result<()> {
    watch()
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
        None => match card::find_sony_cards().as_slice() {
            [one] => one.clone(),
            [] => bail!("no Sony card found — insert one or pass a folder"),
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

fn watch() -> Result<()> {
    println!("Waiting for a Sony card… (Ctrl+C to stop)");
    let mut seen: Vec<PathBuf> = card::find_sony_cards();
    if !seen.is_empty() {
        println!("Already inserted: {seen:?} — re-insert, or run `siftshot import`.");
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        let now = card::find_sony_cards();
        for c in now.iter().filter(|c| !seen.contains(c)) {
            println!("\nSony card at {}", c.display());
            if let Err(e) = run_import(Some(c.clone()), Overrides::default(), false, false, Mode::Copy, true) {
                eprintln!("error: {e:#}");
            }
            println!("\nWaiting for a Sony card…");
        }
        seen = now;
    }
}
