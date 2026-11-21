//! For each `path<TAB>angle` line: write an upright preview JPEG and print siftshot's straighten suggestion.
//! `cargo run --release --example horizon_eval -- <list.tsv> <outdir>`
use rayon::prelude::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rows: Vec<(String, String)> = std::fs::read_to_string(&a[1])
        .unwrap()
        .lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            Some((c.next()?.to_string(), c.next()?.to_string()))
        })
        .collect();
    let out = std::path::PathBuf::from(&a[2]);
    let res: Vec<String> = rows
        .par_iter()
        .enumerate()
        .filter_map(|(i, (p, ang))| {
            let path = std::path::Path::new(p);
            let mut img = siftshot::preview::decode(path, 1024)?;
            if std::env::var_os("LEVEL").is_some() {
                // Your Lightroom straightening applied: the level version of the photo.
                let e = siftshot::develop::Edit { angle: -ang.parse::<f32>().ok()?, ..Default::default() };
                img = siftshot::develop::geometry(&img, &e);
            }
            img.save(out.join(format!("{i:04}.jpg"))).ok()?;
            let s = if std::env::var_os("NO_HOUGH").is_some() { None } else { siftshot::develop::auto_straighten(path) };
            Some(format!("{i:04}\t{p}\t{ang}\t{}", s.map(|v| v.to_string()).unwrap_or_default()))
        })
        .collect();
    for r in res {
        println!("{r}");
    }
}
