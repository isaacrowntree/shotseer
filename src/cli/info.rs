//! What siftshot reads from files (`info`).

use crate::*;

pub fn info(files: Vec<PathBuf>) -> Result<()> {
    for f in files {
        match siftshot::media::Item::from_path(&f) {
            Some(i) => println!(
                "{}: {:?} {} ({}) {}",
                f.display(),
                i.kind,
                i.taken,
                if i.taken_exact { "metadata" } else { "file time" },
                human_bytes(i.size)
            ),
            None => println!("{}: not a media file", f.display()),
        }
        if let Some(m) = siftshot::media::read_meta(&f) {
            println!("    {m:?}");
        }
        match siftshot::preview::embedded(&f, 0) {
            Some(siftshot::preview::Preview::Jpeg(b)) => println!("    preview: JPEG {} KB", b.len() / 1024),
            Some(siftshot::preview::Preview::Jxl(b)) => println!("    preview: JPEG XL {} KB", b.len() / 1024),
            Some(siftshot::preview::Preview::Rgb { width, height, .. }) => println!("    preview: RGB {width}x{height}"),
            None => {}
        }
    }
    Ok(())
}
