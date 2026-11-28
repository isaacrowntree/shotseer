//! Culling a folder (`cull`).

use crate::*;

pub fn run_cull(dir: &std::path::Path, json: bool, faces: bool) -> Result<()> {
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
    if faces && engine.is_none() && !json {
        eprintln!("Face checks are off: install the face models with `siftshot components --install`.");
    }
    let signals = cull::measure_all_with(&paths, &mut cache, engine.as_ref());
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
        "{} shots in {:.1}s: {} stacks ({} bursts, {} brackets), {} picks, {} blurry, {} misfires, {} eyes closed, {} soft faces",
        shots.len(),
        started.elapsed().as_secs_f32(),
        report.stacks.len(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Burst).count(),
        report.stacks.iter().filter(|s| s.kind == cull::StackKind::Bracket).count(),
        v.iter().filter(|x| x.pick).count(),
        v.iter().filter(|x| x.blurry).count(),
        v.iter().filter(|x| x.misfire).count(),
        v.iter().filter(|x| x.eyes_closed).count(),
        v.iter().filter(|x| x.soft_face).count()
    );
    for st in &report.stacks {
        let names: Vec<String> =
            st.members.iter().map(|&i| if i == st.best { format!("[{}]", shots[i].0) } else { shots[i].0.clone() }).collect();
        println!("  {:?} x{}: {}", st.kind, st.members.len(), names.join(" "));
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
        println!("  {what} {}: {}", shots[i].0, x.reasons.join("; "));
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

/// `siftshot coverage DAY [--names …] [--save] [--json]` (E-A2).
pub fn coverage(day: &std::path::Path, names: Option<String>, save: bool, json: bool) -> Result<()> {
    use siftshot::coverage;
    let lib = siftshot::library::root_of(&day.join("x")).ok_or_else(|| anyhow::anyhow!("{} isn't in a library", day.display()))?;
    let names = names.map(|n| coverage::parse_names(&n));
    if save {
        let Some(n) = &names else { bail!("--save needs --names") };
        coverage::set_list(&lib, day, n)?;
    }
    let out = coverage::check_day(day, names, &signals_of)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if out.is_empty() {
        println!("No coverage list for this day: give one with --names \"Ann, Ben\" (--save keeps it).");
    }
    for c in &out {
        let mark = match c.status {
            coverage::Status::Covered => "✓",
            coverage::Status::NotPicked => "~",
            _ => "✗",
        };
        println!("{mark} {}: {}", c.name, c.note);
    }
    Ok(())
}

fn library_of(files: &[PathBuf]) -> Result<PathBuf> {
    let f = files.first().ok_or_else(|| anyhow::anyhow!("no photos given"))?;
    let abs = std::path::absolute(f)?;
    siftshot::library::root_of(&abs).ok_or_else(|| anyhow::anyhow!("{} isn't in a library", f.display()))
}

fn absolute(files: &[PathBuf]) -> Result<Vec<PathBuf>> {
    files.iter().map(|f| Ok(std::path::absolute(f)?)).collect()
}

/// `siftshot stack FILES… [--top FILE]`.
pub fn stack(files: &[PathBuf], top: Option<&std::path::Path>) -> Result<()> {
    let lib = library_of(files)?;
    let top = top.map(std::path::absolute).transpose()?;
    let id = siftshot::stacks::stack(&lib, &absolute(files)?, top.as_deref())?;
    println!("Stacked {} photos ({id}).", files.len());
    Ok(())
}

/// `siftshot unstack FILES…`.
pub fn unstack(files: &[PathBuf]) -> Result<()> {
    let lib = library_of(files)?;
    siftshot::stacks::unstack(&lib, &absolute(files)?)?;
    println!(
        "{} photo{} on {} own now.",
        files.len(),
        if files.len() == 1 { "" } else { "s" },
        if files.len() == 1 { "its" } else { "their" }
    );
    Ok(())
}

/// `siftshot clocks [match A B | reset] [--library L] [--json]` (E-A7).
pub fn clocks(cmd: Option<crate::ClocksCmd>, library: Option<PathBuf>, json: bool) -> Result<()> {
    use siftshot::timeline;
    let lib = match (&library, &cmd) {
        (Some(l), _) => l.clone(),
        (None, Some(crate::ClocksCmd::Match { reference, .. })) => library_of(std::slice::from_ref(reference))?,
        _ => crate::cli::find::library_or_default(None)?,
    };
    match cmd {
        Some(crate::ClocksCmd::Match { reference, other }) => {
            let l = timeline::line_up(&lib, &std::path::absolute(reference)?, &std::path::absolute(other)?)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&l)?);
            } else {
                println!("{} now runs {:+.3} s to match {}.", l.body, l.offset_ms / 1000.0, l.with);
            }
        }
        Some(crate::ClocksCmd::Reset) => {
            timeline::reset(&lib)?;
            println!("Every camera's clock is as the camera wrote it again.");
        }
        None => {
            let o = timeline::load(&lib);
            if json {
                println!("{}", serde_json::to_string_pretty(&o)?);
            } else if o.is_empty() {
                println!("No camera clocks lined up in {}.", lib.display());
            } else {
                for (body, ms) in o {
                    println!("{body}: {:+.3} s", ms as f64 / 1000.0);
                }
            }
        }
    }
    Ok(())
}

/// `siftshot profile [reset | export F | import F | learn on|off] [--library L] [--json]` (E-A5).
pub fn profile(cmd: Option<crate::ProfileCmd>, library: Option<PathBuf>, json: bool) -> Result<()> {
    use siftshot::ml::profile;
    let lib = crate::cli::find::library_or_default(library)?;
    match cmd {
        Some(crate::ProfileCmd::Reset) => profile::reset(&lib)?,
        Some(crate::ProfileCmd::Export { file }) => {
            profile::export(&lib, &file)?;
            println!("Saved to {}", file.display());
        }
        Some(crate::ProfileCmd::Import { file }) => {
            profile::import(&lib, &file)?;
        }
        Some(crate::ProfileCmd::Learn { on }) => profile::set_learning(&lib, on == "on")?,
        None => {}
    }
    let i = profile::info(&lib);
    if json {
        println!("{}", serde_json::to_string_pretty(&i)?);
    } else {
        println!("{}", i.path);
        if i.learned {
            println!("Learned from {} picks ({} photos){}", i.picks, i.trained_on, i.from.map(|f| format!(", {f}")).unwrap_or_default());
        } else {
            println!("Nothing learned yet{}.", if i.since_ms.is_some() { " since the reset" } else { "" });
        }
        println!(
            "Keeps about {}% of a day; learning from your picks: {}",
            (i.keep_share.unwrap_or(0.15) * 100.0).round(),
            if i.learning { "on" } else { "off" }
        );
    }
    Ok(())
}
