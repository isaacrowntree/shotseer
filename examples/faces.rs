//! Face analysis cost per photo: `cargo run --release --example faces -- <folder> [n]`.
//! Times the 1/4-scale decode alone, then the face engine on it (single-threaded and on all
//! cores), and prints what the faces look like. Reads the folder only.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use rayon::prelude::*;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(&a[1]);
    let n: usize = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(40);
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| matches!(siftshot::media::classify(p), Some(siftshot::media::Kind::Raw | siftshot::media::Kind::Jpeg)))
        .collect();
    files.sort();
    files.truncate(n);
    let t = Instant::now();
    let Some(engine) = siftshot::faces::Engine::load() else {
        eprintln!("no face engine");
        return;
    };
    println!("engine {} loaded in {:.2}s", engine.id(), t.elapsed().as_secs_f32());
    // Warm the file cache, so the timings below are decode + faces, not the disk.
    files.par_iter().for_each(|p| drop(std::fs::read(p)));
    let t = Instant::now();
    let imgs: Vec<_> = files.iter().filter_map(|p| siftshot::preview::decode_at_least(p, 1024).map(|i| (p, i))).collect();
    let dec = t.elapsed().as_secs_f32() / imgs.len() as f32;
    let t = Instant::now();
    let mut faces = 0;
    for (p, img) in &imgs {
        faces += engine.analyse(p, img).map(|s| s.faces.len()).unwrap_or(0);
    }
    let one = t.elapsed().as_secs_f32() / imgs.len() as f32;
    let t = Instant::now();
    imgs.par_iter().for_each(|(p, img)| drop(engine.analyse(p, img)));
    let all = t.elapsed().as_secs_f32() / imgs.len() as f32;
    let t = Instant::now();
    files.par_iter().for_each(|p| drop(siftshot::cull::measure_with(p, None)));
    let classic = t.elapsed().as_secs_f32() / files.len() as f32;
    let t = Instant::now();
    files.par_iter().for_each(|p| drop(siftshot::cull::measure_with(p, Some(&engine))));
    let with = t.elapsed().as_secs_f32() / files.len() as f32;
    println!(
        "{} photos ({}×{}), {faces} faces: decode {:.0} ms; faces {:.0} ms on one core, {:.1} ms/photo on all cores; \
         whole cull measure {:.1} ms/photo without faces, {:.1} ms/photo with (all cores)",
        imgs.len(),
        imgs[0].1.width(),
        imgs[0].1.height(),
        dec * 1e3,
        one * 1e3,
        all * 1e3,
        classic * 1e3,
        with * 1e3
    );
}
