//! Lens correction speed on the export path: a 33 MP frame (Sony A7 IV preview size) through a
//! synthetic lens with distortion, CA and vignetting. `cargo run --release --example lensbench`
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
use siftshot::lens::model::{Correction, Curve, Radial};
use std::time::Instant;

fn main() {
    let (w, h) = (7008u32, 4672u32);
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8]));
    let lens = Radial {
        center: [0.5, 0.5],
        dist: Some(Curve::sample(256, 1.6, |r| {
            let g = 1.0 - 0.06 * r * r;
            [g * (1.0 + 0.002 * r * r), g, g * (1.0 - 0.002 * r * r)]
        })),
        vig: Some(Curve::sample(256, 1.6, |r| [1.0 / (1.0 - 0.35 * r * r)])),
        framed: false,
    };
    let t = Instant::now();
    let c = Correction::new(&lens, w as f64 / h as f64, 1);
    println!("table (64 entries + auto-fill): {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
    let e = siftshot::develop::Edit { angle: 2.0, ..Default::default() };
    for _ in 0..2 {
        let t = Instant::now();
        let out = siftshot::lens::correct(&img, &c, siftshot::preview::Layer::Light);
        let lens_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let g = siftshot::develop::geometry(&out, &e);
        let geo_ms = t.elapsed().as_secs_f64() * 1e3;
        println!(
            "{w}×{h}: lens correction {lens_ms:.0} ms ({:.0} MP/s), straighten {geo_ms:.0} ms for comparison ({})",
            (w * h) as f64 / lens_ms / 1e3,
            g.width()
        );
    }
    let small = image::imageops::thumbnail(&img, 1600, 1067);
    let t = Instant::now();
    for _ in 0..10 {
        std::hint::black_box(siftshot::lens::correct(&small, &c, siftshot::preview::Layer::Light));
    }
    println!("1600×1067 (Rust preview fallback): {:.1} ms", t.elapsed().as_secs_f64() * 1e2);
}
