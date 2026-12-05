//! Decode photos the way the app's thumbnails do: `cargo run --example decode -- <files>`.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
fn main() {
    for a in std::env::args().skip(1) {
        let t = std::time::Instant::now();
        let r = shotseer::preview::decode(std::path::Path::new(&a), 400);
        println!("{a}: {:?} in {:?}", r.map(|i| i.dimensions()), t.elapsed());
    }
}
