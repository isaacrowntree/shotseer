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
