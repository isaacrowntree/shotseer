//! `shotseer` command line. The desktop app (tray, import view, library) is
//! the `Shotseer` binary in `app/`. The contract with scripts and agents (JSON, exit codes,
//! prompts) is `cli::out`, documented in docs/cli/json.md.

mod cli;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use cli::out::{self, Code, fail, fail_hint, say};
use shotseer::plan::{self, Mode, PlanOptions, Progress, human_bytes};
use shotseer::{Settings, card};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

/// The long help's tail: the contract (docs/cli/json.md), generated from `cli::out` so the
/// exit codes and error codes are written down once.
fn after_help() -> String {
    let mut h = String::from(
        "Every command takes --json: stdout is then one JSON object (\"schema\": 1), or one per line for commands \
         that run until stopped; messages go to stderr, and an error is a JSON object there with a stable \"code\" \
         (docs/cli/json.md). Never asks without a terminal: a command that would ask refuses (exit 4) unless given \
         --yes. Commands that change files, records or settings take --dry-run.\n\nEXIT STATUS\n",
    );
    for e in out::Exit::ALL {
        h += &format!("  {:<4} {}\n", e.code(), e.meaning());
    }
    h += "\nERROR CODES (error.code under --json)\n";
    for c in Code::ALL {
        h += &format!("  {:<19} exit {}: {}\n", c.as_str(), c.exit().code(), c.meaning());
    }
    h += "\nENVIRONMENT\n  SHOTSEER_CONFIG    settings file to use instead of the app's (scripts and tests: keeps the app's own settings out of it)\n  SHOTSEER_CATALOGS  folder for library catalogs (default: the app's data folder)\n  SHOTSEER_LOG       debug, info (default), warn, error or off: the library's messages on stderr";
    h
}

#[derive(Parser)]
#[command(
    name = "shotseer",
    version,
    about = "Idempotent camera-card importer: photos and videos into dated folders, never twice.",
    arg_required_else_help = true
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub(crate) enum Cmd {
    /// Import a card (auto-detected if SOURCE is omitted) or any folder. --photos/--videos and the
    /// RAW/JPEG/sidecar switches apply to this run only; --save remembers them as the app's settings.
    Import {
        /// The card or folder to import from (default: the one camera card inserted).
        source: Option<PathBuf>,
        #[command(flatten)]
        o: Overrides,
        /// Show what would happen; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?" (needed without a terminal when Settings asks to confirm).
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Move an existing folder (e.g. an old DCIM dump) into the dated library layout.
    /// Duplicates already in the library are left where they are and reported.
    Organize {
        /// The folder to move photos and videos out of.
        source: PathBuf,
        /// Also take files from subfolders (off by default so curated folders stay put).
        #[arg(long)]
        recursive: bool,
        #[command(flatten)]
        o: Overrides,
        /// Show what would move; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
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
        /// Show the plan; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Find stacks (bursts, brackets), blurry frames, misfires, closed eyes and soft faces in a folder;
    /// suggest picks (suggestions only: your own flags, stars and labels are listed beside them).
    Cull {
        /// A day folder (or any folder of photos).
        dir: PathBuf,
        /// Skip the face checks (closed eyes, soft faces).
        #[arg(long)]
        no_faces: bool,
    },
    /// Who must appear in a shoot and who has no sharp, eyes-open keeper yet (People's names, the
    /// cull's eyes and focus, your picks). DAY is a library day folder; without --names, its saved list.
    Coverage {
        /// A library day folder.
        day: PathBuf,
        /// The names, comma-separated or one per line ("Ann, Ben, Grandma").
        #[arg(long)]
        names: Option<String>,
        /// Keep --names as the day's list.
        #[arg(long, requires = "names")]
        save: bool,
        /// With --save: check the names, keep nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Stack photos by hand (the first, or --top, stands for them); they leave any stack they were in.
    Stack {
        /// The photos (two or more, in one library).
        #[arg(required = true, num_args = 2..)]
        files: Vec<PathBuf>,
        /// The photo that stands for the stack (default: the first).
        #[arg(long, value_name = "FILE")]
        top: Option<PathBuf>,
        /// Say what would be stacked; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Take photos out of their stacks (yours, a burst, a tool's); they stay out of automatic stacks.
    Unstack {
        /// The photos (in one library).
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Say what would be unstacked; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Camera clocks: line up a second body from one moment both saw, so bursts and culling work
    /// across cameras.
    Clocks {
        #[command(subcommand)]
        cmd: ClocksCmd,
        /// The library (default: the one the first photo is in, else the photo library in Settings).
        #[arg(long, global = true)]
        library: Option<PathBuf>,
    },
    /// Your culling profile (the taste model suggestions follow): show it, reset it, save it to a file
    /// or use one from another computer or a second shooter. One file, no account.
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
        /// The library (default: the photo library in Settings).
        #[arg(long, global = true)]
        library: Option<PathBuf>,
    },
    /// Find sensor dust: per camera body, specks that stay put across a day's photos (smooth areas only).
    /// DIR is a day folder or a library (every day in it). Results are cached in the library's .shotseer.
    Dust {
        /// A day folder or a library.
        dir: PathBuf,
        /// Keep the cache in this folder instead of the library's .shotseer.
        #[arg(long, value_name = "DIR")]
        state: Option<PathBuf>,
        /// Write no cache.
        #[arg(long)]
        no_save: bool,
        /// Take the dust out: save each photo's spots in its edit (spots placed by hand stay). Asks first.
        #[arg(long)]
        remove: bool,
        /// With --remove: say how many spots would go into which photos; change no edit.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// With --remove: don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
        /// Write an HTML sheet of every speck before and after removal into DIR (saves nothing).
        #[arg(long, value_name = "DIR")]
        sheet: Option<PathBuf>,
    },
    /// Trace exports back to their originals (your picks), report per shoot / per day, and save the
    /// export record the taste model learns from.
    Picks {
        /// The photo library.
        #[arg(long)]
        library: PathBuf,
        /// The exports folder.
        #[arg(long)]
        exports: PathBuf,
        /// Also write the full match list as JSON to this file.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        /// Report only; don't save the export record.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Search the library as the app's search box does: "sharp picks of Anna at the beach, 85mm, 2025"
    /// is read into filters (people, flags, stars, labels, dates, camera, focal length, sharp) and
    /// words, found in names, keywords, captions, places and text in the picture, then by what the
    /// pictures look like (the AI, when installed).
    Search {
        /// What to look for, in words.
        #[arg(required = true)]
        phrase: Vec<String>,
        /// The library (default: the photo library in Settings).
        #[arg(long)]
        library: Option<PathBuf>,
        /// At most this many results.
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Shots that look like a photo, or with --duplicates near-duplicates across the library
    /// (alike and taken close together), each group with the one to keep.
    Similar {
        /// The photo to match (not needed with --duplicates).
        file: Option<PathBuf>,
        /// At most this many results.
        #[arg(long, default_value_t = 30)]
        limit: usize,
        /// Near-duplicates across the library instead of shots like FILE.
        #[arg(long)]
        duplicates: bool,
        /// The library (default: the photo library in Settings).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Duplicates: compare shots taken at most this many seconds apart.
        #[arg(long, default_value_t = 120)]
        window: u64,
        /// Duplicates: how alike (cosine, 0–1).
        #[arg(long, default_value_t = 0.95)]
        min: f32,
    },
    /// Collections: saved queries over flags, stars, labels, dates, camera, lens, text, people, and
    /// hand-picked lists (Lightroom's collections arrive as those).
    Collections {
        #[command(subcommand)]
        cmd: cli::find::CollectionsCmd,
        /// The library (default: the photo library in Settings).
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
        /// The library (default: the photo library in Settings).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Also look-alikes taken close together (needs the AI index).
        #[arg(long)]
        near: bool,
    },
    /// What the library was shot with and what was kept: cameras, lenses and focal lengths by photo
    /// count, each with its keep rate (picks among flagged photos). From the catalog; reads no photo.
    Stats {
        /// The library (default: the photo library in Settings).
        #[arg(long)]
        library: Option<PathBuf>,
    },
    /// Refresh the library's catalog (kept off the drive, for browsing it unplugged), or with
    /// --offline list the libraries that aren't plugged in.
    Catalog {
        /// The library (default: the photo library in Settings).
        #[arg(long)]
        library: Option<PathBuf>,
        /// List the catalogued libraries that aren't plugged in, instead.
        #[arg(long)]
        offline: bool,
    },
    /// Find photos moved or renamed outside Shotseer (Finder, Explorer) and carry their edits,
    /// marks, faces and the rest to where they are now. Exact matches by content only; the app
    /// and `catalog` do this by themselves.
    Reattach {
        /// The library (default: the saved photo library).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Show what would be reattached; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Keywords (hierarchical: "Places|Sydney") and IPTC fields of photos, written to their Lightroom sidecars.
    Keywords {
        /// The photos (in a Shotseer library).
        files: Vec<PathBuf>,
        /// Add this keyword (repeatable; "Places|Sydney" for a hierarchy).
        #[arg(long)]
        add: Vec<String>,
        /// Remove this keyword (repeatable; any case).
        #[arg(long)]
        remove: Vec<String>,
        /// Remove every keyword first.
        #[arg(long)]
        clear: bool,
        #[command(flatten)]
        iptc: cli::find::IptcArgs,
        /// Show what each photo would have; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Set your own marks on photos (what P/X, 0–5 and the colour keys do in the app): a flag, stars,
    /// a colour label. The cull's suggestions are never marks; this is how a script acts on them.
    Mark {
        /// The photos (in a Shotseer library).
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// pick, reject or none (clears it).
        #[arg(long, value_enum)]
        flag: Option<cli::find::FlagArg>,
        /// 0 (clears) to 5 stars.
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=5))]
        stars: Option<u8>,
        /// Red, Yellow, Green, Blue, Purple or none (clears it).
        #[arg(long, value_enum)]
        label: Option<cli::find::LabelArg>,
        /// Show what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Print a shell completion script (bash, zsh, fish, powershell) to stdout, e.g.
    /// `shotseer completions zsh > ~/.zfunc/_shotseer`.
    Completions {
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Local AI: embed the library (SigLIP 2), learn your taste from your exports and flags, tag photos.
    Index {
        /// The photo library.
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
        /// The exports folder.
        #[arg(long)]
        exports: PathBuf,
        /// The photo library.
        #[arg(long)]
        library: PathBuf,
        /// Also rename unnamed library day folders after their shoot ("2025-06-06 Afro Kiz Festival").
        #[arg(long)]
        name_days: bool,
        /// Lightroom Classic catalog (.lrcat) to keep in sync.
        #[arg(long, value_name = "LRCAT")]
        lightroom: Option<PathBuf>,
        /// List every planned move.
        #[arg(long)]
        verbose: bool,
        /// Show the plan; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Wait for a camera card in the terminal and offer to import it (what the tray does).
    Watch {
        /// Import each new card without asking.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Receive shots as you take them and file them like a card import, from the source chosen in
    /// Settings (or --source): the camera's FTP transfer (Wi-Fi, LAN, USB-LAN), a camera plugged in
    /// over USB (Windows, macOS), or a phone running Shutterdrop (pair it with `shotseer phone pair`).
    ///
    /// USB needs no setup in shotseer. On the camera, Nikon Z: Network menu → USB data connection →
    /// MTP/PTP. Sony, Canon and Fujifilm bodies may report new shots only to their own tethering
    /// software: use their FTP transfer if nothing arrives (docs/research/tethering.md).
    Tether {
        /// Port for the camera to connect to (saved; default 2121).
        #[arg(long)]
        port: Option<u16>,
        /// Receive from this source this time (`"source"` under `tether` in the settings does it for good).
        #[arg(long, value_enum)]
        source: Option<SourceArg>,
        /// Print the FTP password (shown by default only on a terminal, never in --json).
        #[arg(long)]
        show_password: bool,
    },
    /// Phones as a tether source (Shutterdrop on iOS or Android): pairing and the paired phones.
    Phone {
        #[command(subcommand)]
        cmd: PhoneCmd,
    },
    /// The phone library: the library on a phone on the same network, to browse and share (Settings ▸ Phone).
    Mobile {
        #[command(subcommand)]
        cmd: MobileCmd,
    },
    /// A day's segments: numbered sub-folders ("01 Ceremony", "02") started while tethered, named now or later.
    Segment {
        #[command(subcommand)]
        cmd: SegmentCmd,
    },
    /// Export photos (or the picks under a folder) to JPEGs in a folder, as the Export sheet does: each
    /// with its edit, at a size, with your watermarks that are on (unless --no-watermark). Never changes
    /// the photos or their edits.
    Export {
        /// Photos to export.
        files: Vec<PathBuf>,
        /// Also the photos picked under this folder (a day, a segment or a library).
        #[arg(long)]
        picks: Option<PathBuf>,
        /// The folder the JPEGs go to (made if missing).
        #[arg(long)]
        out: PathBuf,
        /// full, web (2560 px), sharing (2048) or a long edge in pixels.
        #[arg(long, default_value = "full")]
        size: String,
        /// JPEG quality, 30 to 100.
        #[arg(long, default_value_t = 92)]
        quality: u8,
        /// A light sharpen for screens after resizing.
        #[arg(long)]
        sharpen: bool,
        /// Leave your watermarks off.
        #[arg(long)]
        no_watermark: bool,
        /// Replace a file of the same name (default: keep both, `photo-2.jpg`).
        #[arg(long, conflicts_with = "skip_existing")]
        replace: bool,
        /// Leave a file of the same name alone and skip that photo.
        #[arg(long)]
        skip_existing: bool,
        /// Say what would be written; write nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Your watermarks: set once (PNG, JPEG or SVG logos, or a line of text, each in its corner), laid by
    /// Export and Publish while on.
    Watermark {
        #[command(subcommand)]
        cmd: WatermarkCmd,
    },
    /// Show the saved settings and where they live (passwords and keys left out).
    Config,
    /// Main library ⇄ travel machine over the home network (see `shotseer sync --help`).
    Sync {
        #[command(subcommand)]
        cmd: SyncCmd,
    },
    /// Check for (and with --install, fetch) the latest ffmpeg, AI runtime (CUDA on NVIDIA), AI model,
    /// lens profiles, face and People models and uv. Without --install nothing changes.
    Components {
        /// Download and install what's missing or out of date.
        #[arg(long)]
        install: bool,
        /// Only this component (an id from the list: ffmpeg, ai-runtime, ai-model, lensfun, face-models, …).
        #[arg(long, value_name = "ID")]
        only: Option<String>,
    },
    /// Your lens profiles: Adobe .lcp files from a lens maker, for lenses the lens database doesn't
    /// know. A matching one corrects before the file's own data and the lens database.
    Lens {
        #[command(subcommand)]
        cmd: LensCmd,
    },
    /// Show what shotseer reads from files: kind, shot time and where it came from, the lens and its
    /// correction; for a folder, the lenses its photos were shot with.
    Info {
        /// Photos, clips or folders.
        files: Vec<PathBuf>,
    },
    /// External tools that follow Shotseer's tool contract (clean-backdrop, …): list, describe, install, run, check.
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
    /// People: faces recognised and grouped into persons, all on this computer (see `shotseer people --help`).
    People {
        #[command(subcommand)]
        cmd: PeopleCmd,
    },
    /// Write your flags and edits into the XMP sidecars Lightroom Classic reads (a library or a folder in one).
    Xmp {
        /// A library or a folder in one.
        dir: PathBuf,
        /// Also write AI tags as keywords under "shotseer" (default: the saved setting).
        #[arg(long)]
        ai_tags: bool,
        /// List exactly which sidecars would be created or changed; write nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Lightroom Classic: bring a catalog's folders, collections, flags, stars, labels, keywords and
    /// captions into a Shotseer library (the catalog is only read, never changed).
    Lightroom {
        #[command(subcommand)]
        cmd: LightroomCmd,
    },
    /// The develop settings a photo starts from: Shotseer's edit, else Lightroom's basic tone, white
    /// balance and crop read back from its sidecar (saved as Shotseer's only once you edit). Reads only.
    Edit {
        /// The photos.
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Edit's looks (the Looks panel): list them, apply one to photos at an amount, save an edit as
    /// a look of yours, rename, delete or favour yours.
    Looks {
        #[command(subcommand)]
        cmd: LooksCmd,
    },
    /// Editing as an agent: small previews of photos as they look now (their edit, cropped) in a
    /// temporary folder, with each frame's crop, subjects (the owner's marks, else detected faces,
    /// mapped into the cropped frame), exposure stats and any suggestion. Reads only.
    Look {
        /// A day folder, or photos.
        #[arg(required = true)]
        targets: Vec<PathBuf>,
        /// Only your picks.
        #[arg(long)]
        picks: bool,
        /// Long edge of each preview, px.
        #[arg(long, default_value_t = 1024)]
        size: u32,
        /// Write the previews here instead of a new temporary folder.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Check each frame's face keep-outs (what the owner would see: the suggestion, else the
        /// edit): Pop and Sheen on and off, the change on the faces found and the people. Lists only
        /// the frames that need a human look.
        #[arg(long)]
        check: bool,
    },
    /// Store a suggested edit for a photo: the colour and subject half (exposure, white balance,
    /// blacks, highlight roll-off, purple/skin, vibrance, the subject mask, pop, sheen, mist and halation), never its crop. The owner
    /// applies or dismisses it in the library.
    SuggestEdit {
        /// The photo.
        file: PathBuf,
        /// The look as JSON: only the fields you change, in the develop sliders' units, e.g.
        /// '{"exposure":1.1,"blacks":-40,"rolloff":60,"purple_sat":-25,"skin_lum":12,"mask":{"ellipses":[{"cx":0.55,"cy":0.47,"rx":0.26,"ry":0.32}],"ev":1.4},"pop":20,"mist":40}'.
        /// Face keep-outs as "keepouts" (the whole list, in the cropped frame, like the JSON's
        /// "keepouts"); who a people mask lifts as "people" ([{"at":[x,y],"role":"subject|partner|crowd"}]).
        #[arg(long)]
        params: Option<String>,
        /// Compute it from the faces (or marked subjects) and the frame's stats; --params then refines it.
        #[arg(long)]
        auto: bool,
        /// The look --auto makes: natural (corrects, the colour tamed) or club (lean into the darkness,
        /// the people lifted and popped, a black mist's glow, a warm halation round the lights, colour as shot: premium club photos)
        /// or club-soft (the club look held back) or golden-hour (sunset through a Black Pro-Mist: no added mist,
        /// contrast and blacks given back, skin brought to the skin line; into the sun or sun behind you, told
        /// per frame) or golden-into-sun / golden-sun-behind (the same, the light chosen; the names of the Looks). With a people lift the check also runs the lift check
        /// (hard edges, holes, split skin: "check.lift").
        #[arg(long, value_enum, default_value_t = StyleArg::Natural, requires = "auto")]
        style: StyleArg,
        /// Why, in a few words (shown to the owner). --auto gives its own when left out.
        #[arg(long)]
        reason: Option<String>,
        /// Skip the face keep-out check (Pop and Sheen on and off over the faces and people found), the
        /// lift check
        /// and its fix.
        #[arg(long)]
        no_check: bool,
        /// Check only: don't add keep-outs round the heads the check finds changing (or grow those
        /// too small). The fix is on by default and reported as "fixed".
        #[arg(long)]
        no_fix: bool,
        /// Show the look that would be stored; store nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Render a photo with its edit (or, with --suggested, its suggestion applied) to a JPEG, to check it.
    Render {
        /// The photo.
        file: PathBuf,
        /// With the photo's suggested edit applied.
        #[arg(long)]
        suggested: bool,
        /// The JPEG to write.
        #[arg(long)]
        out: PathBuf,
        /// Long edge, px.
        #[arg(long, default_value_t = 1600)]
        size: u32,
        /// Start from the camera's own JPEG instead of developing the raw's sensor data (to compare;
        /// Settings `develop_from_raw` sets the default).
        #[arg(long)]
        camera_picture: bool,
        /// Also check the face keep-outs (always with --suggested).
        #[arg(long)]
        check: bool,
        /// Write an HDR JPEG (ADR 0029): the SDR picture with a gain map, so HDR screens show the
        /// raw's lights above white (at the edit's HDR amount). A photo with nothing above white, or
        /// not developed from its raw, stays a plain JPEG.
        #[arg(long)]
        hdr: bool,
    },
    /// Move face keep-outs saved in the cropped output's coordinates (edits before stream AUTOFACE)
    /// into the upright photo, through each edit's own crop, straighten and turns: the picture is
    /// unchanged, and a later turn or crop keeps them on the faces. Reading an edit does this in
    /// memory already; this writes it.
    MigrateKeepouts {
        /// A day folder, or photos.
        #[arg(required = true)]
        targets: Vec<PathBuf>,
        /// Say what would move; write nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// The product's old name, once: a library's state folder moved to `.shotseer` and its sidecars'
    /// Shotseer properties moved to the new XMP namespace (only those; every other byte stays). Without a
    /// LIBRARY, this computer's settings, data, caches, logs and keychain entries, then the libraries in
    /// Settings. The app and a release CLI do this by themselves at start.
    #[command(hide = true)]
    MigrateName {
        /// Libraries (default: this computer, then the libraries in Settings).
        libraries: Vec<PathBuf>,
        /// Say what would move; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Print the result as JSON (docs/cli/json.md); messages go to stderr.
        #[arg(long)]
        json: bool,
    },
    /// The suggested edits in a day folder (stale ones said: the crop changed since). Reads only.
    Suggestions {
        /// A day folder (or any folder of a library).
        day: PathBuf,
    },
    /// Apply suggested edits: each merged into its photo's edit (the owner's crop kept), as one change.
    ApplySuggestion {
        /// The photos.
        files: Vec<PathBuf>,
        /// Every suggestion in this day folder.
        #[arg(long, conflicts_with = "files")]
        day: Option<PathBuf>,
        /// Say what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Forget suggested edits.
    DismissSuggestion {
        /// The photos.
        files: Vec<PathBuf>,
        /// Every suggestion in this day folder.
        #[arg(long, conflicts_with = "files")]
        day: Option<PathBuf>,
        /// Say what would be forgotten; forget nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// The subjects marked by hand on a photo (in its cropped frame), or set them with --set. They
    /// win over detected faces for look and suggest-edit --auto.
    Subjects {
        /// The photo.
        file: PathBuf,
        /// The subjects as JSON, '[{"x":0.4,"y":0.5,"r":0.1}]' ('[]' clears).
        #[arg(long)]
        set: Option<String>,
        /// Show what would be set; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// The photo editors Shotseer can hand photos to (Lightroom Classic, LightCraft) and where they are installed.
    Editors,
    /// Open photos in Lightroom Classic or LightCraft, when installed.
    OpenIn {
        /// The editor.
        editor: cli::handoff::EditorArg,
        /// The photos.
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

#[derive(Subcommand)]
pub(crate) enum LightroomCmd {
    /// Read a Lightroom Classic catalog (.lrcat) and give its photos' marks, keywords, captions and
    /// collections to the same photos in a Shotseer library. Photos are found where they are (or
    /// by their folders under the library); none is moved or copied. A mark changed in Shotseer
    /// after Lightroom's last change to that photo is kept, and said so. The catalog is opened
    /// read-only; while Lightroom has it open, a copy is read.
    Import {
        /// The catalog (.lrcat).
        catalog: PathBuf,
        /// The library the photos are in (default: the photo library in Settings).
        #[arg(long, value_name = "LIBRARY")]
        into: Option<PathBuf>,
        /// Report what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum ProfileCmd {
    /// Show the profile: its file, what it learned from, whether it's learning.
    Show,
    /// Forget what it learned: it learns again only from picks made from now on. Asks first.
    Reset {
        /// Say what would be forgotten; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Save the profile to FILE.
    Export {
        /// The file to write.
        file: PathBuf,
        /// Check there's a profile to save; write nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Use the profile in FILE instead of this library's (it stays as it is until learning is
    /// switched on). Asks first.
    Import {
        /// A profile saved by `shotseer profile export`.
        file: PathBuf,
        /// Check the file; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Learn from this library's picks (on) or keep the profile as it is (off).
    Learn {
        /// on or off.
        on: OnOff,
        /// Say what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum ClocksCmd {
    /// List each body's offset.
    List,
    /// REFERENCE and OTHER show the same moment from two bodies: OTHER's body clock is moved to match.
    Match {
        /// A photo from the body whose clock is right.
        reference: PathBuf,
        /// A photo of the same moment from the body to move.
        other: PathBuf,
        /// Work out the offset; keep nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Forget every offset (each camera's times as it wrote them). Asks first.
    Reset {
        /// Say what would be forgotten; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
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
    },
    /// Forget the sign-in on this computer (revoke it in your Nexxara profile's Connected apps).
    Signout,
    /// Who you're signed in as.
    Status,
    /// The galleries (company › event › edition) you can upload to, and the companies you can
    /// create galleries in.
    Destinations,
    /// Create a gallery (and its event, if the company has none by that name) to upload to. Asking
    /// again with the same company, event and gallery names gives back the same gallery.
    CreateEdition {
        /// The company: its id or name (from `destinations`), or "none" for an event of your own.
        /// Without it, your one company if you have exactly one.
        #[arg(long, value_name = "ID|NAME")]
        company: Option<String>,
        /// The event's name (reused if the company has one by that name).
        #[arg(long, value_name = "NAME", conflicts_with = "event_id")]
        event: Option<String>,
        /// An existing event's id instead of its name.
        #[arg(long, value_name = "ID")]
        event_id: Option<String>,
        /// The gallery's name ("Day 1").
        #[arg(long, value_name = "NAME")]
        edition: String,
        /// Its first day (YYYY-MM-DD or an ISO date-time; default today).
        #[arg(long, value_name = "DATE")]
        starts: Option<String>,
        /// Its last day (default: the first).
        #[arg(long, value_name = "DATE")]
        ends: Option<String>,
        /// The gallery's timezone for capture times (IANA, e.g. Australia/Sydney).
        #[arg(long, value_name = "ZONE")]
        timezone: Option<String>,
        /// Say what would be created (and whether it exists already); create nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask before creating (needed without a terminal).
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Set a gallery's own watermark, drawn by Nexxara on what it serves (PNG, JPEG, WebP; an SVG
    /// is drawn as a PNG first).
    EditionWatermark {
        /// The gallery's id (from `destinations` or `create-edition`).
        #[arg(long, value_name = "ID")]
        edition: String,
        /// The picture.
        file: PathBuf,
        /// Where it goes.
        #[arg(long, default_value = "bottom-right", value_parser = shotseer::publish::WATERMARK_POSITIONS)]
        position: String,
        /// 0 (invisible) to 1.
        #[arg(long, default_value_t = 0.8)]
        opacity: f32,
        /// Check the picture and say what would be sent; send nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Upload photos (or the picks under a folder) to a gallery, with the metadata you allow. Resumable.
    /// With --replace, photos already in the gallery (by Shotseer's record of what it sent, else by
    /// file name) whose file changed (a new edit) take over their gallery photo instead of arriving
    /// as new ones; unchanged ones are skipped.
    Upload {
        /// The gallery's id (from `destinations`).
        #[arg(long, value_name = "ID")]
        edition: Option<String>,
        /// Also the photos picked under this folder (a day, a segment or a library).
        #[arg(long, value_name = "DIR")]
        picks: Option<PathBuf>,
        #[command(flatten)]
        share: ShareArgs,
        /// Carry on with an interrupted upload (its id from `jobs` or the end of the run).
        #[arg(long, value_name = "JOB")]
        resume: Option<String>,
        /// Put every photo in this bracket in the gallery (photos named in --brackets go in theirs).
        #[arg(long, value_name = "NAME")]
        bracket: Option<String>,
        /// A JSON object of file → bracket name (or {"name", "key", "order"}) deciding each photo's
        /// bracket; its files are uploaded too. Relative paths are from the manifest's folder.
        #[arg(long, value_name = "MANIFEST")]
        brackets: Option<PathBuf>,
        /// Send a changed photo already in the gallery as a replacement: it keeps its place, id,
        /// brackets (unless --bracket/--brackets name one: it moves there) and downloads.
        #[arg(long, conflicts_with = "resume")]
        replace: bool,
        /// Read the gallery and say what would go (new, replace, skip); send nothing.
        #[arg(long, short = 'n', conflicts_with = "resume")]
        dry_run: bool,
        /// Photos to upload.
        files: Vec<PathBuf>,
    },
    /// Match local photos to the photos already in a gallery (Shotseer's record of what it sent,
    /// else the file name: DSC01019.ARW went as DSC01019.jpg) and remember the matches, so
    /// `upload --replace` knows which gallery photo each one is. Says, per photo, whether it
    /// changed since (replace) or not (skip).
    Match {
        /// The gallery's id (from `destinations`).
        #[arg(long, value_name = "ID")]
        edition: String,
        /// The photos picked under this folder (a day, a segment or a library).
        #[arg(long, value_name = "DIR")]
        picks: Option<PathBuf>,
        /// How they're sent (as for `upload`: it decides whether a photo changed).
        #[arg(long, default_value = "original", value_parser = ["original", "full", "web"])]
        send: String,
        /// They're sent with your watermarks (as `upload --watermark`).
        #[arg(long)]
        watermark: bool,
        /// Say what matches; remember nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Photos to match.
        files: Vec<PathBuf>,
    },
    /// Uploads that didn't finish (to --resume).
    Jobs,
    /// Publish while tethering: receive shots as `tether` does and send each frame you pick
    /// (in Shotseer or with `mark --flag pick`) to a gallery. A frame not picked never goes, and
    /// nothing sent is taken back. Uses the job, retries and resume of `upload`: what's left when
    /// you stop resumes with `upload --resume`.
    Live {
        /// The gallery's id (from `destinations`).
        #[arg(long, value_name = "ID")]
        edition: String,
        #[command(flatten)]
        share: ShareArgs,
        /// Receive from this source this time (as `tether --source`).
        #[arg(long, value_enum)]
        source: Option<SourceArg>,
        /// Port for the camera to connect to (as `tether --port`).
        #[arg(long)]
        port: Option<u16>,
        /// Check the sign-in and the gallery and say what would happen; receive and send nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask before publishing to the gallery (needed without a terminal).
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// What goes and what Shotseer tells the gallery (`upload`, `live`).
#[derive(clap::Args)]
pub(crate) struct ShareArgs {
    /// What goes: original (as it is; a RAW as its JPEG, else rendered), full (rendered with its edit), web (2560 px).
    #[arg(long, default_value = "original", value_parser = ["original", "full", "web"])]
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
    /// Don't let Nexxara's AI describe what Shotseer didn't send.
    #[arg(long)]
    no_ai: bool,
    /// Lay your watermarks that are on (`shotseer watermark list`) on the JPEGs Shotseer renders (full,
    /// web; an original goes as it is).
    #[arg(long)]
    watermark: bool,
}

impl ShareArgs {
    fn share(&self) -> shotseer::publish::Share {
        shotseer::publish::Share {
            capture_time: !self.no_time,
            keywords: !self.no_keywords,
            names: self.share_names,
            quality: !self.no_quality,
            faces: !self.no_faces,
            captions: !self.no_captions,
            ai: !self.no_ai,
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum ToolsCmd {
    /// Tools that can run here, and the ones Shotseer can install.
    List,
    /// What a tool takes, its parameters and presets, and what hardware it can use here.
    Describe {
        /// A tool id (clean-backdrop) or the path of a tool's program.
        tool: String,
    },
    /// Install (or update) a known tool through the uv component, then download its models.
    Install {
        /// A known tool's id (shotseer tools list).
        tool: String,
        /// Install from this local checkout or git URL instead of the pinned revision.
        #[arg(long, value_name = "PATH|URL")]
        from: Option<String>,
        /// Don't download the tool's models now (the first run will).
        #[arg(long)]
        no_prepare: bool,
    },
    /// Run a tool over photos; outputs are new files next to them, recorded against their originals.
    Run {
        /// A tool id or the path of a tool's program.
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
        /// Photos to run it on.
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
    /// The tool contract's conformance check: describe, a preview, a run, a cancel.
    Check {
        /// A tool id or the path of a tool's program.
        tool: String,
    },
    /// Shotseer's own test tool (follows the contract; for tests).
    #[command(hide = true)]
    Fake {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// A stand-in for the person cut-out worker (`masks::fake`; for tests).
    #[command(hide = true)]
    FakeMasks,
}

#[derive(Subcommand)]
pub enum SegmentCmd {
    /// List a day's segments.
    List {
        /// A library day folder.
        day: PathBuf,
    },
    /// Name (or rename) segment NUMBER of a day: "02" → "02 Portraits - Botanic Garden". Lightroom is kept in sync.
    Rename {
        /// A library day folder.
        day: PathBuf,
        /// The segment's number.
        number: u32,
        /// Its name ("Portraits").
        #[arg(long)]
        name: Option<String>,
        /// Its place ("Botanic Garden").
        #[arg(long)]
        place: Option<String>,
        /// Show the new folder name; rename nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
}

/// `suggest-edit --style`.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum StyleArg {
    Natural,
    Club,
    ClubSoft,
    GoldenHour,
    GoldenIntoSun,
    GoldenSunBehind,
}

/// `tether --source`.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum SourceArg {
    /// The camera's FTP transfer.
    Ftp,
    /// A camera plugged in over USB (Windows, macOS).
    Usb,
    /// A phone running Shutterdrop.
    Phone,
}

#[derive(Subcommand)]
pub enum PhoneCmd {
    /// The paired phones (name, when each last sent a shot), the port, and whether a code is shown.
    Status,
    /// Show a pairing code for Shutterdrop (6 digits, once, for 5 minutes); the receiver that's running
    /// (Shotseer with Phone chosen, or `shotseer tether --source phone`) accepts it.
    Pair {
        /// Say what would happen; show no code.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Forget a paired phone (by name or id), or every one with --all: its shots are refused until it pairs again. Asks first.
    Forget {
        /// The phone's name or id (from `phone status`).
        phone: Option<String>,
        /// Every paired phone.
        #[arg(long)]
        all: bool,
        /// Say which phones would be forgotten; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum MobileCmd {
    /// On or off, its address, the certificate, what the app reports and the paired phones.
    Status,
    /// Serve the library to paired phones (the app does, while it's open).
    On {
        /// How phones reach it: `auto` (the tunnel's address, which works anywhere, also with WARP;
        /// this network's while the tunnel isn't up), `tunnel` (anywhere only, through Cloudflare)
        /// or `lan` (this network only). Unchanged when not given.
        #[arg(long, value_parser = ["auto", "tunnel", "lan"])]
        mode: Option<String>,
        /// Say what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Stop serving it (paired phones stay paired).
    Off {
        /// Say what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Show a pairing QR code and code (once, for 10 minutes).
    Pair {
        /// Say what would happen; show no code.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// The QR code: the pairing address while a code is shown, else the library's address.
    Qr,
    /// Forget this computer: switch the phone library off, remove its tunnel and names at
    /// Cloudflare (through the DNS broker), revoke every paired phone, delete its keychain entries,
    /// certificate and ACME accounts, and make a new address for next time. Asks first.
    Forget {
        /// Say what would be removed; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Revoke a paired phone (by name or id), or every one with --all. Asks first.
    Revoke {
        /// The phone's name or id (from `mobile status`).
        device: Option<String>,
        /// Every paired phone.
        #[arg(long)]
        all: bool,
        /// Say which phones would be revoked; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

/// How a watermark looks (`watermark add`, `watermark set`).
#[derive(clap::Args)]
pub(crate) struct MarkLook {
    /// Where it sits: bottom-right (default), bottom-left, top-left, top-right or centre.
    #[arg(long)]
    corner: Option<String>,
    /// Its width as a share of the photo's width, 0.02 to 0.6 (default 0.15).
    #[arg(long)]
    size: Option<f64>,
    /// 0.05 to 1 (default 0.8).
    #[arg(long)]
    opacity: Option<f64>,
    /// A soft shadow under it, so it reads on light and dark parts.
    #[arg(long, conflicts_with = "no_shadow")]
    shadow: bool,
    /// No shadow.
    #[arg(long)]
    no_shadow: bool,
}

impl MarkLook {
    fn look(self) -> cli::watermark::Look {
        cli::watermark::Look {
            corner: self.corner,
            size: self.size,
            opacity: self.opacity,
            shadow: if self.shadow {
                Some(true)
            } else if self.no_shadow {
                Some(false)
            } else {
                None
            },
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum LensCmd {
    /// Add a lens profile (an Adobe .lcp, as lens makers ship them), copied into Shotseer's data
    /// folder. It's used for photos taken with that lens: a raw profile when developing from raw, a
    /// JPEG one for what the camera rendered.
    AddProfile {
        /// The .lcp file.
        file: PathBuf,
        /// Check it and say what would be added; copy nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Your lens profiles (numbered), what each covers, and where Shotseer keeps them.
    Profiles,
    /// Remove a lens profile file (by number or file name). Asks first.
    RemoveProfile {
        /// Its number or file name (from `lens profiles`).
        which: String,
        /// Say what would be removed; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum LooksCmd {
    /// Every look: built-in (Club, Club soft, Natural) and yours, with what each does.
    List,
    /// Apply a look to photos, one at a time: made per photo when it follows the people (who is
    /// lifted, faces kept out and fixed, the keep-out and lift checks), else its sliders set. The
    /// crop and angle stay. One saved change per photo (Edit's history has it).
    Apply {
        /// The look's name or id (from `looks list`).
        look: String,
        /// The photos.
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// How much of the look's change from each photo's edit, percent: 0 to 200 (100: as made).
        #[arg(long, default_value_t = 100.0)]
        amount: f32,
        /// Say what each photo would get, with its check; save nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Save a photo's edit as a look of yours (a look of that name is replaced).
    Save {
        /// What to call it.
        name: String,
        /// The photo whose edit it takes.
        #[arg(long)]
        from: PathBuf,
        /// What it carries, comma-separated: profile, light (with Presence: Pop, Sheen, Mist,
        /// Halation), colour, lens, mask (a subject mask following the people makes it per-photo).
        #[arg(long, default_value = "light,colour")]
        tools: String,
        /// Say what would be saved; save nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Rename a look of yours.
    Rename {
        name: String,
        to: String,
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Delete a look of yours. Asks first.
    Delete {
        name: String,
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Mark a look of yours a favourite (listed first), or --off.
    Favourite {
        name: String,
        #[arg(long)]
        off: bool,
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum WatermarkCmd {
    /// Your watermarks (numbered), whether each is on, and where Shotseer keeps its copies.
    List,
    /// Add a watermark: a PNG (its transparency kept), JPEG or SVG (drawn sharp at each export's
    /// size), copied into Shotseer's data folder so deleting the original doesn't lose it; or --text.
    /// It's on (laid on every export and publish) unless --off.
    Add {
        /// The picture (PNG, JPEG or SVG).
        picture: Option<PathBuf>,
        /// A line of text instead of a picture ("© Ana Silva 2026").
        #[arg(long, conflicts_with = "picture")]
        text: Option<String>,
        /// What to call it (default: the file's name, or the text).
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        look: MarkLook,
        /// Keep it, but off until switched on.
        #[arg(long)]
        off: bool,
        /// Say what would be added; copy and change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Switch a watermark (by name or number) on or off, or change how it looks.
    Set {
        /// Its name or number (from `watermark list`).
        which: String,
        /// Lay it on exports and publishing.
        #[arg(long, conflicts_with = "off")]
        on: bool,
        /// Keep it, but don't lay it.
        #[arg(long)]
        off: bool,
        #[command(flatten)]
        look: MarkLook,
        /// Say what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Remove a watermark (by name or number). Asks first.
    Remove {
        /// Its name or number (from `watermark list`).
        which: String,
        /// Say what would be removed; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Remove every watermark (exports and publishing go without). Asks first.
    Clear {
        /// Say what would be removed; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
        /// Don't ask.
        #[arg(long, short = 'y')]
        yes: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum YesNo {
    Yes,
    No,
}

#[derive(Subcommand)]
pub(crate) enum PlacesCmd {
    /// Whether place names are installed, which version and how many places.
    Status,
    /// The place nearest a latitude and longitude (decimal degrees; south and west negative).
    Lookup {
        /// Latitude, -90 to 90.
        #[arg(allow_hyphen_values = true)]
        lat: f64,
        /// Longitude, -180 to 180.
        #[arg(allow_hyphen_values = true)]
        lon: f64,
        /// Only places this close, km.
        #[arg(long, default_value_t = 30.0)]
        km: f64,
    },
    /// A place by name ("Lisbon", "São Paulo"): the most populous of that name.
    Find {
        /// The place's name (several words are one name).
        #[arg(required = true)]
        name: Vec<String>,
    },
    /// Shots with a location and the place nearest each (from the library's catalog).
    List {
        /// The library (default: the photo library in Settings).
        #[arg(long)]
        library: Option<PathBuf>,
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
    },
}

#[derive(Subcommand)]
pub(crate) enum PeopleCmd {
    /// Switch People on (answering whether you use shotseer for paid or commercial work: "no" uses
    /// ArcFace, whose licence is non-commercial research use; "yes" uses SFace) or off.
    Setup {
        /// on or off.
        #[arg(value_enum)]
        state: OnOff,
        /// Do you use shotseer for paid or commercial work?
        #[arg(long, value_enum)]
        commercial: Option<YesNo>,
        /// Accept ArcFace's licence terms without asking (they're printed either way).
        #[arg(long, short = 'y')]
        yes: bool,
        /// Show what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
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
        /// The photo library (default: the saved one).
        library: Option<PathBuf>,
        /// Also list hidden people.
        #[arg(long)]
        all: bool,
    },
    /// Name a person (by number from `list`, or their current name); an empty name clears it.
    Name {
        /// The person: #number from `list`, or their name.
        person: String,
        /// The new name ("" clears it).
        name: String,
        /// The photo library (default: the saved one).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Show what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Merge people who are the same person into the first one named.
    Merge {
        /// Two or more people (#number or name); the first one keeps its name.
        persons: Vec<String>,
        /// The photo library (default: the saved one).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Show what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Forget one person (their name, grouping and faces), or with --all every face, vector, crop
    /// and name of the library.
    Forget {
        /// The person (#number or name).
        person: Option<String>,
        /// Every face, vector, crop and name of the library (and People off).
        #[arg(long)]
        all: bool,
        /// The photo library (default: the saved one).
        #[arg(long)]
        library: Option<PathBuf>,
        /// Don't ask "are you sure?".
        #[arg(long, short = 'y')]
        yes: bool,
        /// Show what would be forgotten; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum RoleArg {
    /// Holds the one library; travel machines send to it.
    Main,
    /// Imports while away; sends to the main library when back home.
    Travel,
    /// Neither (just this computer).
    #[value(alias = "standalone")]
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ThenArg {
    /// Free every copy the main library has verified.
    Free,
    /// Keep the most recent days (Settings › Sync "keep days"), free older ones.
    Recent,
    /// Keep everything.
    #[value(alias = "all")]
    Keep,
}

#[derive(Subcommand)]
pub(crate) enum SyncCmd {
    /// Show this computer's role, its main library / travel machines, and main libraries on the network.
    Status,
    /// Make this computer the main library (others send to it) or a travel machine, or neither.
    Role {
        #[arg(value_enum)]
        role: RoleArg,
        /// Show what would change; change nothing.
        #[arg(long, short = 'n')]
        dry_run: bool,
    },
    /// Main library: serve travel machines (and show a pairing code) until Ctrl+C.
    Serve,
    /// Travel machine: pair with a main library using the code it shows.
    Pair {
        /// The 6-digit code the main library shows.
        code: String,
        /// The main library's host:port (default: find it on the network).
        addr: Option<String>,
    },
    /// Travel machine: send everything new to the main library, then (if you say so) free the space.
    Push {
        /// Then free this machine's verified copies: free, recent, or keep. Without it, a terminal
        /// is asked; with no terminal nothing is freed.
        #[arg(long, value_enum)]
        then: Option<ThenArg>,
    },
}

#[derive(clap::Args, Default)]
pub(crate) struct Overrides {
    /// Photo library folder for this run (--save keeps it as the app's).
    #[arg(long, value_name = "DIR")]
    photos: Option<PathBuf>,
    /// Video library folder for this run (--save keeps it as the app's).
    #[arg(long, value_name = "DIR")]
    videos: Option<PathBuf>,
    /// Skip photos this time.
    #[arg(long)]
    no_photos: bool,
    /// Skip videos this time.
    #[arg(long)]
    no_videos: bool,
    /// RAW only: leave camera JPEGs that have a RAW twin.
    #[arg(long, conflicts_with = "jpeg")]
    raw_only: bool,
    /// Keep camera JPEGs next to RAWs.
    #[arg(long)]
    jpeg: bool,
    /// Don't copy Sony video XML sidecars.
    #[arg(long)]
    no_sidecars: bool,
    /// Name the new video day folders after the event, e.g. "Beach Wedding - Byron Bay"
    /// → 2026/2026-11-21 Beach Wedding - Byron Bay. Prefix "YYYY-MM-DD=" to name one
    /// day only (repeatable). Photos keep plain dated folders.
    #[arg(long = "video-event", value_name = "[DATE=]NAME")]
    video_events: Vec<String>,
    /// Remember --photos, --videos and the RAW/JPEG/sidecar switches as the app's settings.
    #[arg(long)]
    save: bool,
}

impl Overrides {
    /// The switches that --save remembers (otherwise they apply to this run only).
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
    /// One-off switches that are never remembered.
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

/// The command line as clap sees it: the derive's commands, plus `--json` on every command that
/// does something (one flag, one meaning, docs/cli/json.md; `cli::contract` lists each one's shape).
pub(crate) fn command() -> clap::Command {
    fn add_json(c: clap::Command) -> clap::Command {
        let c = c.mut_subcommands(add_json);
        if c.has_subcommands() || c.is_hide_set() || c.get_arguments().any(|a| a.get_id() == "json") {
            return c;
        }
        c.arg(
            clap::Arg::new("json")
                .long("json")
                .action(clap::ArgAction::SetTrue)
                .help("Print the result as JSON (docs/cli/json.md); messages go to stderr"),
        )
    }
    use clap::CommandFactory;
    add_json(Cli::command()).after_long_help(after_help())
}

/// Parse the arguments: help and version as clap prints them, anything else that fails is a usage
/// error (exit 2; a JSON error under --json).
fn parse() -> Cli {
    use clap::FromArgMatches;
    use clap::error::ErrorKind;
    let r = command().try_get_matches().and_then(|m| {
        let mut leaf = &m;
        while let Some((_, sub)) = leaf.subcommand() {
            leaf = sub;
        }
        out::set_json(leaf.try_get_one::<bool>("json").ok().flatten().copied().unwrap_or(false));
        Cli::from_arg_matches(&m)
    });
    match r {
        Ok(c) => c,
        Err(e) => {
            let code = match e.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
                    if e.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand { 2 } else { 0 }
                }
                _ => 2,
            };
            if code == 2 && out::json() {
                let msg = e.to_string();
                let first = msg.lines().next().unwrap_or("bad arguments").trim_start_matches("error: ").to_string();
                std::process::exit(out::report(&fail_hint(Code::Usage, first, "See --help.")));
            }
            let _ = e.print();
            std::process::exit(code);
        }
    }
}

fn main() {
    // The library's warnings, on stderr as plain lines (as before it used `tracing`).
    let level = std::env::var("SHOTSEER_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(tracing_subscriber::filter::LevelFilter::INFO);
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .with_level(false)
        .with_max_level(level)
        .try_init();
    // Before parsing, so even a usage error comes out as JSON (parse() then reads the real flag).
    out::set_json(std::env::args_os().skip(1).take_while(|a| a != "--").any(|a| a == "--json"));
    let cmd = parse().cmd;
    // The product's old name (old_name): this computer's folders and keychain move once, in a release build.
    if !matches!(cmd, Some(Cmd::MigrateName { .. }))
        && let Some(m) = shotseer::old_name::at_start()
    {
        shotseer::old_name::log_user(&m);
    }
    let Some(cmd) = cmd else {
        // `arg_required_else_help` prints help for a bare `shotseer`; this is the belt to its braces.
        std::process::exit(out::report(&fail_hint(Code::Usage, "no command given", "See shotseer --help.")));
    };
    let r = run(cmd);
    out::end_progress();
    if let Err(e) = r {
        std::process::exit(out::report(&e));
    }
}

fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Watch { yes, .. } => cli::import::watch(yes),
        Cmd::Tether { port, source, show_password, .. } => cli::tether::run(port, source, show_password),
        Cmd::Phone { cmd } => cli::tether::phone(cmd),
        Cmd::Mobile { cmd } => cli::mobile::run(cmd),
        Cmd::Segment { cmd } => cli::tether::segment(cmd),
        Cmd::Components { install, only, .. } => cli::components::components(install, only),
        Cmd::Sync { cmd } => cli::sync::sync_cmd(cmd),
        Cmd::People { cmd } => cli::people::run(cmd),
        Cmd::Places { cmd } => match cmd {
            PlacesCmd::Status => cli::places::status(),
            PlacesCmd::Lookup { lat, lon, km, .. } => cli::places::lookup(lat, lon, km),
            PlacesCmd::Find { name, .. } => cli::places::find(name),
            PlacesCmd::List { library, .. } => cli::places::list(library),
            PlacesCmd::Tag { paths, dry_run, .. } => cli::places::tag(paths, dry_run),
        },
        Cmd::Lightroom { cmd: LightroomCmd::Import { catalog, into, dry_run, yes, .. } } => {
            cli::lightroom::import(&catalog, into, dry_run, yes)
        }
        Cmd::Tools { cmd } => match cmd {
            ToolsCmd::List => cli::tools::list(),
            ToolsCmd::Describe { tool, .. } => cli::tools::describe(&tool),
            ToolsCmd::Install { tool, from, no_prepare, .. } => cli::tools::install(&tool, from, no_prepare),
            ToolsCmd::Run { tool, params, set, preset, preview, out, inputs, .. } => {
                cli::tools::run(&tool, params, set, preset, preview, out, inputs)
            }
            ToolsCmd::Check { tool, .. } => cli::tools::check(&tool),
            ToolsCmd::Fake { args } => cli::tools::fake(args),
            ToolsCmd::FakeMasks => std::process::exit(shotseer::masks::fake::main()),
        },
        Cmd::Publish { to: PublishTo::Nexxara { server, cmd } } => match cmd {
            NexxaraCmd::Signin { no_browser, .. } => cli::publish::signin(server, no_browser),
            NexxaraCmd::Signout => cli::publish::signout(server),
            NexxaraCmd::Status => cli::publish::status(server),
            NexxaraCmd::Destinations => cli::publish::destinations(server),
            NexxaraCmd::CreateEdition { company, event, event_id, edition, starts, ends, timezone, dry_run, yes } => {
                cli::publish::create_edition(
                    server,
                    cli::publish::CreateEditionArgs { company, event, event_id, edition, starts, ends, timezone, dry_run, yes },
                )
            }
            NexxaraCmd::EditionWatermark { edition, file, position, opacity, dry_run } => {
                cli::publish::edition_watermark(server, edition, file, position, opacity, dry_run)
            }
            NexxaraCmd::Upload { edition, picks, share, resume, bracket, brackets, replace, dry_run, files } => cli::publish::upload(
                server,
                cli::publish::UploadArgs {
                    edition,
                    picks,
                    files,
                    send: share.send.clone(),
                    share: share.share(),
                    watermark: share.watermark,
                    resume,
                    bracket,
                    brackets,
                    replace,
                    dry_run,
                },
            ),
            NexxaraCmd::Match { edition, picks, send, watermark, dry_run, files } => {
                cli::publish::match_photos(server, edition, picks, files, &send, watermark, dry_run)
            }
            NexxaraCmd::Live { edition, share, source, port, dry_run, yes, .. } => {
                cli::publish::live(server, edition, &share.send, share.share(), share.watermark, source, port, dry_run, yes)
            }
            NexxaraCmd::Jobs => cli::publish::jobs(),
        },
        Cmd::Export { files, picks, out, size, quality, sharpen, no_watermark, replace, skip_existing, dry_run, yes } => {
            let clash = if replace {
                shotseer::develop::export::Clash::Replace
            } else if skip_existing {
                shotseer::develop::export::Clash::Skip
            } else {
                shotseer::develop::export::Clash::KeepBoth
            };
            cli::export::run(files, picks, out, size, quality, sharpen, no_watermark, clash, dry_run, yes)
        }
        Cmd::Looks { cmd } => match cmd {
            LooksCmd::List => cli::looks::list(),
            LooksCmd::Apply { look, files, amount, dry_run, yes } => cli::looks::apply(look, files, amount, dry_run, yes),
            LooksCmd::Save { name, from, tools, dry_run } => cli::looks::save(name, from, tools, dry_run),
            LooksCmd::Rename { name, to, dry_run } => cli::looks::rename(name, to, dry_run),
            LooksCmd::Delete { name, dry_run, yes } => cli::looks::delete(name, dry_run, yes),
            LooksCmd::Favourite { name, off, dry_run } => cli::looks::favourite(name, off, dry_run),
        },
        Cmd::Watermark { cmd } => match cmd {
            WatermarkCmd::List => cli::watermark::list(),
            WatermarkCmd::Add { picture, text, name, look, off, dry_run } => {
                cli::watermark::add(picture, text, name, look.look(), !off, dry_run)
            }
            WatermarkCmd::Set { which, on, off, look, dry_run } => cli::watermark::set(
                &which,
                if on {
                    Some(true)
                } else if off {
                    Some(false)
                } else {
                    None
                },
                look.look(),
                dry_run,
            ),
            WatermarkCmd::Remove { which, dry_run, yes } => cli::watermark::remove(&which, dry_run, yes),
            WatermarkCmd::Clear { dry_run, yes } => cli::watermark::clear(dry_run, yes),
        },
        Cmd::Lens { cmd } => match cmd {
            LensCmd::AddProfile { file, dry_run } => cli::lens::add_profile(&file, dry_run),
            LensCmd::Profiles => cli::lens::profiles(),
            LensCmd::RemoveProfile { which, dry_run, yes } => cli::lens::remove_profile(&which, dry_run, yes),
        },
        Cmd::Config => cli::import::config(),
        Cmd::Info { files, .. } => cli::info::info(files),
        Cmd::Xmp { dir, ai_tags, dry_run, .. } => cli::xmp::run(&dir, ai_tags, dry_run),
        Cmd::Edit { files, .. } => cli::handoff::edit(&files),
        Cmd::Editors => cli::handoff::editors(),
        Cmd::Look { targets, picks, size, out, check, .. } => cli::aiedit::look(targets, picks, size, out, check),
        Cmd::SuggestEdit { file, params, auto, style, reason, no_check, no_fix, dry_run, yes, .. } => {
            let style = match style {
                StyleArg::Natural => shotseer::develop::suggest::Style::Natural,
                StyleArg::Club => shotseer::develop::suggest::Style::Club,
                StyleArg::ClubSoft => shotseer::develop::suggest::Style::ClubSoft,
                StyleArg::GoldenHour => shotseer::develop::suggest::Style::GoldenHour,
                StyleArg::GoldenIntoSun => shotseer::develop::suggest::Style::GoldenBacklit,
                StyleArg::GoldenSunBehind => shotseer::develop::suggest::Style::GoldenFrontlit,
            };
            cli::aiedit::suggest_edit(file, params, auto, style, reason, !no_check, !no_fix, dry_run, yes)
        }
        Cmd::Render { file, suggested, out, size, camera_picture, check, hdr } => {
            cli::aiedit::render(file, suggested, out, size, camera_picture, check, hdr)
        }
        Cmd::MigrateKeepouts { targets, dry_run, yes } => cli::aiedit::migrate_keepouts(targets, dry_run, yes),
        Cmd::MigrateName { libraries, dry_run, .. } => cli::migrate::migrate_name(libraries, dry_run),
        Cmd::Suggestions { day, .. } => cli::aiedit::suggestions(day),
        Cmd::ApplySuggestion { files, day, dry_run, yes, .. } => cli::aiedit::apply_suggestion(files, day, dry_run, yes),
        Cmd::DismissSuggestion { files, day, dry_run, .. } => cli::aiedit::dismiss_suggestion(files, day, dry_run),
        Cmd::Subjects { file, set, dry_run, yes, .. } => cli::aiedit::subjects(file, set, dry_run, yes),
        Cmd::OpenIn { editor, files, .. } => cli::handoff::open_in(editor, &files),
        Cmd::Merge { scan, dumps, named, export_folders, library, exports, lightroom, undo, verbose, dry_run, yes, .. } => {
            cli::tidy::run_merge(scan, dumps, named, export_folders, library, exports, lightroom, undo, verbose, dry_run, yes)
        }
        Cmd::Cull { dir, no_faces, .. } => cli::cull::run_cull(&dir, !no_faces),
        Cmd::Coverage { day, names, save, dry_run, .. } => cli::cull::coverage(&day, names, save, dry_run),
        Cmd::Stack { files, top, dry_run, .. } => cli::cull::stack(&files, top.as_deref(), dry_run),
        Cmd::Unstack { files, dry_run, .. } => cli::cull::unstack(&files, dry_run),
        Cmd::Clocks { cmd, library } => cli::cull::clocks(cmd, library),
        Cmd::Profile { cmd, library } => cli::cull::profile(cmd, library),
        Cmd::Dust { dir, state, no_save, remove, dry_run, yes, sheet, .. } => {
            cli::dust::run_dust(&dir, state.as_deref(), no_save, remove, dry_run, yes, sheet.as_deref())
        }
        Cmd::ExportsReorg { exports, library, name_days, lightroom, verbose, dry_run, yes, .. } => {
            cli::tidy::run_exports_reorg(&exports, &library, name_days, lightroom.as_deref(), verbose, dry_run, yes)
        }
        Cmd::Search { phrase, library, limit, .. } => cli::find::search(phrase, library, limit),
        Cmd::Similar { file, limit, duplicates, library, window, min, .. } => {
            cli::find::similar(file, limit, duplicates, library, window, min)
        }
        Cmd::Collections { cmd, library } => cli::find::collections(cmd, library),
        Cmd::Catalog { library, offline, .. } => cli::find::catalog(library, offline),
        Cmd::Stats { library, .. } => cli::find::stats(library),
        Cmd::Duplicates { places, library, near, .. } => cli::find::duplicates(places, library, near),
        Cmd::Reattach { library, dry_run, .. } => cli::find::reattach(library, dry_run),
        Cmd::Keywords { files, add, remove, clear, iptc, dry_run, .. } => cli::find::keywords(files, add, remove, clear, iptc, dry_run),
        Cmd::Mark { files, flag, stars, label, dry_run } => cli::find::mark(files, flag, stars, label, dry_run),
        Cmd::Completions { shell } => cli::find::completions(shell),
        Cmd::Index { library, exports, limit, tag, .. } => cli::ai::index(library, exports, limit, tag),
        Cmd::Picks { library, exports, out, dry_run, .. } => cli::ai::picks(library, exports, out, dry_run),
        Cmd::Import { source, o, dry_run, yes, .. } => cli::import::run_import(source, o, dry_run, yes, Mode::Copy, true).map(|_| ()),
        Cmd::Organize { source, recursive, o, dry_run, yes, .. } => {
            cli::import::run_import(Some(source), o, dry_run, yes, Mode::Move, recursive).map(|_| ())
        }
    }
}
