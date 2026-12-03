//! A synthetic HDR test chart (ADR 0029): grey ramps and patches 1, 2 and 3 stops above white, as an
//! SDR JPEG with a gain map through `develop::export::gainmap`. `cargo run --example hdrchart -- <out.jpg>`

#![allow(clippy::unwrap_used, reason = "a check run by hand: a panic is its error report")]

use siftshot::develop::export::gainmap;

fn main() {
    let out = std::env::args().nth(1).unwrap();
    let (w, h) = (1600u32, 1000u32);
    // Patch k (1…3) at column k: SDR white, HDR 2^k × white.
    let patch = |x: u32, y: u32| {
        (y > 550 && y < 900).then_some((x / 400) as i32).filter(|&k| (1..=3).contains(&k) && x % 400 > 60 && x % 400 < 340)
    };
    let img = image::RgbImage::from_fn(w, h, |x, y| match patch(x, y) {
        Some(_) => image::Rgb([255, 255, 255]),
        None if y < 450 => image::Rgb([(x * 255 / w) as u8; 3]),
        None => image::Rgb([24, 24, 28]),
    });
    let gains: Vec<f32> =
        (0..h).flat_map(|y| (0..w).map(move |x| (y, x))).map(|(y, x)| patch(x, y).map_or(1.0, |k| (2f32).powi(k))).collect();
    let (g, _) = gainmap::gain_image(&img, &gains, 90).unwrap();
    let mut primary = vec![];
    jpeg_encoder::Encoder::new(&mut primary, 92).encode(img.as_raw(), w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
    let xmp = gainmap::primary_xmp(None, g.len());
    let ns = b"http://ns.adobe.com/xap/1.0/\0";
    let mut seg = vec![0xFF, 0xE1];
    seg.extend(((2 + ns.len() + xmp.len()) as u16).to_be_bytes());
    seg.extend(ns);
    seg.extend(xmp.as_bytes());
    primary.splice(2..2, seg);
    std::fs::write(&out, gainmap::assemble(primary, &g).unwrap()).unwrap();
}
