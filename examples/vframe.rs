//! vframe <out_dir> <clips…>: save each clip's preview (as the app makes it) and time it.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
fn main() {
    let mut a = std::env::args().skip(1);
    let out = std::path::PathBuf::from(a.next().expect("out dir"));
    println!("ffmpeg: {:?}", shotseer::video::ffmpeg());
    for f in a {
        let p = std::path::Path::new(&f);
        let t = std::time::Instant::now();
        let img = shotseer::preview::decode(p, 1280);
        println!("{}: {:?} in {:?}", p.file_name().unwrap().to_string_lossy(), img.as_ref().map(|i| i.dimensions()), t.elapsed());
        if let Some(i) = img {
            i.save(out.join(format!("{}.png", p.file_stem().unwrap().to_string_lossy()))).unwrap();
        }
    }
}
