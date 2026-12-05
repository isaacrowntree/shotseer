//! cullbench: culling cost on a folder, the way the app culls a day (T10–T12 in
//! docs/research/best-in-class-2026-11-27.md).
//!
//! ```text
//! cullbench <day-folder> [--n N] [--json <file>]
//! ```
//! - classical measures (blur, misfire, dHash): one thread per photo for p50/p95, then all cores (ms/shot);
//! - `cull::analyse` (stacks, verdicts) on the result;
//! - faces too when the face models and runtime are installed (`faces::Engine::load`): per shot and per 1,000.
//!
//! A fresh cache file each time (cold), never the app's own `cull-v5.json`.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
#[path = "perfkit/mod.rs"]
mod perfkit;

use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let json_out = perfkit::json_arg(&mut a);
    let n: usize = perfkit::opt(&mut a, "--n").and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
    let dir = PathBuf::from(a.first().expect("usage: cullbench <day-folder> [--n N] [--json <file>]"));
    let items = shotseer::browse::day_items(&dir);
    let mut paths: Vec<PathBuf> = shotseer::browse::shots_from(&items).iter().filter_map(|(_, f)| shotseer::cull::primary(f)).collect();
    paths.truncate(n);
    let tmp = std::env::temp_dir().join(format!("shotseer-cullbench-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    println!("{} shots in {}, {} threads", paths.len(), dir.display(), rayon::current_num_threads());

    // One at a time: the latency of one photo's measures.
    let one: Vec<f64> = paths
        .iter()
        .take(32)
        .map(|p| {
            let t = Instant::now();
            let _ = shotseer::cull::measure(p);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    let one = perfkit::stats(&one);
    // All cores, cold cache (as the app's first open of a day).
    let mut cache = shotseer::cull::Cache::load_from(&tmp.join("classical.json"));
    let t = Instant::now();
    let signals = shotseer::cull::measure_all(&paths, &mut cache);
    let all_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    let report = shotseer::cull::analyse(&signals, &shotseer::cull::Options::default());
    let analyse_ms = t.elapsed().as_secs_f64() * 1e3;
    let per_shot = all_ms / paths.len().max(1) as f64;
    println!(
        "classical: one photo p50 {:.1} ms p95 {:.1} ms; all cores {per_shot:.2} ms/shot ({:.1} s per 1,000); analyse {analyse_ms:.0} ms; {} stacks",
        one.p50,
        one.p95,
        per_shot,
        report.stacks.len()
    );

    // Faces, where this machine has them.
    let faces = shotseer::faces::Engine::load().map(|e| {
        let mut cache = shotseer::cull::Cache::load_from(&tmp.join("faces.json"));
        let t = Instant::now();
        let _ = shotseer::cull::measure_all_with(&paths, &mut cache, Some(&e));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let per = ms / paths.len().max(1) as f64;
        println!("classical + faces: {per:.2} ms/shot ({:.1} s per 1,000)", per);
        json!({ "engine": e.id(), "ms_per_shot": per, "s_per_1000": per })
    });
    if faces.is_none() {
        println!("faces: not available on this machine (no face engine installed)");
    }
    let _ = std::fs::remove_dir_all(&tmp);
    perfkit::write_json(
        json_out.as_ref(),
        json!({
            "bench": "cullbench", "shots": paths.len(),
            "classical": { "one_ms": one, "all_cores_ms_per_shot": per_shot, "s_per_1000": per_shot, "analyse_ms": analyse_ms, "stacks": report.stacks.len() },
            "faces": faces,
        }),
    );
}
