//! Stream AUTOFACE: before/after renders of the person-outline lift (docs/research/autoface.md).
//! Read only: edits are changed in memory, never saved.
//!
//! `cargo run --release --example matterenders -- <out dir> <photo>[:strip][@x,y …] […]`
//!
//! Per photo: its edit (the owner's; none saved: the club look `--auto` would make) rendered with the
//! mask as ellipses (before) and following the people (after), side by side, plus the matte (red the
//! person, green the surroundings' darkness). `:strip` keeps only the mask's first ellipse (DSC00975's
//! hand fix taken away). `@x,y` adds a 100% crop (480 px square, before | after) centred there, in
//! fractions of the cropped output: the hair tips.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use shotseer::develop::export::Size;
use shotseer::develop::grade::SubjectShape;
use shotseer::develop::{Edit, matte, render_sized, suggest};
use std::path::{Path, PathBuf};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&out)?;
    for a in &args[2..] {
        let mut parts = a.split('@');
        let head = parts.next().unwrap();
        let crops: Vec<(f32, f32)> =
            parts.filter_map(|c| c.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))).collect();
        let (p, strip) = head.split_once(":strip").map_or((head, false), |(p, _)| (p, true));
        let file = shotseer::develop::edit_key(Path::new(p));
        let name = file.file_stem().unwrap().to_string_lossy().to_string();
        let mut edit = shotseer::develop::effective_edit(&file);
        if edit.mask.is_none() {
            let (look, _) = suggest::auto_styled(&file, &[], &[], suggest::Style::Club, None).expect("a club look");
            edit = look.onto(&edit);
        }
        if strip && let Some(m) = edit.mask.as_mut() {
            m.ellipses.truncate(1);
        }
        let with = |s: SubjectShape| {
            let mut e: Edit = edit.clone();
            if let Some(m) = e.mask.as_mut() {
                m.subject = s;
            }
            e
        };
        let size = Size::LongEdge { px: 1400 };
        let before = render_sized(&file, &with(SubjectShape::Ellipses), &size).expect("render");
        let after = render_sized(&file, &with(SubjectShape::People), &size).expect("render");
        let (w, h) = before.dimensions();
        let mut pair = image::RgbImage::new(w * 2 + 8, h);
        image::imageops::replace(&mut pair, &before, 0, 0);
        image::imageops::replace(&mut pair, &after, (w + 8) as i64, 0);
        std::fs::write(out.join(format!("{name}-before-after.jpg")), shotseer::preview::encode_jpeg(&pair, 88).unwrap())?;
        std::fs::write(out.join(format!("{name}-before.jpg")), shotseer::preview::encode_jpeg(&before, 90).unwrap())?;
        std::fs::write(out.join(format!("{name}-after.jpg")), shotseer::preview::encode_jpeg(&after, 90).unwrap())?;
        if !crops.is_empty() {
            // 100%: the full-size render, a 480 px square of each.
            let full = Size::LongEdge { px: shotseer::develop::FULL };
            let (fb, fa) = (
                render_sized(&file, &with(SubjectShape::Ellipses), &full).expect("render"),
                render_sized(&file, &with(SubjectShape::People), &full).expect("render"),
            );
            for (k, (x, y)) in crops.iter().enumerate() {
                let s = 480u32;
                let cx = ((x * fb.width() as f32) as u32).saturating_sub(s / 2).min(fb.width() - s);
                let cy = ((y * fb.height() as f32) as u32).saturating_sub(s / 2).min(fb.height() - s);
                let mut pair = image::RgbImage::new(s * 2 + 8, s);
                image::imageops::replace(&mut pair, &image::imageops::crop_imm(&fb, cx, cy, s, s).to_image(), 0, 0);
                image::imageops::replace(&mut pair, &image::imageops::crop_imm(&fa, cx, cy, s, s).to_image(), (s + 8) as i64, 0);
                std::fs::write(out.join(format!("{name}-tips{}.jpg", k + 1)), shotseer::preview::encode_jpeg(&pair, 92).unwrap())?;
            }
        }
        match matte::for_photo(&file) {
            Some(m) => {
                let rgb: Vec<u8> = m.data.iter().zip(&m.dark).flat_map(|(&p, &d)| [p, d / 3, 0]).collect();
                let img = image::RgbImage::from_raw(m.w, m.h, rgb).unwrap();
                std::fs::write(out.join(format!("{name}-matte.png")), {
                    let mut c = std::io::Cursor::new(vec![]);
                    img.write_to(&mut c, image::ImageFormat::Png)?;
                    c.into_inner()
                })?;
                let dark = m.dark.iter().map(|&d| d as f32 / 255.0).sum::<f32>() / m.dark.len() as f32;
                eprintln!("{name}: {}x{}, mean surroundings darkness {dark:.2}, render {w}x{h}", m.w, m.h);
            }
            None => eprintln!("{name}: no matte"),
        }
    }
    Ok(())
}
