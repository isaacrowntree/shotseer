//! Auto straighten on a list of photos: `path<TAB>edit angle (empty = no answer)<TAB>confidence<TAB>source<TAB>ms`,
//! in siftshot's Edit convention (+ = clockwise). Scored by `docs/research/horizon/score.py`.
//! `cargo run --release --example horizon_eval -- <list.txt>` (one path per line; extra TSV columns ignored)
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use rayon::prelude::*;
fn main() {
    let list = std::env::args().nth(1).expect("list of photos");
    let paths: Vec<String> = std::fs::read_to_string(&list)
        .unwrap()
        .lines()
        .filter_map(|l| l.split('\t').next())
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect();
    let rows: Vec<String> = paths
        .par_iter()
        .map(|p| {
            let t = std::time::Instant::now();
            let l = siftshot::horizon::level_photo(std::path::Path::new(p));
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            match l {
                Some(l) => {
                    format!("{p}\t{}\t{:.2}\t{:?}\t{ms:.0}", l.angle.map(|a| a.to_string()).unwrap_or_default(), l.confidence, l.source)
                }
                None => format!("{p}\t\t0\tunreadable\t{ms:.0}"),
            }
        })
        .collect();
    for r in rows {
        println!("{r}");
    }
}
