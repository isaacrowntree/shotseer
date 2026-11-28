//! searchbench: tag search latency and memory on a large synthetic index (T14 in
//! docs/research/best-in-class-2026-11-27.md).
//!
//! ```text
//! searchbench [--vectors 50000] [--files <day-folder>] [--queries 5] [--old] [--json <file>]
//! ```
//! Fills a throwaway embedding store (SQLite, like a library's `.siftshot/index.db`) with random unit vectors,
//! then runs what the app's `search_tag` does per query: open the store, rank the library for the tag through
//! the streamed vector index (`ml::search_tag`: top-k heap over `vectors.f16`), keep the best 600, read those
//! files' metadata (from `--files`, real photos, when given). Phrase search (one text vector) and find-similar
//! are timed the same way. `--old` runs the route before stream LIB (load every vector, describe each).
//! Reports p50/p95 per query and how much memory a query adds (the "no 150 MB spike" part of T14); building
//! the index file once after indexing is reported on its own.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
#[path = "perfkit/mod.rs"]
mod perfkit;

use serde_json::json;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let json_out = perfkit::json_arg(&mut a);
    let n: usize = perfkit::opt(&mut a, "--vectors").and_then(|v| v.parse().ok()).unwrap_or(50_000);
    let old = perfkit::flag(&mut a, "--old");
    let queries: usize = perfkit::opt(&mut a, "--queries").and_then(|v| v.parse().ok()).unwrap_or(5);
    let files: Vec<PathBuf> = perfkit::opt(&mut a, "--files")
        .map(|d| {
            let mut v: Vec<PathBuf> =
                std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()).filter(|p| siftshot::media::classify(p).is_some()).collect();
            v.sort();
            v
        })
        .unwrap_or_default();
    let tagger = siftshot::ml::Tagger::load().expect("tag vocabulary");
    let lib = std::env::temp_dir().join(format!("siftshot-searchbench-{}", std::process::id()));
    std::fs::create_dir_all(&lib).unwrap();

    let t = Instant::now();
    {
        let store = siftshot::ml::Store::open(&lib).unwrap();
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        for chunk in (0..n).collect::<Vec<_>>().chunks(1000) {
            let paths: Vec<PathBuf> = chunk.iter().map(|i| lib.join(format!("2026/day-{:03}/DSC{:05}.JPG", i / 400, i % 400))).collect();
            let vecs = chunk
                .iter()
                .map(|_| {
                    let mut v: Vec<f32> = (0..siftshot::ml::DIM)
                        .map(|_| {
                            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                            (s >> 40) as f32 / (1u64 << 24) as f32 - 0.5
                        })
                        .collect();
                    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                    v.iter_mut().for_each(|x| *x /= norm);
                    Some(v)
                })
                .collect();
            store.put_batch(&paths, vecs).unwrap();
        }
    }
    println!("{n} vectors written in {:.1?}", t.elapsed());

    // Words the app would search for: the first shown tags of the vocabulary.
    let words: Vec<String> = tagger.tags.iter().map(|t| t.tag.clone()).filter(|t| siftshot::ml::shown_tag(t)).take(queries).collect();
    let store = siftshot::ml::Store::open(&lib).unwrap();
    let mut build_ms = 0.0;
    if !old {
        let t = Instant::now();
        store.build_index().unwrap();
        build_ms = t.elapsed().as_secs_f64() * 1e3;
        println!("index file built in {build_ms:.0} ms (once per change to the store)");
    }
    let base = perfkit::rss_mb();
    let (mut ms, mut spike) = (vec![], 0f64);
    for w in &words {
        let t = Instant::now();
        let name = siftshot::ml::shown_name_for(&tagger, w).unwrap_or_else(|| w.clone());
        let hits: Vec<(f32, String)> = if old {
            let store = siftshot::ml::Store::open(&lib).unwrap();
            let all = store.all();
            spike = spike.max(perfkit::rss_mb() - base);
            let mut hits: Vec<(f32, String)> =
                all.into_iter().filter_map(|(rel, v)| Some((tagger.describe(&v).into_iter().find(|s| s.tag == name)?.p, rel))).collect();
            hits.sort_by(|a, b| b.0.total_cmp(&a.0));
            hits.truncate(600);
            hits
        } else {
            let store = siftshot::ml::Store::open(&lib).unwrap();
            let h = siftshot::ml::search_tag(&store, &tagger, &name, 600).unwrap();
            spike = spike.max(perfkit::rss_mb() - base);
            h
        };
        let shots = files.iter().cycle().take(hits.len()).filter_map(|p| siftshot::media::Item::from_path(p)).count();
        ms.push(t.elapsed().as_secs_f64() * 1e3);
        println!("“{w}”: {} hits, {shots} read, {:.0} ms", hits.len(), ms.last().unwrap());
    }
    // Phrase search (a text vector: a tag's stands in) and find similar, through the same index.
    let mut other = vec![];
    if !old {
        for w in &words {
            let v = tagger.vectors_for(&siftshot::ml::shown_name_for(&tagger, w).unwrap_or_else(|| w.clone())).remove(0);
            let t = Instant::now();
            let n = siftshot::ml::search_text(&store, &v, 600).unwrap().len();
            other.push(t.elapsed().as_secs_f64() * 1e3);
            spike = spike.max(perfkit::rss_mb() - base);
            println!("phrase “{w}”: {n} hits, {:.0} ms", other.last().unwrap());
            let t = Instant::now();
            let n = siftshot::ml::similar(&store, "2026/day-003/DSC00017.JPG", 200).unwrap().len();
            other.push(t.elapsed().as_secs_f64() * 1e3);
            println!("similar: {n} hits, {:.0} ms", other.last().unwrap());
        }
    }
    let s = perfkit::stats(&ms);
    println!("search over {n}: p50 {:.0} ms, p95 {:.0} ms; memory +{spike:.0} MB during a query", s.p50, s.p95);
    let o = perfkit::stats(&other);
    if !other.is_empty() {
        println!("phrase + similar: p50 {:.0} ms, p95 {:.0} ms", o.p50, o.p95);
    }
    let _ = std::fs::remove_dir_all(&lib);
    perfkit::write_json(
        json_out.as_ref(),
        json!({ "bench": "searchbench", "route": if old { "old" } else { "index" }, "vectors": n, "ms": s, "spike_mb": spike, "build_ms": build_ms, "phrase_similar_ms": o, "words": words }),
    );
}
