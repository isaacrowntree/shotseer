//! Culling a folder (`cull`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;

/// `cull --json`: the cull's suggestions in the app's words (Suggested, never "Pick"), beside the
/// marks you set yourself.
#[derive(Serialize, JsonSchema)]
pub struct CullOut {
    /// Every shot (a RAW+JPEG pair is one shot, by its primary file), in time order.
    pub shots: Vec<ShotOut>,
    /// Bursts and brackets, by shot name, with the suggested best.
    pub stacks: Vec<StackOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShotOut {
    pub name: String,
    pub path: PathBuf,
    pub verdict: VerdictOut,
    /// Your own flag, stars and label (never set by the cull).
    pub marks: MarksOut,
    /// The measurements behind the verdict (sharpness, exposure, faces…; for tuning, may grow).
    #[schemars(with = "serde_json::Value")]
    pub signals: serde_json::Value,
}

#[derive(Serialize, JsonSchema)]
pub struct VerdictOut {
    /// Suggested: a stack's best or a good single shot. A suggestion, not a pick.
    pub suggested: bool,
    pub blurry: bool,
    pub misfire: bool,
    pub eyes_closed: bool,
    pub soft_face: bool,
    /// 0–1 within its stack/day, for sorting.
    pub score: f32,
    /// Index into `stacks`.
    pub stack: Option<usize>,
    pub reasons: Vec<String>,
}

#[derive(Serialize, JsonSchema, Clone, Default)]
pub struct MarksOut {
    /// "pick", "reject" or null.
    pub flag: Option<String>,
    /// 1–5, or null.
    pub stars: Option<u8>,
    /// Red, Yellow, Green, Blue, Purple or null.
    pub label: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct StackOut {
    /// "burst" or "bracket".
    pub kind: String,
    pub members: Vec<String>,
    pub best: String,
}

/// The user's marks of these files (from their library; none outside one).
struct Marks;
impl Marks {
    fn of(paths: &[PathBuf]) -> Vec<MarksOut> {
        let Some(root) = paths.first().and_then(|p| siftshot::library::root_of(&std::path::absolute(p).unwrap_or(p.clone()))) else {
            return vec![MarksOut::default(); paths.len()];
        };
        let (flags, stars, labels) =
            (siftshot::library::load_flags(&root), siftshot::library::load_ratings(&root), siftshot::library::load_labels(&root));
        paths
            .iter()
            .map(|p| {
                let abs = std::path::absolute(p).unwrap_or(p.clone());
                let rel = abs.strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                MarksOut { flag: flags.get(&rel).cloned(), stars: stars.get(&rel).copied(), label: labels.get(&rel).cloned() }
            })
            .collect()
    }
}

pub fn run_cull(dir: &std::path::Path, faces: bool) -> Result<()> {
    use siftshot::cull;
    let items = siftshot::browse::day_items(dir);
    let mut groups: std::collections::BTreeMap<String, Vec<&siftshot::media::Item>> = Default::default();
    for i in items.iter().filter(|i| !i.kind.is_video()) {
        groups.entry(i.group.clone()).or_default().push(i);
    }
    let mut shots: Vec<(String, PathBuf)> = groups
        .values()
        .filter_map(|f| cull::primary(f).map(|p| (p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p)))
        .collect();
    shots.sort_by_key(|(_, p)| siftshot::media::Item::from_path(p).map(|i| i.taken));
    let started = std::time::Instant::now();
    let mut cache = cull::Cache::load();
    let paths: Vec<PathBuf> = shots.iter().map(|(_, p)| p.clone()).collect();
    // Face checks when the face engine is there (macOS: built in; elsewhere the face-models component).
    let engine = if faces { siftshot::faces::Engine::load() } else { None };
    if faces && engine.is_none() {
        eprintln!("Face checks are off: install the face models with `siftshot components --install`.");
    }
    let signals = cull::measure_all_with(&paths, &mut cache, engine.as_ref());
    cache.save();
    let report = cull::analyse(&signals, &cull::Options::default());
    let marks = Marks::of(&paths);
    if out::json() {
        let names = |ix: &[usize]| ix.iter().map(|&i| shots[i].0.clone()).collect::<Vec<_>>();
        let o = CullOut {
            shots: shots
                .iter()
                .zip(&signals)
                .zip(&report.verdicts)
                .zip(&marks)
                .map(|((((name, path), s), v), m)| ShotOut {
                    name: name.clone(),
                    path: path.clone(),
                    verdict: VerdictOut {
                        suggested: v.pick,
                        blurry: v.blurry,
                        misfire: v.misfire,
                        eyes_closed: v.eyes_closed,
                        soft_face: v.soft_face,
                        score: v.score,
                        stack: v.stack,
                        reasons: v.reasons.clone(),
                    },
                    marks: m.clone(),
                    signals: serde_json::to_value(s).unwrap_or_default(),
                })
                .collect(),
            stacks: report
                .stacks
                .iter()
                .map(|st| StackOut {
                    kind: format!("{:?}", st.kind).to_lowercase(),
                    members: names(&st.members),
                    best: shots[st.best].0.clone(),
                })
                .collect(),
        };
        return out::emit("cull", &o);
    }
    let v = &report.verdicts;
    say!(
        "{} shots in {:.1}s: {} stacks ({} bursts, {} brackets), {} suggested, {} picked by you, {} blurry, {} misfires, {} eyes closed, {} soft faces",
        shots.len(),
        started.elapsed().as_secs_f32(),
        report.stacks.len(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Burst).count(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Bracket).count(),
        v.iter().filter(|x| x.pick).count(),
        marks.iter().filter(|m| m.flag.as_deref() == Some("pick")).count(),
        v.iter().filter(|x| x.blurry).count(),
        v.iter().filter(|x| x.misfire).count(),
        v.iter().filter(|x| x.eyes_closed).count(),
        v.iter().filter(|x| x.soft_face).count()
    );
    for st in &report.stacks {
        let names: Vec<String> =
            st.members.iter().map(|&i| if i == st.best { format!("[{}]", shots[i].0) } else { shots[i].0.clone() }).collect();
        say!("  {:?} x{}: {}", st.kind, st.members.len(), names.join(" "));
    }
    for (i, x) in v.iter().enumerate().filter(|(_, x)| x.blurry || x.misfire || x.eyes_closed || x.soft_face) {
        let what = if x.misfire {
            "MISFIRE  "
        } else if x.blurry {
            "blurry   "
        } else if x.eyes_closed {
            "eyes shut"
        } else {
            "soft face"
        };
        say!("  {what} {}: {}", shots[i].0, x.reasons.join("; "));
    }
    Ok(())
}

/// The cull's measurements of `paths` (cached; faces when the face engine is there).
fn signals_of(paths: &[PathBuf]) -> Vec<Option<siftshot::cull::Signals>> {
    let mut cache = siftshot::cull::Cache::load();
    let engine = siftshot::faces::Engine::load();
    let s = siftshot::cull::measure_all_with(paths, &mut cache, engine.as_ref());
    cache.save();
    s
}

/// `coverage --json`: who's covered on a day.
#[derive(Serialize, JsonSchema)]
pub struct CoverageOut {
    pub day: PathBuf,
    /// `--names` was kept as the day's list (false on a dry run).
    pub saved: bool,
    pub dry_run: bool,
    /// Each name on the list, in its order (empty: the day has no list).
    pub people: Vec<siftshot::coverage::Covered>,
}

/// The library a day folder belongs to.
fn library_of_day(day: &std::path::Path) -> Result<PathBuf> {
    if !day.is_dir() {
        return Err(fail(Code::NotFound, format!("{} isn't a folder", day.display())));
    }
    let abs = std::path::absolute(day)?;
    siftshot::library::root_of(&abs.join("x"))
        .ok_or_else(|| fail(Code::NotALibrary, format!("{} isn't in a siftshot library", day.display())))
}

/// `siftshot coverage DAY [--names …] [--save] [--dry-run]` (E-A2).
pub fn coverage(day: &std::path::Path, names: Option<String>, save: bool, dry_run: bool) -> Result<()> {
    use siftshot::coverage;
    let lib = library_of_day(day)?;
    let names = names.map(|n| coverage::parse_names(&n));
    let saved = match (&names, save) {
        (Some(n), true) if !dry_run => {
            coverage::set_list(&lib, day, n)?;
            true
        }
        (None, true) => return Err(fail(Code::Usage, "--save needs --names")),
        _ => false,
    };
    let people = coverage::check_day(day, names, &signals_of)?;
    if save {
        say!("{} the day's list.", if saved { "Kept as" } else { "Would be kept as" });
    }
    if out::json() {
        return out::emit("coverage", &CoverageOut { day: day.to_path_buf(), saved, dry_run, people });
    }
    if people.is_empty() {
        say!("No coverage list for this day: give one with --names \"Ann, Ben\" (--save keeps it).");
    }
    for c in &people {
        let mark = match c.status {
            coverage::Status::Covered => "✓",
            coverage::Status::NotPicked => "~",
            _ => "✗",
        };
        say!("{mark} {}: {}", c.name, c.note);
    }
    Ok(())
}

/// The photos, absolute, and the one library they're all in.
fn photos_in_library(files: &[PathBuf]) -> Result<(PathBuf, Vec<PathBuf>)> {
    let mut lib: Option<PathBuf> = None;
    let mut abs = vec![];
    for f in files {
        if !f.is_file() {
            return Err(fail(Code::NotFound, format!("{} isn't there", f.display())));
        }
        let a = std::path::absolute(f)?;
        let root = siftshot::library::root_of(&a)
            .ok_or_else(|| fail(Code::NotALibrary, format!("{} isn't in a siftshot library", f.display())))?;
        match &lib {
            Some(l) if *l != root => return Err(fail(Code::Usage, "the photos are in different libraries")),
            Some(_) => {}
            None => lib = Some(root),
        }
        abs.push(a);
    }
    let lib = lib.ok_or_else(|| fail(Code::Usage, "no photos given"))?;
    Ok((lib, abs))
}

/// `stack --json`.
#[derive(Serialize, JsonSchema)]
pub struct StackChangeOut {
    pub dry_run: bool,
    /// The new stack's id (null on a dry run).
    pub stack: Option<String>,
    /// The photo that stands for it.
    pub top: PathBuf,
    pub photos: Vec<PathBuf>,
}

/// `unstack --json`.
#[derive(Serialize, JsonSchema)]
pub struct UnstackOut {
    pub dry_run: bool,
    /// The photos now (or, on a dry run, that would be) on their own.
    pub photos: Vec<PathBuf>,
}

/// `siftshot stack FILES… [--top FILE] [--dry-run]`.
pub fn stack(files: &[PathBuf], top: Option<&std::path::Path>, dry_run: bool) -> Result<()> {
    let (lib, photos) = photos_in_library(files)?;
    let top = match top {
        Some(t) => {
            let t = std::path::absolute(t)?;
            if !photos.contains(&t) {
                return Err(fail(Code::Usage, format!("--top {} isn't one of the photos", t.display())));
            }
            t
        }
        None => photos[0].clone(),
    };
    let id = if dry_run { None } else { Some(siftshot::stacks::stack(&lib, &photos, Some(&top))?) };
    say!(
        "{} {} photos{}.",
        if dry_run { "Would stack" } else { "Stacked" },
        photos.len(),
        id.as_ref().map(|i| format!(" ({i})")).unwrap_or_default()
    );
    if out::json() {
        out::emit("stack", &StackChangeOut { dry_run, stack: id, top, photos })?;
    }
    Ok(())
}

/// `siftshot unstack FILES… [--dry-run]`.
pub fn unstack(files: &[PathBuf], dry_run: bool) -> Result<()> {
    let (lib, photos) = photos_in_library(files)?;
    if !dry_run {
        siftshot::stacks::unstack(&lib, &photos)?;
    }
    let n = photos.len();
    say!(
        "{} photo{} {} on {} own{}.",
        n,
        if n == 1 { "" } else { "s" },
        if dry_run {
            "would be"
        } else if n == 1 {
            "is"
        } else {
            "are"
        },
        if n == 1 { "its" } else { "their" },
        if dry_run { "" } else { " now" }
    );
    if out::json() {
        out::emit("unstack", &UnstackOut { dry_run, photos })?;
    }
    Ok(())
}

/// `clocks list --json`: each body's offset.
#[derive(Serialize, JsonSchema)]
pub struct ClocksOut {
    pub library: PathBuf,
    /// Body (make, model, #serial) → milliseconds added to its times.
    pub offsets: siftshot::timeline::Offsets,
}

/// `clocks match --json`: the body moved and its offset now.
#[derive(Serialize, JsonSchema)]
pub struct ClockMatchOut {
    pub library: PathBuf,
    pub dry_run: bool,
    #[serde(flatten)]
    pub lined_up: siftshot::timeline::LinedUp,
}

/// `clocks reset --json`.
#[derive(Serialize, JsonSchema)]
pub struct ClockResetOut {
    pub library: PathBuf,
    pub dry_run: bool,
    /// The offsets forgotten (or, on a dry run, that would be).
    pub forgotten: siftshot::timeline::Offsets,
}

/// `siftshot clocks list|match A B|reset [--library L]` (E-A7).
pub fn clocks(cmd: crate::ClocksCmd, library: Option<PathBuf>) -> Result<()> {
    use crate::ClocksCmd;
    use siftshot::timeline;
    let lib = match (library, &cmd) {
        (Some(l), _) => crate::cli::find::library_or_default(Some(l))?,
        (None, ClocksCmd::Match { reference, .. }) => photos_in_library(std::slice::from_ref(reference))?.0,
        _ => crate::cli::find::library_or_default(None)?,
    };
    match cmd {
        ClocksCmd::Match { reference, other, dry_run } => {
            let (_, p) = photos_in_library(&[reference, other])?;
            let l = timeline::line_up_preview(&lib, &p[0], &p[1]).map_err(|e| fail(Code::Usage, format!("{e:#}")))?;
            if !dry_run {
                timeline::line_up(&lib, &p[0], &p[1])?;
            }
            say!("{} {} {:+.3} s to match {}.", l.body, if dry_run { "would run" } else { "now runs" }, l.offset_ms / 1000.0, l.with);
            if out::json() {
                out::emit("clocks match", &ClockMatchOut { library: lib, dry_run, lined_up: l })?;
            }
        }
        ClocksCmd::Reset { dry_run, yes } => {
            let forgotten = timeline::load(&lib);
            if dry_run {
                say!("Would forget {} camera clock offset(s) in {}.", forgotten.len(), lib.display());
            } else {
                if !forgotten.is_empty() {
                    out::confirm(&format!("Forget {} camera clock offset(s) in {}?", forgotten.len(), lib.display()), yes)?;
                }
                timeline::reset(&lib)?;
                say!("Every camera's clock is as the camera wrote it again.");
            }
            if out::json() {
                out::emit("clocks reset", &ClockResetOut { library: lib, dry_run, forgotten })?;
            }
        }
        ClocksCmd::List => {
            let offsets = timeline::load(&lib);
            if out::json() {
                return out::emit("clocks list", &ClocksOut { library: lib, offsets });
            }
            if offsets.is_empty() {
                say!("No camera clocks lined up in {}.", lib.display());
            }
            for (body, ms) in offsets {
                say!("{body}: {:+.3} s", ms as f64 / 1000.0);
            }
        }
    }
    Ok(())
}

/// `profile reset|export|import|learn --json`: what changed, and the profile after it.
#[derive(Serialize, JsonSchema)]
pub struct ProfileChangeOut {
    pub dry_run: bool,
    /// What was done (or, on a dry run, would be), in words.
    pub done: String,
    /// The profile as it is now (unchanged on a dry run).
    #[serde(flatten)]
    pub profile: siftshot::ml::profile::ProfileInfo,
}

fn say_profile(i: &siftshot::ml::profile::ProfileInfo) {
    say!("{}", i.path);
    if i.learned {
        say!("Learned from {} picks ({} photos){}", i.picks, i.trained_on, i.from.as_ref().map(|f| format!(", {f}")).unwrap_or_default());
    } else {
        say!("Nothing learned yet{}.", if i.since_ms.is_some() { " since the reset" } else { "" });
    }
    say!(
        "Keeps about {}% of a day; learning from your picks: {}",
        (i.keep_share.unwrap_or(0.15) * 100.0).round(),
        if i.learning { "on" } else { "off" }
    );
}

/// `siftshot profile show|reset|export F|import F|learn on|off [--library L]` (E-A5).
pub fn profile(cmd: crate::ProfileCmd, library: Option<PathBuf>) -> Result<()> {
    use crate::ProfileCmd;
    use siftshot::ml::profile;
    let lib = crate::cli::find::library_or_default(library)?;
    let (command, dry_run, done) = match cmd {
        ProfileCmd::Show => {
            let i = profile::info(&lib);
            if out::json() {
                return out::emit("profile show", &i);
            }
            say_profile(&i);
            return Ok(());
        }
        ProfileCmd::Reset { dry_run, yes } => {
            if !dry_run {
                out::confirm(&format!("Forget what the culling profile of {} learned?", lib.display()), yes)?;
                profile::reset(&lib)?;
            }
            ("profile reset", dry_run, "Forgot what it learned: it learns again only from picks made from now on.".to_string())
        }
        ProfileCmd::Export { file, dry_run } => {
            profile::exportable(&lib).map_err(|e| fail(Code::Failed, format!("{e:#}")))?;
            if !dry_run {
                profile::export(&lib, &file)?;
            }
            ("profile export", dry_run, format!("Saved to {}.", file.display()))
        }
        ProfileCmd::Import { file, dry_run, yes } => {
            if !file.is_file() {
                return Err(fail(Code::NotFound, format!("{} isn't there", file.display())));
            }
            profile::read(&file).map_err(|e| fail(Code::Usage, format!("{e:#}")))?;
            if !dry_run {
                out::confirm(&format!("Use the profile in {} instead of this library's?", file.display()), yes)?;
                profile::import(&lib, &file)?;
            }
            ("profile import", dry_run, format!("Using the profile in {} (learning off until switched on).", file.display()))
        }
        ProfileCmd::Learn { on, dry_run } => {
            let on = matches!(on, crate::OnOff::On);
            if !dry_run {
                profile::set_learning(&lib, on)?;
            }
            ("profile learn", dry_run, format!("Learning from your picks: {}.", if on { "on" } else { "off" }))
        }
    };
    let profile = profile::info(&lib);
    say!("{}{done}", if dry_run { "Would be done: " } else { "" });
    if out::json() {
        return out::emit(command, &ProfileChangeOut { dry_run, done, profile });
    }
    say_profile(&profile);
    Ok(())
}
