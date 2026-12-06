//! Auto straighten, shown: for each photo the analysis image with what the detector saw drawn on it
//! (line segments grey, near-horizontal ones yellow, the horizon it chose green with its fitted line,
//! the region left out as a person red), plus one line per photo: answer, confidence, source, why.
//! `cargo run --release --example horizon_debug -- <out dir> <photo>…` (read-only on the photos)
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]
use image::{Rgb, RgbImage};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

fn line(img: &mut RgbImage, (x0, y0): (f32, f32), (x1, y1): (f32, f32), c: Rgb<u8>, thick: i32) {
    let n = ((x1 - x0).abs().max((y1 - y0).abs()) as usize).max(1);
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let (x, y) = ((x0 + (x1 - x0) * t) as i32, (y0 + (y1 - y0) * t) as i32);
        for dy in -thick / 2..=thick / 2 {
            for dx in -thick / 2..=thick / 2 {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                    img.put_pixel(px as u32, py as u32, c);
                }
            }
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("out dir"));
    std::fs::create_dir_all(&out).unwrap();
    let paths: Vec<String> = args.collect();
    let rows: Vec<String> = paths
        .par_iter()
        .map(|p| {
            let path = Path::new(p);
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            let t = std::time::Instant::now();
            let Some(img) = shotseer::preview::decode(path, 1024) else { return format!("{name}\tunreadable") };
            let d = shotseer::horizon::diagnose_photo(&img);
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            let mut vis = shotseer::horizon::analysis_image(&img);
            // Dim the picture so the drawing reads.
            for px in vis.pixels_mut() {
                for c in px.0.iter_mut() {
                    *c = (*c as f32 * 0.7) as u8;
                }
            }
            if let Some(mask) = &d.person {
                for (x, y, px) in vis.enumerate_pixels_mut() {
                    if mask.get(x as usize, y as usize) {
                        px.0[0] = px.0[0].saturating_add(70);
                    }
                }
            }
            for s in &d.segments {
                let c = if s.ang.abs() <= 12.0 { Rgb([255, 220, 0]) } else { Rgb([150, 150, 150]) };
                line(&mut vis, (s.x0, s.y0), (s.x1, s.y1), c, 1);
            }
            for s in &d.horizon_segments {
                line(&mut vis, (s.x0, s.y0), (s.x1, s.y1), Rgb([0, 255, 80]), 3);
            }
            if let Some((a, b)) = d.horizon_line {
                let w = vis.width() as f32;
                line(&mut vis, (0.0, b), (w, b + a * w), Rgb([0, 200, 255]), 1);
            }
            vis.save(out.join(format!("{name}.png"))).unwrap();
            let l = &d.level;
            format!(
                "{name}\t{}\t{:.2}\t{:?}\t{}\t{ms:.0} ms\t{}",
                l.angle.map(|a| format!("{a:+.2}°")).unwrap_or_else(|| "refused".into()),
                l.confidence,
                l.source,
                d.why,
                d.horizon_line.map(|(a, b)| format!("{a:.5} {b:.2}")).unwrap_or_default()
            )
        })
        .collect();
    for r in rows {
        println!("{r}");
    }
}
