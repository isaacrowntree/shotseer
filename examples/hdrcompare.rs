//! SDR against HDR exports, side by side (ADR 0029): each photo through `develop::export::encode`
//! twice (HDR off, then on) with its effective edit, plus a map of where the HDR rendition is brighter
//! and by how much, and one HTML page to compare them on an HDR screen (Safari, Chrome).
//!
//! `cargo run --release --example hdrcompare -- <out-dir> [--size <px>] <photo>…`
//! (reads the photos and their edits only: nothing is written beside them).

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]

use rayon::prelude::*;
use siftshot::develop::export::{Include, Options, Size, encode};
use std::path::PathBuf;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(args.remove(0));
    let mut px = 2048;
    if let Some(i) = args.iter().position(|a| a == "--size") {
        px = args[i + 1].parse().unwrap();
        args.drain(i..i + 2);
    }
    std::fs::create_dir_all(&out).unwrap();
    let photos: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();
    let opts = |hdr| Options {
        size: Size::LongEdge { px },
        quality: 90,
        include: Include { camera: true, caption: false, keywords: false, location: false },
        hdr,
        ..Options::default()
    };
    let rows: Vec<String> = photos
        .par_iter()
        .filter_map(|p| {
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            let edit = siftshot::develop::effective_edit(p);
            let sdr = encode(p, &edit, &opts(false)).ok()?;
            let hdr = encode(p, &edit, &opts(true)).ok()?;
            std::fs::write(out.join(format!("{stem}-sdr.jpg")), &sdr).unwrap();
            std::fs::write(out.join(format!("{stem}-hdr.jpg")), &hdr).unwrap();
            // Where the HDR rendition is brighter: the gain map's stops as a heat map (black: none).
            let r = siftshot::develop::render_sized_hdr(p, &edit, &Size::LongEdge { px: 1024 })?;
            let (stops, share) = match &r.gain {
                Some(g) => {
                    let max = g.iter().map(|v| v.log2()).fold(0f32, f32::max);
                    let lifted = g.iter().filter(|v| v.log2() > 0.1).count() as f32 / g.len() as f32;
                    let heat = image::RgbImage::from_fn(r.image.width(), r.image.height(), |x, y| {
                        let s = (g[(y * r.image.width() + x) as usize].log2() / 2.5).clamp(0.0, 1.0);
                        let base = r.image.get_pixel(x, y).0.map(|c| (c as f32 * 0.25) as u8);
                        if s < 0.02 {
                            image::Rgb(base)
                        } else {
                            image::Rgb([(255.0 * s.sqrt()) as u8, (200.0 * s * s) as u8, (60.0 * (1.0 - s)) as u8])
                        }
                    });
                    heat.save(out.join(format!("{stem}-gain.jpg"))).unwrap();
                    (max, lifted)
                }
                None => (0.0, 0.0),
            };
            let kb = |b: &[u8]| b.len() / 1024;
            eprintln!("{stem}: up to +{stops:.2} stops over {:.1}% of the frame; {} KB → {} KB", share * 100.0, kb(&sdr), kb(&hdr));
            Some(format!(
                "<section><h2>{stem} <small>up to +{stops:.2} stops above white, on {:.1}% of the frame · {} KB SDR, {} KB HDR</small></h2>\
<div class=row><figure><img src=\"{stem}-sdr.jpg\"><figcaption>SDR (today's export)</figcaption></figure>\
<figure><img class=hdr src=\"{stem}-hdr.jpg\"><figcaption>HDR (gain map)</figcaption></figure>\
<figure><img src=\"{stem}-gain.jpg\"><figcaption>Where HDR is brighter (yellow: +2.5 stops)</figcaption></figure></div></section>",
                share * 100.0,
                kb(&sdr),
                kb(&hdr)
            ))
        })
        .collect();
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>SDR vs HDR</title><style>\
body{{background:#111;color:#ddd;font:14px -apple-system,system-ui,sans-serif;margin:16px}}h1{{font-size:20px}}\
h2{{font-size:15px;margin:28px 0 8px}}small{{color:#999;font-weight:normal}}.row{{display:grid;grid-template-columns:1fr 1fr 0.6fr;gap:10px}}\
figure{{margin:0}}img{{width:100%;display:block;dynamic-range-limit:no-limit}}figcaption{{color:#aaa;padding:4px 0}}\
#note{{padding:8px 12px;border-radius:6px;background:#332}}</style>\
<h1>Dance event picks: SDR against HDR</h1><p id=note></p>{}\
<script>document.getElementById('note').textContent=matchMedia('(dynamic-range: high)').matches?\
'This screen shows HDR: the middle column lights up above the left one where the map says.':\
'This screen or browser shows SDR only: both columns look the same here (open on a Mac with an XDR or HDR screen in Safari or Chrome).'</script>",
        rows.join("\n")
    );
    std::fs::write(out.join("index.html"), page).unwrap();
    println!("{}", out.join("index.html").display());
}
