//! `siftshot` command line. The desktop app (tray, import view, library) is
//! the `Siftshot` binary in `app/`.

mod cli;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use siftshot::plan::{self, Mode, PlanOptions, Progress, human_bytes};
use siftshot::{Settings, card};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

#[derive(Parser)]
#[command(name = "siftshot", version, about = "Idempotent camera-card importer: photos and videos into dated folders, never twice.")]
pub(crate) struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub(crate) enum Cmd {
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
        /// Folders of originals that aren't camera dumps (e.g. phone shots in "Sam");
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
    /// Find stacks (bursts, brackets), blurry frames, misfires, closed eyes and soft faces in a folder; suggest picks.
    Cull {
        dir: PathBuf,
        /// Print the full report as JSON.
        #[arg(long)]
        json: bool,
        /// Skip the face checks (closed eyes, soft faces).
        #[arg(long)]
        no_faces: bool,
    },
    /// Who must appear in a shoot and who has no sharp, eyes-open keeper yet (People's names, the
    /// cull's eyes and focus, your picks). DAY is a library day folder; without --names, its saved list.
    Coverage {
        day: PathBuf,
        /// The names, comma-separated or one per line ("Ann, Ben, Grandma").
        #[arg(long)]
        names: Option<String>,
        /// Keep --names as the day's list.
        #[arg(long)]
        save: bool,
        #[arg(long)]
        json: bool,
    },
    /// Stack photos by hand (the first, or --top, stands for them); they leave any stack they were in.
    Stack {
        #[arg(required = true, num_args = 2..)]
        files: Vec<PathBuf>,
        #[arg(long)]
        top: Option<PathBuf>,
    },
    /// Take photos out of their stacks (yours, a burst, a tool's); they stay out of automatic stacks.
    Unstack {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Camera clocks: line up a second body from one moment both saw, so bursts and culling work
    /// across cameras. `clocks LIBRARY` lists the offsets.
    Clocks {
        #[command(subcommand)]
        cmd: Option<ClocksCmd>,
        /// The library (default: the one the first photo is in, else the configured one).
        #[arg(long, global = true)]
        library: Option<PathBuf>,
        #[arg(long, global = true)]
        json: bool,
    },
    /// Your culling profile (the taste model suggestions follow): show it, reset it, save it to a file
    /// or use one from another computer or a second shooter. One file, no account.
    Profile {
        #[command(subcommand)]
        cmd: Option<ProfileCmd>,
        #[arg(long, global = true)]
        library: Option<PathBuf>,
        #[arg(long, global = true)]
        json: bool,
    },
    /// Find sensor dust: per camera body, specks that stay put across a day's photos (smooth areas only).
    /// DIR is a day folder or a library (every day in it). Results are cached in the library's .siftshot.
    Dust {
        dir: PathBuf,
        /// Print the full result (every speck in every photo) as JSON.
        #[arg(long)]
        json: bool,
        /// Keep the cache in this folder instead of the library's .siftshot.
        #[arg(long, value_name = "DIR")]
        state: Option<PathBuf>,
        /// Write no cache.
        #[arg(long)]
        no_save: bool,
        /// Take the dust out: save each photo's spots in its edit (spots placed by hand stay).
        #[arg(long)]
        remove: bool,
        /// Write an HTML sheet of every speck before and after removal into DIR (saves nothing).
        #[arg(long, value_name = "DIR")]
        sheet: Option<PathBuf>,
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
    /// Search the library as the app's search box does: "sharp picks of Anna at the beach, 85mm, 2025"
    /// is read into filters (people, flags, stars, labels, dates, camera, focal length, sharp) and
    /// words, found in names, keywords, captions, places and text in the picture, then by what the
    /// pictures look like (the AI, when installed).
    Search {
        #[arg(required = true)]
        phrase: Vec<String>,
        #[arg(long)]
        library: Option<PathBuf>,
        /// At most this many.
        #[arg(short = 'n', default_value_t = 50)]
        n: usize,
        /// Print the query as read and the results as JSON (for scripts and agents).
        #[arg(long)]
        json: bool,
    },
    /// Shots that look like a photo, or with --duplicates near-duplicates across the library
    /// (alike and taken close together), each group with the one to keep.
    Similar {
        file: Option<PathBuf>,
        #[arg(short = 'n', default_value_t = 30)]
        n: usize,
        #[arg(long)]
        duplicates: bool,
        #[arg(long)]
        library: Option<PathBuf>,
        /// Duplicates: compare shots taken at most this many seconds apart.
        #[arg(long, default_value_t = 120)]
        window: u64,
        /// Duplicates: how alike (cosine, 0–1).
        #[arg(long, default_value_t = 0.95)]
        min: f32,
    },
    /// Smart collections: saved queries over flags, stars, labels, dates, camera, lens, text, people.
    Collections {
        #[command(subcommand)]
        cmd: cli::find::CollectionsCmd,
        #[arg(long, global = true)]
        library: Option<PathBuf>,
    },
    /// The same photo in several places: exact copies (by content) across the library, every other
    /// catalogued library that's plugged in, and the folders or cards given; with --near, also
    /// look-alikes taken close together in the library (needs the AI index). Shows only: nothing
    /// is ever deleted.
    Duplicates {
        /// More places to look (cards, old drives, folders).
        places: Vec<PathBuf>,
        #[arg(long)]
        library: Option<PathBuf>,
        #[arg(long)]
        near: bool,
        #[arg(long)]
        json: bool,
    },
    /// What the library was shot with and what was kept: cameras, lenses and focal lengths by photo
    /// count, each with its keep rate (picks among flagged photos). From the catalog; reads no photo.
    Stats {
        #[arg(long)]
        library: Option<PathBuf>,
        /// Print JSON (for scripts and agents).
        #[arg(long)]
        json: bool,
    },
    /// Refresh the library's catalog (kept off the drive, for browsing it unplugged), or with
    /// --offline list the libraries that aren't plugged in.
    Catalog {
        #[arg(long)]
        library: Option<PathBuf>,
        #[arg(long)]
        offline: bool,
    },
    /// Find photos moved or renamed outside Siftshot (Finder, Explorer) and carry their edits,
    /// marks, faces and the rest to where they are now. Exact matches by content only; the app
    /// and `catalog` do this by themselves.
    Reattach {
        /// The library (default: the saved photo library).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Show what would be reattached; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Keywords (hierarchical: "Places|Sydney") and IPTC fields of photos, written to their Lightroom sidecars.
    Keywords {
        files: Vec<PathBuf>,
        #[arg(long)]
        add: Vec<String>,
        #[arg(long)]
        remove: Vec<String>,
        /// Remove every keyword first.
        #[arg(long)]
        clear: bool,
        #[command(flatten)]
        iptc: cli::find::IptcArgs,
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
    /// Receive shots from the camera as you take them and file them like a card import: its FTP
    /// transfer (Wi-Fi, LAN, USB-LAN), and any camera plugged in over USB (Windows, macOS).
    ///
    /// USB needs no setup in siftshot. On the camera, Nikon Z: Network menu → USB data connection →
    /// MTP/PTP. Sony, Canon and Fujifilm bodies may report new shots only to their own tethering
    /// software: use their FTP transfer if nothing arrives (docs/research/tethering.md).
    Tether {
        /// Port for the camera to connect to (saved; default 2121).
        #[arg(long)]
        port: Option<u16>,
        /// FTP only this time: leave cameras on USB alone (`"usb": false` under `tether` in the settings does it for good).
        #[arg(long)]
        no_usb: bool,
    },
    /// A day's segments: numbered sub-folders ("01 Ceremony", "02") started while tethered, named now or later.
    Segment {
        #[command(subcommand)]
        cmd: SegmentCmd,
    },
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
        /// Only this component (e.g. ai-model).
        #[arg(long)]
        only: Option<String>,
    },
    /// Show what siftshot reads from files: kind, shot time and where it came from, the lens and its
    /// correction; for a folder, the lenses its photos were shot with.
    Info { files: Vec<PathBuf> },
    /// External tools that follow Siftshot's tool contract (clean-backdrop, …): list, describe, install, run, check.
    Tools {
        #[command(subcommand)]
        cmd: ToolsCmd,
    },
    /// Publish photos to a website: Nexxara galleries (sign in, list galleries, upload picks with their metadata).
    Publish {
        #[command(subcommand)]
        to: PublishTo,
    },
    /// Where photos were taken: place names from GPS, offline (GeoNames), and tagging photos with them.
    Places {
        #[command(subcommand)]
        cmd: PlacesCmd,
    },
    /// People: faces recognised and grouped into persons, all on this computer (see `siftshot people --help`).
    People {
        #[command(subcommand)]
        cmd: PeopleCmd,
    },
    /// Write your flags and edits into the XMP sidecars Lightroom Classic reads (a library or a folder in one).
    Xmp {
        dir: PathBuf,
        /// Also write AI tags as keywords under "siftshot" (default: the saved setting).
        #[arg(long)]
        ai_tags: bool,
        /// List exactly which sidecars would be created or changed; write nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub enum ProfileCmd {
    /// Forget what it learned: it learns again only from picks made from now on.
    Reset,
    /// Save the profile to FILE.
    Export { file: PathBuf },
    /// Use the profile in FILE (it stays as it is until learning is switched on).
    Import { file: PathBuf },
    /// Learn from this library's picks (on) or keep the profile as it is (off).
    Learn {
        #[arg(value_parser = ["on", "off"])]
        on: String,
    },
}

#[derive(Subcommand)]
pub enum ClocksCmd {
    /// REFERENCE and OTHER show the same moment from two bodies: OTHER's body clock is moved to match.
    Match { reference: PathBuf, other: PathBuf },
    /// Forget every offset.
    Reset,
}

#[derive(Subcommand)]
pub(crate) enum PublishTo {
    /// Nexxara: event galleries (https://nexxara.media unless --server or Settings say otherwise).
    Nexxara {
        /// Nexxara's address (default: Settings, else production).
        #[arg(long, global = true, value_name = "URL")]
        server: Option<String>,
        #[command(subcommand)]
        cmd: NexxaraCmd,
    },
}

#[derive(Subcommand)]
pub(crate) enum NexxaraCmd {
    /// Sign in: shows a code to approve on Nexxara (opens it in the browser); the token goes in the keychain.
    Signin {
        /// Only print the address; don't open a browser.
        #[arg(long)]
        no_browser: bool,
        #[arg(long)]
        json: bool,
    },
    /// Forget the sign-in on this computer (revoke it in your Nexxara profile's Connected apps).
    Signout,
    /// Who you're signed in as.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// The galleries (company › event › edition) you can upload to.
    Destinations {
        #[arg(long)]
        json: bool,
    },
    /// Upload photos (or the picks under a folder) to a gallery, with the metadata you allow. Resumable.
    Upload {
        /// The gallery's id (from `destinations`).
        #[arg(long, value_name = "ID")]
        edition: Option<String>,
        /// Also the photos picked under this folder (a day, a segment or a library).
        #[arg(long, value_name = "DIR")]
        picks: Option<PathBuf>,
        /// What goes: original (as it is; a RAW as its JPEG, else rendered), full (rendered with its edit), web (2560 px).
        #[arg(long, default_value = "original")]
        send: String,
        /// Don't send the capture time.
        #[arg(long)]
        no_time: bool,
        /// Don't send keywords.
        #[arg(long)]
        no_keywords: bool,
        /// Send the names of the people in each photo (People; off unless asked for).
        #[arg(long)]
        share_names: bool,
        /// Don't send quality scores.
        #[arg(long)]
        no_quality: bool,
        /// Don't send face counts and boxes.
        #[arg(long)]
        no_faces: bool,
        /// Don't send titles and captions.
        #[arg(long)]
        no_captions: bool,
        /// Don't let Nexxara's AI describe what Siftshot didn't send.
        #[arg(long)]
        no_ai: bool,
        /// Carry on with an interrupted upload (its id from `jobs` or the end of the run).
        #[arg(long, value_name = "JOB")]
        resume: Option<String>,
        /// Progress and the report as JSON lines.
        #[arg(long)]
        json: bool,
        files: Vec<PathBuf>,
    },
    /// Uploads that didn't finish (to --resume).
    Jobs {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum ToolsCmd {
    /// Tools that can run here, and the ones Siftshot can install.
    List {
        #[arg(long)]
        json: bool,
    },
    /// What a tool takes, its parameters and presets, and what hardware it can use here.
    Describe {
        /// A tool id (clean-backdrop) or the path of a tool's program.
        tool: String,
        #[arg(long)]
        json: bool,
    },
    /// Install (or update) a known tool through the uv component, then download its models.
    Install {
        tool: String,
        /// Install from this local checkout or git URL instead of the pinned revision.
        #[arg(long, value_name = "PATH|URL")]
        from: Option<String>,
        /// Don't download the tool's models now (the first run will).
        #[arg(long)]
        no_prepare: bool,
        #[arg(long)]
        json: bool,
    },
    /// Run a tool over photos; outputs are new files next to them, recorded against their originals.
    Run {
        tool: String,
        /// Parameters as a JSON object file.
        #[arg(long, value_name = "FILE")]
        params: Option<PathBuf>,
        /// One parameter: --set lift=80 (repeatable; over --params and --preset).
        #[arg(long, value_name = "KEY=VALUE")]
        set: Vec<String>,
        /// Start from one of the tool's presets.
        #[arg(long)]
        preset: Option<String>,
        /// A small output in a temporary folder, for a before/after look.
        #[arg(long)]
        preview: bool,
        /// Write outputs into this folder instead of next to the inputs.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// The tool's JSON lines on stdout.
        #[arg(long)]
        json: bool,
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
    /// The tool contract's conformance check: describe, a preview, a run, a cancel.
    Check {
        tool: String,
        #[arg(long)]
        json: bool,
    },
    /// Siftshot's own test tool (follows the contract; for tests).
    #[command(hide = true)]
    Fake {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum SegmentCmd {
    /// List a day's segments.
    List { day: PathBuf },
    /// Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync.
    Rename {
        day: PathBuf,
        number: u32,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        place: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum PlacesCmd {
    /// Whether place names are installed, which version and how many places.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// The place nearest a latitude and longitude (decimal degrees; south and west negative).
    Lookup {
        #[arg(allow_hyphen_values = true)]
        lat: f64,
        #[arg(allow_hyphen_values = true)]
        lon: f64,
        /// Only places this close, km.
        #[arg(long, default_value_t = 30.0)]
        km: f64,
        #[arg(long)]
        json: bool,
    },
    /// A place by name ("Lisbon", "São Paulo"): the most populous of that name.
    Find {
        #[arg(required = true)]
        name: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Shots with a location and the place nearest each (from the library's catalog).
    List {
        #[arg(long)]
        library: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Write each photo's place (City, State, Country, Country Code) into the library and its
    /// Lightroom sidecar, from its GPS. A place you, Lightroom or another app set is never replaced.
    Tag {
        /// Photos, clips or folders.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Say what would be tagged; write nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum PeopleCmd {
    /// Switch People on (answering whether you use siftshot for paid or commercial work: "no" uses
    /// ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off.
    Setup {
        /// on or off.
        state: String,
        /// Do you use siftshot for paid or commercial work? yes or no.
        #[arg(long, value_name = "yes|no")]
        commercial: Option<String>,
    },
    /// Find and group the faces in photos not looked at yet (the app does this in the background).
    Index {
        /// The photo library (default: the saved one).
        library: Option<PathBuf>,
        /// At most this many photos this run.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// List the people found, most photographed first.
    List {
        library: Option<PathBuf>,
        /// Also list hidden people.
        #[arg(long)]
        all: bool,
    },
    /// Name a person (by number from `list`, or their current name); an empty name clears it.
    Name {
        person: String,
        name: String,
        #[arg(long)]
        library: Option<PathBuf>,
    },
    /// Merge people who are the same person into the first one named.
    Merge {
        persons: Vec<String>,
        #[arg(long)]
        library: Option<PathBuf>,
    },
    /// Forget one person (their name, grouping and faces), or with --all every face, vector, crop
    /// and name of the library.
    Forget {
        person: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(long)]
        library: Option<PathBuf>,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// Per-run overrides. Destination and on/off choices are remembered for next time.
#[derive(Subcommand)]
pub(crate) enum SyncCmd {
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
pub(crate) struct Overrides {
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
    /// Name the new video day folders after the event, e.g. "Beach Wedding - Byron Bay"
    /// → 2026/2026-11-21 Beach Wedding - Byron Bay. Prefix "YYYY-MM-DD=" to name one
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
    // The library's warnings, on stderr as plain lines (as before it used `tracing`).
    let level = std::env::var("SIFTSHOT_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(tracing_subscriber::filter::LevelFilter::INFO);
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .with_level(false)
        .with_max_level(level)
        .try_init();
    let cli = Cli::parse();
    let r = match cli.cmd {
        None => cli::import::watch(),
        Some(Cmd::Watch) => cli::import::watch(),
        Some(Cmd::Tether { port, no_usb }) => cli::tether::run(port, no_usb),
        Some(Cmd::Segment { cmd }) => cli::tether::segment(cmd),
        Some(Cmd::Components { install, only }) => cli::components::components(install, only),
        Some(Cmd::Sync { cmd }) => cli::sync::sync_cmd(cmd),
        Some(Cmd::People { cmd }) => cli::people::run(cmd),
        Some(Cmd::Places { cmd }) => match cmd {
            PlacesCmd::Status { json } => cli::places::status(json),
            PlacesCmd::Lookup { lat, lon, km, json } => cli::places::lookup(lat, lon, km, json),
            PlacesCmd::Find { name, json } => cli::places::find(name, json),
            PlacesCmd::List { library, json } => cli::places::list(library, json),
            PlacesCmd::Tag { paths, dry_run, json } => cli::places::tag(paths, dry_run, json),
        },
        Some(Cmd::Tools { cmd }) => match cmd {
            ToolsCmd::List { json } => cli::tools::list(json),
            ToolsCmd::Describe { tool, json } => cli::tools::describe(&tool, json),
            ToolsCmd::Install { tool, from, no_prepare, json } => cli::tools::install(&tool, from, no_prepare, json),
            ToolsCmd::Run { tool, params, set, preset, preview, out, json, inputs } => {
                cli::tools::run(&tool, params, set, preset, preview, out, json, inputs)
            }
            ToolsCmd::Check { tool, json } => cli::tools::check(&tool, json),
            ToolsCmd::Fake { args } => cli::tools::fake(args),
        },
        Some(Cmd::Publish { to: PublishTo::Nexxara { server, cmd } }) => match cmd {
            NexxaraCmd::Signin { no_browser, json } => cli::publish::signin(server, no_browser, json),
            NexxaraCmd::Signout => cli::publish::signout(server),
            NexxaraCmd::Status { json } => cli::publish::status(server, json),
            NexxaraCmd::Destinations { json } => cli::publish::destinations(server, json),
            NexxaraCmd::Upload {
                edition,
                picks,
                send,
                no_time,
                no_keywords,
                share_names,
                no_quality,
                no_faces,
                no_captions,
                no_ai,
                resume,
                json,
                files,
            } => {
                let share = siftshot::publish::Share {
                    capture_time: !no_time,
                    keywords: !no_keywords,
                    names: share_names,
                    quality: !no_quality,
                    faces: !no_faces,
                    captions: !no_captions,
                    ai: !no_ai,
                };
                cli::publish::upload(server, edition, picks, files, send, share, resume, json)
            }
            NexxaraCmd::Jobs { json } => cli::publish::jobs(json),
        },
        Some(Cmd::Config) => serde_json::to_string_pretty(&Settings::load())
            .map_err(Into::into)
            .map(|json| println!("{}\n{json}", Settings::path().display())),
        Some(Cmd::Info { files }) => cli::info::info(files),
        Some(Cmd::Xmp { dir, ai_tags, dry_run }) => cli::xmp::run(&dir, ai_tags, dry_run),
        Some(Cmd::Merge { scan, dumps, named, export_folders, library, exports, lightroom, undo, verbose, dry_run, yes }) => {
            cli::tidy::run_merge(scan, dumps, named, export_folders, library, exports, lightroom, undo, verbose, dry_run, yes)
        }
        Some(Cmd::Cull { dir, json, no_faces }) => cli::cull::run_cull(&dir, json, !no_faces),
        Some(Cmd::Coverage { day, names, save, json }) => cli::cull::coverage(&day, names, save, json),
        Some(Cmd::Stack { files, top }) => cli::cull::stack(&files, top.as_deref()),
        Some(Cmd::Unstack { files }) => cli::cull::unstack(&files),
        Some(Cmd::Clocks { cmd, library, json }) => cli::cull::clocks(cmd, library, json),
        Some(Cmd::Profile { cmd, library, json }) => cli::cull::profile(cmd, library, json),
        Some(Cmd::Dust { dir, json, state, no_save, remove, sheet }) => {
            cli::dust::run_dust(&dir, json, state.as_deref(), no_save, remove, sheet.as_deref())
        }
        Some(Cmd::ExportsReorg { exports, library, name_days, lightroom, verbose, dry_run, yes }) => {
            cli::tidy::run_exports_reorg(&exports, &library, name_days, lightroom.as_deref(), verbose, dry_run, yes)
        }
        Some(Cmd::Search { phrase, library, n, json }) => cli::find::search(phrase, library, n, json),
        Some(Cmd::Similar { file, n, duplicates, library, window, min }) => cli::find::similar(file, n, duplicates, library, window, min),
        Some(Cmd::Collections { cmd, library }) => cli::find::collections(cmd, library),
        Some(Cmd::Catalog { library, offline }) => cli::find::catalog(library, offline),
        Some(Cmd::Stats { library, json }) => cli::find::stats(library, json),
        Some(Cmd::Duplicates { places, library, near, json }) => cli::find::duplicates(places, library, near, json),
        Some(Cmd::Reattach { library, dry_run }) => cli::find::reattach(library, dry_run),
        Some(Cmd::Keywords { files, add, remove, clear, iptc }) => cli::find::keywords(files, add, remove, clear, iptc),
        Some(Cmd::Index { library, exports, limit, tag }) => cli::ai::index(library, exports, limit, tag),
        Some(Cmd::Picks { library, exports, json }) => cli::ai::picks(library, exports, json),
        Some(Cmd::Import { source, o, dry_run, yes }) => cli::import::run_import(source, o, dry_run, yes, Mode::Copy, true),
        Some(Cmd::Organize { source, recursive, o, dry_run, yes }) => {
            cli::import::run_import(Some(source), o, dry_run, yes, Mode::Move, recursive)
        }
    };
    if let Err(e) = r {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

pub(crate) fn ask(q: &str) -> bool {
    print!("{q} [y/N] ");
    std::io::stdout().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

pub(crate) fn ask_path(q: &str) -> Option<PathBuf> {
    print!("{q} (blank = skip): ");
    std::io::stdout().flush().ok();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    let t = s.trim();
    (!t.is_empty()).then(|| PathBuf::from(t))
}
