//! Write thumbnails the way the app does: `colorcheck <out_dir> <size> <files…>`.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let out = std::path::Path::new(&a[1]);
    let size: u32 = a[2].parse().unwrap();
    for (i, f) in a[3..].iter().enumerate() {
        let p = std::path::Path::new(f);
        let name = p.file_stem().unwrap().to_string_lossy();
        match shotseer::preview::decode(p, size).and_then(|i| shotseer::preview::encode_jpeg(&i, 82)) {
            Some(b) => std::fs::write(out.join(format!("{i:03}_{name}.jpg")), b).unwrap(),
            None => eprintln!("failed {f}"),
        }
    }
}
