//! Write a 512 px upright preview JPEG for every RAW in the listed day folders.
//! `cargo run --release --example previews -- <days.tsv> <outdir>` (first column = folder).
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use rayon::prelude::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let days: Vec<String> = std::fs::read_to_string(&a[1]).unwrap().lines().map(|l| l.split('\t').next().unwrap().to_string()).collect();
    let out = std::path::PathBuf::from(&a[2]);
    let files: Vec<std::path::PathBuf> = days
        .iter()
        .flat_map(|d| std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()))
        .filter(|p| matches!(siftshot::media::classify(p), Some(siftshot::media::Kind::Raw)))
        .collect();
    let done = std::sync::atomic::AtomicUsize::new(0);
    files.par_iter().for_each(|p| {
        let day = p.parent().unwrap().file_name().unwrap().to_string_lossy().to_string();
        let dst = out.join(&day).join(format!("{}.jpg", p.file_stem().unwrap().to_string_lossy()));
        if !dst.exists()
            && let Some(img) = siftshot::preview::decode(p, std::env::var("PREVIEW_PX").ok().and_then(|v| v.parse().ok()).unwrap_or(512))
        {
            std::fs::create_dir_all(dst.parent().unwrap()).ok();
            img.save(&dst).ok();
        }
        let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n.is_multiple_of(1000) {
            eprintln!("{n}/{}", files.len());
        }
    });
}
