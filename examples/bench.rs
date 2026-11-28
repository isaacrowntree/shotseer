//! Time the hot paths on real photos: `cargo run --release --example bench -- <folder> [n] [store] [--json <file>]`.
//! Per item: p50/p95 of single-threaded calls (first 32 files), and throughput on all cores; peak RSS at the end.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
#[path = "perfkit/mod.rs"]
mod perfkit;

use rayon::prelude::*;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

static RESULTS: Mutex<Vec<serde_json::Value>> = Mutex::new(Vec::new());

fn time<T: Send>(label: &str, files: &[PathBuf], f: impl Fn(&PathBuf) -> T + Sync + Send) {
    let ms: Vec<f64> = files
        .iter()
        .take(32)
        .map(|p| {
            let t = Instant::now();
            let _ = f(p);
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    let s = perfkit::stats(&ms);
    let t = Instant::now();
    let _: Vec<T> = files.par_iter().map(&f).collect();
    let per_s = files.len() as f64 / t.elapsed().as_secs_f64();
    println!("{label:<28} p50 {:>7.1} ms  p95 {:>7.1} ms   {:>7.1} /s on all cores", s.p50, s.p95, per_s);
    RESULTS.lock().unwrap().push(json!({ "item": label, "ms": s, "per_s": per_s }));
}

fn record(item: &str, v: serde_json::Value) {
    RESULTS.lock().unwrap().push(json!({ "item": item, "value": v }));
}

fn main() {
    let mut a: Vec<String> = std::env::args().collect();
    let json_out = perfkit::json_arg(&mut a);
    let n: usize = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(120);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&a[1])
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| siftshot::media::classify(p).is_some_and(|k| matches!(k, siftshot::media::Kind::Raw | siftshot::media::Kind::Jpeg)))
        .collect();
    files.sort();
    files.truncate(n);
    println!("{} files, {} threads", files.len(), rayon::current_num_threads());
    // Warm the OS cache so we time CPU, not the disk.
    let bytes: u64 = files.par_iter().map(|p| std::fs::read(p).map(|b| b.len() as u64).unwrap_or(0)).sum();
    let t = Instant::now();
    let _: Vec<_> = files.par_iter().map(|p| siftshot::library::hash_file(p).ok()).collect();
    let mbs = bytes as f64 / 1e6 / t.elapsed().as_secs_f64();
    println!("{:<28} {:>8.0} MB/s (cached)", "blake3 hash", mbs);
    record("blake3 hash MB/s", json!(mbs));
    time("read meta", &files, |p| siftshot::media::read_meta(p));
    time("extract embedded preview", &files, |p| siftshot::preview::embedded(p, 1024).map(|x| x.width_hint()));
    time("thumbnail 400", &files, |p| siftshot::preview::decode(p, 400));
    time("decode 1024", &files, |p| siftshot::preview::decode(p, 1024));
    time("decode 1024 from full-size", &files, |p| siftshot::preview::decode_from(p, 1024, u32::MAX));
    time("decode 2400 (develop)", &files, |p| siftshot::preview::decode(p, 2400));
    time("cull measure", &files, |p| siftshot::cull::measure(p));
    let src = siftshot::preview::decode(&files[0], 2400).unwrap();
    let e = siftshot::develop::Edit { angle: 2.0, exposure: 0.3, contrast: 10.0, shadows: 20.0, ..Default::default() };
    let t = Instant::now();
    for _ in 0..10 {
        let mut o = siftshot::develop::geometry(&src, &e);
        siftshot::develop::tone(&mut o, &e);
    }
    println!("{:<28} {:>8.1} ms ({:?})", "develop geometry+tone", t.elapsed().as_secs_f64() * 100.0, src.dimensions());
    record("develop geometry+tone ms", json!(t.elapsed().as_secs_f64() * 100.0));
    let mut o = siftshot::develop::geometry(&src, &e);
    siftshot::develop::tone(&mut o, &e);
    let t = Instant::now();
    for _ in 0..10 {
        siftshot::preview::encode_jpeg(&o, 88).unwrap();
    }
    println!("{:<28} {:>8.1} ms", "develop jpeg encode", t.elapsed().as_secs_f64() * 100.0);
    record("develop jpeg encode ms", json!(t.elapsed().as_secs_f64() * 100.0));
    if siftshot::ml::available() {
        let mut m = siftshot::ml::Embedder::load().unwrap();
        println!("backend: {}", m.backend.name);
        let _ = m.embed(&files[..8]);
        for b in [1usize, 4, 16, 32] {
            m.infer_blank(b).unwrap();
            let t = Instant::now();
            for _ in 0..4 {
                m.infer_blank(b).unwrap();
            }
            println!("  inference only, batch {b:>2}: {:>6.1} /s", 4.0 * b as f64 / t.elapsed().as_secs_f64());
            record(&format!("AI inference batch {b} /s"), json!(4.0 * b as f64 / t.elapsed().as_secs_f64()));
        }
        let t = Instant::now();
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        let fs = files.clone();
        std::thread::spawn(move || {
            for c in fs.chunks(16) {
                let _ = tx.send(siftshot::ml::prepare(c));
            }
        });
        let mut got = vec![];
        for b in rx.iter() {
            got.extend(m.infer(b).unwrap());
        }
        println!("{:<28} {:>8.1} /s", "AI embed (pipelined)", files.len() as f64 / t.elapsed().as_secs_f64());
        record("AI embed (pipelined) /s", json!(files.len() as f64 / t.elapsed().as_secs_f64()));
        record("AI backend", json!(m.backend.name));
        if let Ok(store) = siftshot::ml::Store::open(std::path::Path::new(a.get(3).map(String::as_str).unwrap_or("-"))) {
            let cs: Vec<f32> =
                files.iter().zip(&got).filter_map(|(p, v)| Some(siftshot::ml::cosine(&store.get(p)?, v.as_ref()?))).collect();
            if !cs.is_empty() {
                println!(
                    "  vs stored embeddings: min cosine {:.5}, mean {:.5} over {}",
                    cs.iter().copied().fold(1.0, f32::min),
                    cs.iter().sum::<f32>() / cs.len() as f32,
                    cs.len()
                );
            }
        }
    }
    println!("peak RSS {:.0} MB", perfkit::peak_rss_mb());
    let results = std::mem::take(&mut *RESULTS.lock().unwrap());
    perfkit::write_json(json_out.as_ref(), json!({ "bench": "bench", "files": files.len(), "results": results }));
}
