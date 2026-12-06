//! Person mattes side by side (read only): Vision's accurate person segmentation, as it comes and
//! as `matte::refine` makes it, against masks from other segmenters (SAM, BiRefNet, …), each also
//! through `refine`, composited over a flat colour so edges, hair and holes show.
//!
//! `cargo run --release --example mattecompare -- <out dir> [--mask NAME=DIR]… <photo>…`
//!
//! Each run writes `<out>/<stem>.jpg`: the upright camera picture at 1024 px, lifted as Vision sees
//! it (`autoface::lift`). Run another segmenter on those and write `DIR/<stem>.png` (grey, 0…255,
//! any size); run again with `--mask NAME=DIR` to add it. Per photo: `<stem>-compare.jpg` (one column
//! per source in the order stdout's `sources` line gives, Vision first: as it comes above, refined below), `<stem>-<source>.png` (the refined matte) and the
//! area, agreement with Vision (IoU at 0.5) and Vision's time on stdout. A `masks` column is what
//! the matte uses (`masks::Concept::Person`) when that isn't Vision's alone: the person-cutout
//! component installed (`SHOTSEER_COMPONENTS`) or `SHOTSEER_TEST_MASK_WORKER` set.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]

use image::{GrayImage, Rgb, RgbImage, imageops};
use shotseer::develop::{self, matte};
use std::path::{Path, PathBuf};

const TILE: u32 = 720;
const BACK: [f32; 3] = [40.0, 200.0, 70.0];

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("out dir"));
    std::fs::create_dir_all(&out).unwrap();
    let (mut masks, mut photos) = (Vec::<(String, PathBuf)>::new(), Vec::<PathBuf>::new());
    while let Some(a) = args.next() {
        if a == "--mask" {
            let v = args.next().expect("NAME=DIR");
            let (n, d) = v.split_once('=').expect("NAME=DIR");
            masks.push((n.to_string(), PathBuf::from(d)));
        } else {
            photos.push(PathBuf::from(a));
        }
    }
    for f in photos {
        one(&out, &f, &masks);
    }
}

fn one(out: &Path, f: &Path, masks: &[(String, PathBuf)]) {
    let f = develop::edit_key(f);
    let stem = f.file_stem().unwrap().to_string_lossy().to_string();
    let Some(d) = develop::decode_base(&f, 1024, develop::Base::Camera) else {
        eprintln!("{stem}: can't decode");
        return;
    };
    let img = develop::autoface::lift(&shotseer::preview::orient(d.image, d.orientation));
    img.save(out.join(format!("{stem}.jpg"))).unwrap();
    let (w, h) = matte::dims(img.width() as f32 / img.height() as f32);
    let lum = imageops::resize(&imageops::grayscale(&img), w, h, imageops::FilterType::Triangle);
    let mut sources: Vec<(String, GrayImage)> = vec![];
    #[cfg(target_os = "macos")]
    {
        let _ = shotseer::faces::vision::person_matte(&img); // warm up
        let t = std::time::Instant::now();
        if let Ok(Some(g)) = shotseer::faces::vision::person_matte(&img) {
            println!("{stem}: vision {:.0} ms at {}x{}", t.elapsed().as_secs_f64() * 1e3, g.width(), g.height());
            sources.push(("vision".into(), g));
        }
    }
    // What the matte uses now (`masks`, ADR 0033): with the person-cutout component installed (or
    // SHOTSEER_TEST_MASK_WORKER), BiRefNet's cut-out kept to Vision's people along the limbs.
    let t = std::time::Instant::now();
    if let Some(found) = shotseer::masks::mask(&img, shotseer::masks::Concept::Person, None)
        && found.source != "vision"
    {
        println!("{stem}: masks ({}) {:.0} ms", found.source, t.elapsed().as_secs_f64() * 1e3);
        sources.push(("masks".into(), found.mask));
    }
    for (name, dir) in masks {
        match image::open(dir.join(format!("{stem}.png"))) {
            Ok(m) => sources.push((name.clone(), m.to_luma8())),
            Err(e) => eprintln!("{stem}: no {name} mask ({e})"),
        }
    }
    let vision = sources.first().filter(|(n, _)| n == "vision").map(|(_, g)| imageops::resize(g, w, h, imageops::FilterType::Triangle));
    let (tw, th) = if img.width() >= img.height() {
        (TILE, (TILE as f32 * img.height() as f32 / img.width() as f32).round() as u32)
    } else {
        ((TILE as f32 * img.width() as f32 / img.height() as f32).round() as u32, TILE)
    };
    let base = imageops::resize(&img, tw, th, imageops::FilterType::Triangle);
    let mut sheet = RgbImage::from_pixel(tw * sources.len().max(1) as u32, th * 2, Rgb([0, 0, 0]));
    for (i, (name, g)) in sources.iter().enumerate() {
        let raw = imageops::resize(g, w, h, imageops::FilterType::Triangle);
        let (refined, _) = matte::refine(&raw, &lum);
        refined.save(out.join(format!("{stem}-{name}.png"))).unwrap();
        let area = |m: &GrayImage| m.pixels().filter(|p| p[0] > 127).count() as f32 / (w * h) as f32;
        let iou = vision.as_ref().map(|v| {
            let (mut i, mut u) = (0u32, 0u32);
            for (a, b) in v.pixels().zip(raw.pixels()) {
                let (a, b) = (a[0] > 127, b[0] > 127);
                i += (a && b) as u32;
                u += (a || b) as u32;
            }
            i as f32 / u.max(1) as f32
        });
        println!("{stem}: {name} area {:.3} refined {:.3} IoU with vision {:.3}", area(&raw), area(&refined), iou.unwrap_or(f32::NAN));
        for (row, m) in [g, &refined].into_iter().enumerate() {
            let m = imageops::resize(m, tw, th, imageops::FilterType::Triangle);
            let x0 = i as u32 * tw;
            for (x, y, p) in base.enumerate_pixels() {
                let a = m.get_pixel(x, y)[0] as f32 / 255.0;
                let c = [0, 1, 2].map(|k| (p[k] as f32 * a + BACK[k] * (1.0 - a)).round() as u8);
                sheet.put_pixel(x0 + x, row as u32 * th + y, Rgb(c));
            }
        }
    }
    sheet.save(out.join(format!("{stem}-compare.jpg"))).unwrap();
    println!("{stem}: sources {:?}", sources.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>());
}
