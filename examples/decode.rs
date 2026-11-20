//! Decode photos the way the app's thumbnails do: `cargo run --example decode -- <files>`.
fn main() {
    for a in std::env::args().skip(1) {
        let t = std::time::Instant::now();
        let r = siftshot::preview::decode(std::path::Path::new(&a), 400);
        println!("{a}: {:?} in {:?}", r.map(|i| i.dimensions()), t.elapsed());
    }
}
