//! Stream MATTEEDGE: finds what a `people` lift draws that the photo doesn't have (ADR 0027,
//! docs/research/matteedge.md). Read only: edits are changed in memory, renders stay in memory or go
//! to `<out dir>`.
//!
//! `cargo run --release --example liftscan -- <out dir> <photos.txt | photo>… [--edit history|saved|suggested] [--px N] [--dump]`
//! `… -- <out dir> --pairs <dir>`: scan A/B pairs another build wrote with `--dump` (`<name>-a.png`,
//! `<name>-b.png`, `<name>-person.png`), e.g. an older commit's people code under today's scan.
//!
//! The scan is the library's (`develop::liftcheck`, ADR 0028: every `people` suggestion's check runs
//! it at `liftcheck::SCAN_PX`); this adds renders, contact-sheet tiles and the time it takes.
//!
//! Per photo, its edit in `people` mode (`history`, the default: the newest saved step that followed
//! the people, roles and all, which is what the owner saw; `saved`: the saved edit put in `people`
//! mode with the roles found now; `suggested`: the photo's suggestion) rendered as it is (A) and with
//! the mask's EV at nearly 0 (B). Flags edges, holes and split skin (see `liftcheck`).
//!
//! Writes `<name>-lift.png` (L as grey, flags in colour), `<name>-render.jpg` and a tile per flag
//! for every flagged photo, and with `--all` for every photo (`--look`: also `<name>-look.jpg`, the
//! edit with every tool on). Prints one line per photo, the check's time and a summary.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]

use image::{GrayImage, RgbImage};
use siftshot::develop::grade::SubjectShape;
use siftshot::develop::liftcheck::{self, Found};
use siftshot::develop::people::PersonRole;
use siftshot::develop::{Edit, decode_base, render_decoded};
use std::path::{Path, PathBuf};

/// The edit to scan: the newest step that followed the people (`history`), the photo's suggestion
/// (`suggested`), else the saved edit in `people` mode with the roles found now.
fn edit_of(f: &Path, mode: &str, engine: Option<&siftshot::faces::Engine>) -> Option<Edit> {
    if mode == "suggested" {
        return siftshot::develop::suggest::preview(f);
    }
    if mode == "history"
        && let Some(s) = siftshot::develop::history_of(f)
            .into_iter()
            .rev()
            .find(|s| s.edit.mask.as_ref().is_some_and(|m| m.subject == SubjectShape::People))
    {
        return Some(siftshot::develop::keepout::migrate_for(f, s.edit));
    }
    let mut e = siftshot::develop::effective_edit(f);
    e.mask.as_mut()?.subject = SubjectShape::People;
    if let Some(roles) = siftshot::develop::people::roles_for(f, &e, engine)
        && let Some(m) = e.mask.as_mut()
    {
        m.people = roles.iter().map(|d| PersonRole { at: d.at, role: d.role }).collect();
        let name = f.file_stem().unwrap_or_default().to_string_lossy();
        for d in &roles {
            println!("{name}: role ({:.2},{:.2}) {:?}: {}", d.at[0], d.at[1], d.role, d.why);
        }
    }
    Some(e)
}

/// One line, the pictures, and whether it was flagged.
fn report(out: &Path, name: &str, a: &RgbImage, found: &[Found], l: &[f32], all: bool) -> bool {
    let line: Vec<String> = found
        .iter()
        .map(|x| {
            let f = &x.flag;
            let slope = if f.slope > 0.0 { format!(", {:.1} EV/1%", f.slope) } else { String::new() };
            format!("{} ({:.2},{:.2}) {:.3}{slope}", f.what, f.x, f.y, f.size)
        })
        .collect();
    println!("{name}: {}", if found.is_empty() { "clean".to_string() } else { format!("FLAGGED {}", line.join("; ")) });
    if all || !found.is_empty() {
        let (w, h) = a.dimensions();
        let mut vis = RgbImage::from_fn(w, h, |x, y| {
            let v = ((l[(y * w + x) as usize] + 3.0) / 3.5 * 255.0).clamp(0.0, 255.0) as u8;
            image::Rgb([v, v, v])
        });
        for x in found {
            let c = match x.flag.what.as_str() {
                "edge" => [255, 0, 0],
                "hole" => [0, 160, 255],
                _ => [255, 200, 0],
            };
            for &i in &x.pixels {
                vis.put_pixel(i as u32 % w, i as u32 / w, image::Rgb(c));
            }
        }
        vis.save(out.join(format!("{name}-lift.png"))).unwrap();
        // A tile (render | lift) round each flag, for contact sheets.
        for (k, x) in found.iter().enumerate() {
            let s = (w.max(h) / 5).min(w).min(h);
            let cx = ((x.flag.x * w as f32) as i64 - s as i64 / 2).clamp(0, (w - s) as i64) as u32;
            let cy = ((x.flag.y * h as f32) as i64 - s as i64 / 2).clamp(0, (h - s) as i64) as u32;
            let mut tile = RgbImage::new(s * 2 + 4, s);
            image::imageops::replace(&mut tile, &image::imageops::crop_imm(a, cx, cy, s, s).to_image(), 0, 0);
            image::imageops::replace(&mut tile, &image::imageops::crop_imm(&vis, cx, cy, s, s).to_image(), (s + 4) as i64, 0);
            tile.save(out.join(format!("tile-{name}-{k}-{}.png", x.flag.what.replace(' ', "_")))).unwrap();
        }
        std::fs::write(out.join(format!("{name}-render.jpg")), siftshot::preview::encode_jpeg(a, 90).unwrap()).unwrap();
    }
    !found.is_empty()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&out).unwrap();
    let all = args.iter().any(|a| a == "--all");
    let dump = args.iter().any(|a| a == "--dump");
    let value = |k: &str| args.windows(2).find(|w| w[0] == k).map(|w| w[1].clone());
    let px: u32 = value("--px").and_then(|v| v.parse().ok()).unwrap_or(liftcheck::SCAN_PX);
    let mut flagged = vec![];
    if let Some(dir) = value("--pairs") {
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().to_string_lossy().strip_suffix("-a.png").map(str::to_string))
            .collect();
        names.sort();
        let fit = |i: RgbImage| {
            let (w, h) = i.dimensions();
            let s = px as f32 / w.max(h) as f32;
            if s >= 1.0 {
                i
            } else {
                let (nw, nh) = ((w as f32 * s).round() as u32, (h as f32 * s).round() as u32);
                image::imageops::resize(&i, nw, nh, image::imageops::FilterType::Triangle)
            }
        };
        for name in &names {
            let at = |k: &str| PathBuf::from(&dir).join(format!("{name}-{k}.png"));
            let a = fit(image::open(at("a")).unwrap().to_rgb8());
            let b = fit(image::open(at("b")).unwrap().to_rgb8());
            let person = image::open(at("person")).ok().map(|p| {
                let g = image::imageops::resize(&p.to_luma8(), a.width(), a.height(), image::imageops::FilterType::Triangle);
                g.pixels().map(|p| p[0] as f32 / 255.0).collect::<Vec<f32>>()
            });
            let (found, l) = liftcheck::scan(&a, &b, person.as_deref());
            if report(&out, name, &a, &found, &l, all) {
                flagged.push(name.clone());
            }
        }
        println!("\n{} of {} flagged: {}", flagged.len(), names.len(), flagged.join(" "));
        return;
    }
    let mode = value("--edit").unwrap_or_else(|| "history".into());
    let mut files = vec![];
    for (i, a) in args.iter().enumerate().skip(2) {
        if a.starts_with("--") || ["--edit", "--px", "--pairs"].contains(&args[i - 1].as_str()) {
            continue;
        }
        if a.ends_with(".txt") {
            files.extend(std::fs::read_to_string(a).unwrap().lines().filter(|l| !l.trim().is_empty()).map(|l| PathBuf::from(l.trim())));
        } else {
            files.push(PathBuf::from(a));
        }
    }
    let engine = siftshot::faces::Engine::load();
    let mut times = vec![];
    for f in &files {
        let f = siftshot::develop::edit_key(f);
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        let Some(edit) = edit_of(&f, &mode, engine.as_ref()) else {
            println!("{name}: no mask");
            continue;
        };
        if args.iter().any(|a| a == "--look") {
            let big = decode_base(&f, 2048, siftshot::develop::Base::Best).unwrap();
            let full = render_decoded(&f, big, &edit);
            std::fs::write(out.join(format!("{name}-look.jpg")), siftshot::preview::encode_jpeg(&full, 92).unwrap()).unwrap();
        }
        // What a suggestion's check pays: the two renders, the matte placed, the scan.
        let t = std::time::Instant::now();
        let Some((a, b, person)) = liftcheck::renders(&f, &edit, px) else {
            println!("{name}: no people lift, or can't render");
            continue;
        };
        let (found, l) = liftcheck::scan(&a, &b, person.as_deref());
        times.push(t.elapsed().as_secs_f32() * 1000.0);
        if dump {
            a.save(out.join(format!("{name}-a.png"))).unwrap();
            b.save(out.join(format!("{name}-b.png"))).unwrap();
            if let Some(p) = &person {
                let g = GrayImage::from_fn(a.width(), a.height(), |x, y| image::Luma([(p[(y * a.width() + x) as usize] * 255.0) as u8]));
                g.save(out.join(format!("{name}-person.png"))).unwrap();
            }
        }
        if report(&out, &name, &a, &found, &l, all) {
            flagged.push(name.clone());
        }
    }
    times.sort_by(f32::total_cmp);
    if !times.is_empty() {
        println!(
            "check at {px} px: median {:.0} ms, worst {:.0} ms (first renders of a raw included)",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
    println!("\n{} of {} flagged: {}", flagged.len(), files.len(), flagged.join(" "));
}
