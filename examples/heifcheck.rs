//! HEIF files through `craft-heif` (every OS) against Apple's ImageIO (a Mac): size, time, and the
//! difference in 8-bit levels. `cargo run --release --example heifcheck -- <file or folder>…`

use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut files: Vec<PathBuf> = vec![];
    for a in std::env::args().skip(1).map(PathBuf::from) {
        if a.is_dir() {
            let mut v: Vec<_> =
                std::fs::read_dir(&a).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| shotseer::preview::is_heif(p)).collect();
            v.sort();
            files.extend(v);
        } else {
            files.push(a);
        }
    }
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let t = Instant::now();
        let Some(h) = shotseer::heif::decode(&f, 2048) else {
            let why = std::fs::read(&f).map(|b| craft_heif::decode(&b, &craft_heif::Options::default()).err());
            println!("{name}: craft-heif FAILED: {why:?}");
            continue;
        };
        let ms = t.elapsed().as_millis();
        print!("{name}: {}x{} hdr {} gain {} in {ms} ms", h.image.width(), h.image.height(), h.hdr, h.gain.is_some());
        #[cfg(target_os = "macos")]
        if let Some((a, o)) = shotseer::apple::imageio::decode(&f, 2048) {
            if a.dimensions() == h.image.dimensions() {
                let (mut sum, mut worst, mut n) = (0u64, 0u8, 0u64);
                for (p, q) in h.image.pixels().zip(a.pixels()) {
                    for c in 0..3 {
                        let d = p[c].abs_diff(q[c]);
                        sum += d as u64;
                        worst = worst.max(d);
                        n += 1;
                    }
                }
                print!("; vs ImageIO (orientation {o}): mean {:.2} levels, worst {worst}", sum as f64 / n as f64);
            } else {
                print!("; ImageIO {}x{} (orientation {o}): sizes differ", a.width(), a.height());
            }
        }
        println!();
    }
}
