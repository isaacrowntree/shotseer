//! `cargo run --release --example develop -- <photo> <out.jpg> [angle exposure contrast]`; prints auto-straighten.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = std::path::Path::new(&a[1]);
    let auto = siftshot::develop::auto_straighten(p);
    println!("auto straighten: {auto:?}");
    let f = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let e = siftshot::develop::Edit {
        angle: if a.len() > 3 { f(3) } else { auto.unwrap_or(0.0) },
        exposure: f(4),
        contrast: f(5),
        ..Default::default()
    };
    let t = std::time::Instant::now();
    let img = siftshot::develop::render(p, &e, 1600).unwrap();
    println!("rendered {:?} in {:?}", img.dimensions(), t.elapsed());
    img.save(&a[2]).unwrap();
}
