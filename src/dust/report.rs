//! A day's dust removal as an HTML contact sheet, for checking by eye on real photos
//! (`siftshot dust <day> --sheet <dir>`): for every speck, every photo that shows it or where it
//! is predicted, sorted by aperture: the photo · removed · "Visualize spots" of both. Nothing
//! is saved to the library; the crops come from the same half-size decode the analysis uses.

use super::remove::apply;
use super::{fix, load, photos_in};
use anyhow::Result;
use image::{Rgb, RgbImage};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn lum(p: &Rgb<u8>) -> f32 {
    let l = |v: u8| super::remove::srgb_to_lin(v as f32 / 255.0);
    0.2126 * l(p[0]) + 0.7152 * l(p[1]) + 0.0722 * l(p[2])
}

/// "Visualize spots" on a crop: each pixel's ratio to a ring round it (as the preview shader's
/// `vizView`), ×8 log contrast, mid grey = flat.
pub fn viz(c: &RgbImage) -> RgbImage {
    let rad = (c.width() as f32 * 0.08).max(6.0);
    RgbImage::from_fn(c.width(), c.height(), |x, y| {
        let mut m = 0.0;
        for i in 0..16 {
            let t = i as f32 * std::f32::consts::FRAC_PI_8;
            let rr = rad * (1.0 + (i % 2) as f32);
            let sx = (x as f32 + rr * t.cos()).clamp(0.0, c.width() as f32 - 1.0) as u32;
            let sy = (y as f32 + rr * t.sin()).clamp(0.0, c.height() as f32 - 1.0) as u32;
            m += lum(c.get_pixel(sx, sy));
        }
        let v = (0.5 + 8.0 * (lum(c.get_pixel(x, y)).max(1e-4) / (m / 16.0).max(1e-4)).ln()).clamp(0.0, 1.0);
        let g = (v * 255.0) as u8;
        Rgb([g, g, g])
    })
}

/// A square crop of `half` px round (cx, cy), kept inside the image.
pub fn crop(img: &RgbImage, cx: f32, cy: f32, half: u32) -> RgbImage {
    let half = half.min(img.width() / 2).min(img.height() / 2).max(1);
    let x0 = (cx as i64 - half as i64).clamp(0, (img.width() - 2 * half) as i64) as u32;
    let y0 = (cy as i64 - half as i64).clamp(0, (img.height() - 2 * half) as i64) as u32;
    image::imageops::crop_imm(img, x0, y0, 2 * half, 2 * half).to_image()
}

/// Panels side by side, each enlarged `scale`× (nearest), on a dark ground.
pub fn row(panels: &[RgbImage], scale: u32) -> RgbImage {
    let (pw, ph) = (panels[0].width() * scale, panels[0].height() * scale);
    let gap = 6;
    let mut out = RgbImage::from_pixel(panels.len() as u32 * (pw + gap) - gap, ph, Rgb([24, 24, 28]));
    for (i, p) in panels.iter().enumerate() {
        let big = image::imageops::resize(p, pw, ph, image::imageops::FilterType::Nearest);
        image::imageops::overlay(&mut out, &big, (i as u32 * (pw + gap)) as i64, 0);
    }
    out
}

/// One photo on the sheet: f-number, name, and per speck (index, crops, note).
type PhotoRow = (f32, String, Vec<(usize, RgbImage, String)>);

/// Write the sheet for one day folder into `out` (created); returns its index.html.
pub fn sheet(day: &Path, state: Option<&Path>, out: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(out)?;
    let d = super::day(day, state, true)?;
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>Dust sheet</title><style>body{font:14px system-ui;background:#16161a;color:#ddd;margin:24px}img{image-rendering:pixelated;display:block;margin:4px 0 14px}h2{margin-top:28px}small{color:#999}</style>\n",
    );
    let _ = writeln!(
        html,
        "<h1>Dust: {}</h1><p>Per photo: photo · removed · visualize (photo) · visualize (removed). Sensor orientation; crops enlarged.</p>",
        d.day
    );
    let photos = photos_in(day);
    for b in &d.bodies {
        let _ = writeln!(
            html,
            "<h2>{} · {} photos · {} specks</h2>",
            if b.body.is_empty() { "unknown camera" } else { &b.body },
            b.photos,
            b.specks.len()
        );
        if b.specks.is_empty() {
            continue;
        }
        // Each photo of this body once: its spots, removed.
        let mut rows: Vec<PhotoRow> = vec![];
        for p in photos.iter().filter(|p| super::body_of(p) == b.body) {
            let Some(shot) = load(p) else { continue };
            let spots = fix::spots_for(&shot, &b.specks);
            let mut fixed = shot.img.clone();
            apply(&mut fixed, &spots, 1);
            let (w, h) = (shot.img.width() as f32, shot.img.height() as f32);
            let long = w.max(h);
            let mut crops = vec![];
            for (k, s) in b.specks.iter().enumerate() {
                let Some(sp) = spots.iter().find(|q| ((q.x - s.x) * w).hypot((q.y - s.y) * h) < (3.0 * s.r * long).max(6.0)) else {
                    continue;
                };
                let half = ((4.0 * sp.r * long).ceil() as u32).max(16);
                let (a, f) = (crop(&shot.img, sp.x * w, sp.y * h, half), crop(&fixed, sp.x * w, sp.y * h, half));
                let scale = (192 / a.width()).max(1);
                let note = format!(
                    "radius {:.1} px · depth {:.1} %{}",
                    sp.r * long,
                    sp.depth * 100.0,
                    if sp.heal.is_some() { " · healed" } else { "" }
                );
                crops.push((k, row(&[a.clone(), f.clone(), viz(&a), viz(&f)], scale), note));
            }
            if !crops.is_empty() {
                rows.push((shot.fnumber.unwrap_or(0.0), shot.name.clone(), crops));
            }
        }
        rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (k, s) in b.specks.iter().enumerate() {
            let _ = writeln!(
                html,
                "<h3>Speck {} · sensor {:.1} %, {:.1} % · radius {:.2} % · depth {:.1} % · seen {}/{}</h3>",
                k + 1,
                s.x * 100.0,
                s.y * 100.0,
                s.r * 100.0,
                s.depth * 100.0,
                s.seen,
                s.measurable
            );
            for (n, name, crops) in &rows {
                for (_, img, note) in crops.iter().filter(|c| c.0 == k) {
                    let file = format!("{}-{}-{}.png", d.day.replace(['/', '\\'], "_"), k + 1, name);
                    img.save(out.join(&file))?;
                    let _ = writeln!(html, "<small>{name} · f/{n:.1} · {note}</small><img src=\"{file}\">");
                }
            }
        }
    }
    let index = out.join("index.html");
    std::fs::write(&index, html)?;
    Ok(index)
}
