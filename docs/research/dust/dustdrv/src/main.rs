//! dustdrv <day> <out-dir>: the DUST branch end to end on one day folder, nothing saved in it.
//! Detection as `[DayDust]` JSON on stdout (the CLI's --json shape); each photo rendered upright
//! with its "Remove dust" spots (`dust::fix::photo_spots` → `develop::render`) into <out-dir>;
//! timings on stderr.
use rayon::prelude::*;
use std::path::Path;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (dir, out) = (Path::new(&a[1]), Path::new(&a[2]));
    std::fs::create_dir_all(out).unwrap();
    let t = Instant::now();
    let d = shotseer::dust::day(dir, None, false).unwrap();
    eprintln!("detect {:.2}s", t.elapsed().as_secs_f32());
    println!("{}", serde_json::to_string(&vec![&d]).unwrap());
    let specks: Vec<_> = d.bodies.iter().flat_map(|b| b.specks.clone()).collect();
    let photos = shotseer::dust::photos_in(dir);
    let t = Instant::now();
    let n: Vec<(usize, usize)> = photos
        .par_iter()
        .with_max_len(1)
        .map(|p| {
            let spots = shotseer::dust::fix::photo_spots(p, &specks).unwrap_or_default();
            let healed = spots.iter().filter(|s| s.heal.is_some()).count();
            let e = shotseer::develop::Edit { spots: spots.clone(), ..Default::default() };
            let img = shotseer::develop::render(p, &e, 16384).unwrap();
            img.save(out.join(p.file_stem().unwrap()).with_extension("png")).unwrap(); // lossless: only the removal differs
            (spots.len(), healed)
        })
        .collect();
    eprintln!(
        "remove+render {:.2}s for {} photos; spots {} healed {}",
        t.elapsed().as_secs_f32(),
        photos.len(),
        n.iter().map(|x| x.0).sum::<usize>(),
        n.iter().map(|x| x.1).sum::<usize>()
    );
}
