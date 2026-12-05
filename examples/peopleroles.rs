//! Stream AUTOFIX's measurement of who a frame is about (`develop::people`, docs/research/autofix.md):
//! per photo, each person found with their saliency, nearness, area, score and role, and the frame
//! rendered with its saved edit as it is (everyone the matte finds lifted) and with the roles (the
//! crowd left in the falloff), side by side with the people marked. Read only: renders in memory.
//!
//! `cargo run --release --example peopleroles -- <out dir> <photo>…`
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]

use shotseer::develop::export::Size;
use shotseer::develop::grade::SubjectShape;
use shotseer::develop::people::{self, LiftRole, PersonRole};
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&out).unwrap();
    let engine = shotseer::faces::Engine::load();
    for f in &args[2..] {
        let f = shotseer::develop::edit_key(Path::new(f));
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        let edit = shotseer::develop::effective_edit(&f);
        let Some(layout) = people::for_photo(&f) else {
            println!("{name}: no people found");
            continue;
        };
        let roles = shotseer::develop::people::roles_for(&f, &edit, engine.as_ref()).unwrap();
        let pal = [
            [0u8, 0, 0],
            [230, 25, 75],
            [60, 180, 75],
            [255, 225, 25],
            [0, 130, 200],
            [245, 130, 48],
            [145, 30, 180],
            [70, 240, 240],
            [240, 50, 230],
            [210, 245, 60],
        ];
        let lab = image::RgbImage::from_fn(layout.w, layout.h, |x, y| {
            image::Rgb(pal[layout.labels[(y * layout.w + x) as usize] as usize % pal.len()])
        });
        lab.save(out.join(format!("{name}_labels.png"))).unwrap();
        println!("{name}: {} people", layout.people.len());
        for d in &roles {
            println!("  at ({:.2},{:.2}) {:.2} of best {:?}: {}", d.at[0], d.at[1], d.score, d.role, d.why);
        }
        let mut with = edit.clone();
        if let Some(m) = with.mask.as_mut() {
            m.subject = SubjectShape::People;
            m.people = roles.iter().map(|d| PersonRole { at: d.at, role: d.role }).collect();
        }
        let mut before = edit.clone();
        if let Some(m) = before.mask.as_mut() {
            m.subject = SubjectShape::People;
            m.people.clear();
        }
        let size = Size::LongEdge { px: 1400 };
        let a = shotseer::develop::render_sized(&f, &before, &size).unwrap();
        let mut b = shotseer::develop::render_sized(&f, &with, &size).unwrap();
        // The falloff (outside the ellipses): as dark as the ellipse-only club look?
        let mut ell = edit.clone();
        if let Some(m) = ell.mask.as_mut() {
            m.subject = SubjectShape::Ellipses;
            m.people.clear();
        }
        let e = shotseer::develop::render_sized(&f, &ell, &size).unwrap();
        if let Some(m) = ell.mask.as_ref().and_then(|m| m.sanitize()) {
            let (w, h) = (e.width() as f32, e.height() as f32);
            let lum = |p: &image::Rgb<u8>| (0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64) / 255.0;
            let (mut se, mut sa, mut sb, mut k) = (0f64, 0f64, 0f64, 0f64);
            for (x, y, p) in e.enumerate_pixels() {
                if m.weight(x as f32 + 0.5, y as f32 + 0.5, w, h) >= 0.9 {
                    se += lum(p);
                    sa += lum(a.get_pixel(x, y));
                    sb += lum(b.get_pixel(x, y));
                    k += 1.0;
                }
            }
            println!(
                "  falloff ({:.0}% of the frame) mean luminance: ellipses {:.4}, everyone lifted {:.4}, roles {:.4}",
                100.0 * k / (w * h) as f64,
                se / k.max(1.0),
                sa / k.max(1.0),
                sb / k.max(1.0)
            );
        }
        let diff: f64 =
            a.pixels().zip(b.pixels()).map(|(p, q)| (0..3).map(|i| (p[i] as f64 - q[i] as f64).abs()).sum::<f64>() / 3.0).sum::<f64>()
                / (a.width() * a.height()) as f64;
        println!("  mean |Δ| before → after: {diff:.2} / 255");
        // Mark each person's point on the after: green subject, yellow partner, red crowd.
        let aspect = shotseer::develop::subjects::aspect_of(&f).unwrap();
        let g = edit.geometry_of();
        for d in &roles {
            let e = shotseer::develop::grade::Ellipse { cx: d.at[0], cy: d.at[1], rx: 0.01, ry: 0.01, feather: 0.0, angle: 0.0 };
            let o = shotseer::develop::keepout::to_output(&e, edit.quarter, &g, aspect);
            let c = match d.role {
                LiftRole::Subject => [0, 255, 0],
                LiftRole::Partner => [255, 220, 0],
                LiftRole::Crowd => [255, 40, 40],
            };
            let (cx, cy) = (o.cx * b.width() as f32, o.cy * b.height() as f32);
            for dy in -6i32..=6 {
                for dx in -6i32..=6 {
                    let (x, y) = (cx as i32 + dx, cy as i32 + dy);
                    if dx * dx + dy * dy <= 36 && x >= 0 && y >= 0 && (x as u32) < b.width() && (y as u32) < b.height() {
                        b.put_pixel(x as u32, y as u32, image::Rgb(c));
                    }
                }
            }
        }
        // Ellipses only | everyone lifted | the roles (marked).
        let mut side = image::RgbImage::new(a.width() * 3 + 16, a.height());
        image::imageops::replace(&mut side, &e, 0, 0);
        image::imageops::replace(&mut side, &a, a.width() as i64 + 8, 0);
        image::imageops::replace(&mut side, &b, 2 * (a.width() as i64 + 8), 0);
        side.save(out.join(format!("{name}_before-after.jpg"))).unwrap();
    }
}
