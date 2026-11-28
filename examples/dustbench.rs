//! Sensor dust at full size, without real photos: render a synthetic day and time the day pass.
//!
//! `cargo run --release --example dustbench -- gen <dir> [n] [long-edge]` writes `n` (23) camera-size
//! JPEGs (7008 px: a 33 MP Sony's embedded preview) with known specks, EXIF f-number and shot time,
//! then `cargo run --release --example dustbench -- run <dir>` runs `dust::day` on them (no cache) and
//! prints the time and what it found against the truth. Peak memory: run it under `/usr/bin/time -l`
//! (macOS) or `/usr/bin/time -v` (Linux). Real photos: `siftshot dust <day> --no-save` the same way.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use image::RgbImage;
use rayon::prelude::*;
use std::path::Path;
use std::time::Instant;

/// Sensor specks: x, y (fractions), dust radius a0 and blur k (fractions of the long edge, radius
/// = √(a0² + (k/N)²)), and log-darkening × area at f/8 (`a·r²`, conserved across apertures).
const SPECKS: [(f32, f32, f32, f32, f32); 6] = [
    (0.182, 0.111, 0.0008, 0.020, 0.10),
    (0.060, 0.233, 0.0010, 0.040, 0.066),
    (0.743, 0.127, 0.0006, 0.034, 0.039),
    (0.420, 0.300, 0.0004, 0.016, 0.25),
    (0.880, 0.200, 0.0012, 0.060, 0.03),
    (0.300, 0.420, 0.0005, 0.024, 0.15),
];

/// The speck as photo at f-number `n` shows it: (radius as a fraction of the long edge, log depth a).
pub fn at_aperture(s: &(f32, f32, f32, f32, f32), n: f32) -> (f32, f32) {
    let r8 = (s.2 * s.2 + (s.3 / 8.0).powi(2)).sqrt();
    let r = (s.2 * s.2 + (s.3 / n).powi(2)).sqrt();
    let a8 = -(1.0 - s.4).ln();
    (r, a8 * r8 * r8 / (r * r))
}

struct Rng(u64);
impl Rng {
    fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn photo(seed: u64, w: u32, h: u32, fnum: f32) -> RgbImage {
    let long = w.max(h) as f32;
    let specks: Vec<(f32, f32, f32, f32)> = SPECKS
        .iter()
        .map(|s| {
            let (r, a) = at_aperture(s, fnum);
            (s.0 * w as f32, s.1 * h as f32, r * long, a)
        })
        .collect();
    // Sky over the top 45 %, then a horizon that moves with the framing, then texture.
    let horizon = h as f32 * (0.45 + 0.1 * ((seed * 37) % 7) as f32 / 7.0);
    let bx = w as f32 * (0.1 + ((seed as f32 * 0.137) % 0.8));
    let tint = 0.9 + 0.2 * ((seed * 13) % 5) as f32 / 5.0;
    let mut img = RgbImage::new(w, h);
    img.par_chunks_mut(w as usize * 3).enumerate().for_each(|(y, row)| {
        let mut rng = Rng(seed * 7919 + y as u64 * 104_729 + 1);
        let fy = y as f32;
        for x in 0..w as usize {
            let fx = x as f32;
            let mut l = tint * (0.40 + 0.25 * fx / w as f32 + 0.15 * fy / h as f32);
            if fy > horizon {
                l = 0.15 + 0.12 * ((fx * 0.037).sin() * (fy * 0.029).cos()) + 0.10 * rng.f();
            }
            if (fx - bx).powi(2) / (w as f32 * 0.03).powi(2) + (fy - horizon * 0.8).powi(2) / (h as f32 * 0.12).powi(2) < 1.0 {
                l *= 0.3;
            }
            for &(sx, sy, r, a) in &specks {
                let d2 = (fx - sx).powi(2) + (fy - sy).powi(2);
                if d2 < (4.0 * r).powi(2) {
                    l *= (-a * siftshot::dust::profile(d2.sqrt() / r, 1.0)).exp();
                }
            }
            let mut enc = |v: f32| {
                let v = (v * (1.0 + 0.01 * (rng.f() + rng.f() + rng.f() + rng.f() - 2.0))).clamp(0.0, 1.0);
                ((if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8
            };
            let px = [enc(l * 0.8), enc(l), enc(l * 1.2)];
            row[x * 3..x * 3 + 3].copy_from_slice(&px);
        }
    });
    img
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(a.get(2).map(String::as_str).unwrap_or("dustday"));
    match a.get(1).map(String::as_str) {
        Some("gen") => {
            let n: u64 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(23);
            let long: u32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(7008);
            let (w, h) = (long, long * 2 / 3);
            std::fs::create_dir_all(dir).unwrap();
            for i in 0..n {
                // Two thirds at f/8–f/11, the rest wide open (f/2–f/2.8), a minute apart.
                let fnum = [8.0, 11.0, 2.8, 8.0, 5.6, 2.0][i as usize % 6];
                let img = photo(i, w, h, fnum);
                let p = dir.join(format!("DSC{:05}.JPG", 1000 + i));
                std::fs::write(&p, siftshot::preview::encode_jpeg(&img, 92).unwrap()).unwrap();
                use little_exif::exif_tag::ExifTag;
                use little_exif::rational::uR64;
                let mut md = little_exif::metadata::Metadata::new();
                md.set_tag(ExifTag::Make("Synthetic".into()));
                md.set_tag(ExifTag::Model("Dust Body".into()));
                md.set_tag(ExifTag::FNumber(vec![uR64 { nominator: (fnum * 10.0) as u32, denominator: 10 }]));
                md.set_tag(ExifTag::DateTimeOriginal(format!("2026:11:27 10:{:02}:00", i % 60)));
                md.write_to_file(&p).unwrap();
                eprintln!("{} f/{fnum}", p.display());
            }
        }
        Some("run") => {
            let t = Instant::now();
            let d = siftshot::dust::day(dir, None, false).unwrap();
            let el = t.elapsed();
            for b in &d.bodies {
                println!("{} ({} photos): {} specks", b.body, b.photos, b.specks.len());
                for s in &b.specks {
                    println!("  {:.3},{:.3} r {:.4} depth {:.3} seen {}/{}", s.x, s.y, s.r, s.depth, s.seen, s.measurable);
                }
            }
            let found = d.bodies.iter().flat_map(|b| &b.specks).collect::<Vec<_>>();
            let hit = SPECKS.iter().filter(|t| found.iter().any(|s| (s.x - t.0).abs() < 0.003 && (s.y - t.1).abs() < 0.004)).count();
            println!("recall {hit}/{}, reported {}", SPECKS.len(), found.len());
            println!("day pass: {:.2} s", el.as_secs_f64());
        }
        _ => eprintln!("usage: dustbench gen <dir> [n] [long-edge] | run <dir>"),
    }
}
