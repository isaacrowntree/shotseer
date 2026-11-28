//! `dngdev <out_dir> <max> <files…>`: develop DNGs; also writes the file's own 256 px thumbnail.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let out = std::path::Path::new(&a[1]);
    let max: u32 = a[2].parse().unwrap();
    for (i, f) in a[3..].iter().enumerate() {
        let p = std::path::Path::new(f);
        let t = std::time::Instant::now();
        let img = siftshot::dng::develop(p, max);
        println!("{f}: {:?} {:?}", img.as_ref().map(|i| i.dimensions()), t.elapsed());
        if let Some(img) = img {
            img.save(out.join(format!("{i:03}_dev.png"))).unwrap();
        }
        if let Some(siftshot::preview::Preview::Rgb { width, height, data }) =
            siftshot::preview::embedded(p, 0).filter(|x| matches!(x, siftshot::preview::Preview::Rgb { .. }))
        {
            image::RgbImage::from_raw(width, height, data).unwrap().save(out.join(format!("{i:03}_adobe.png"))).unwrap();
        }
    }
}
