//! Raw develop against the camera's picture (ADR 0023): for each raw, the camera's embedded JPEG and
//! siftshot's raw develop (Core Image on a Mac, and the in-house ARW decoder) rendered through the
//! same develop path with no edit (lens correction included), then compared:
//!
//! * colour: mean ΔE (CIEDE2000 and CIE 1976) on skin, on mid-greys and on everything, at 1/6 size
//!   (so the camera's sharpening and noise don't count, only tone and colour);
//! * tone: mean L* difference per band of the camera's L*;
//! * geometry: where features land, by block matching at full size in five places;
//! * time per photo at full size.
//!
//! `cargo run --release --example rawdev -- <out-dir> <raw>…` (writes a 1600 px copy of each render).

#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use siftshot::develop::{Decoded, Edit, render_decoded};
use siftshot::rawdev::{self, Route, fit};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn to_f32(img: &image::RgbImage) -> Vec<f32> {
    img.as_raw().iter().map(|&v| v as f32 / 255.0).collect()
}

fn luma(img: &image::RgbImage) -> Vec<f32> {
    img.pixels().map(|p| 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32).collect()
}

/// Where a patch of `a` around (cx, cy) lands in `b`: sub-pixel shift (b − a) by block matching on
/// gradients, ±`r` px.
fn shift(a: &[f32], b: &[f32], w: usize, h: usize, cx: usize, cy: usize, r: isize) -> (f32, f32, f32) {
    let n = 192isize;
    let grad = |img: &[f32], x: isize, y: isize| {
        let at = |x: isize, y: isize| img[(y.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize];
        (at(x + 1, y) - at(x - 1, y), at(x, y + 1) - at(x, y - 1))
    };
    let mut best = (f32::MAX, 0isize, 0isize);
    let mut cost = vec![vec![0f32; (2 * r + 1) as usize]; (2 * r + 1) as usize];
    for dy in -r..=r {
        for dx in -r..=r {
            let mut s = 0f32;
            for y in (cy as isize - n / 2..cy as isize + n / 2).step_by(2) {
                for x in (cx as isize - n / 2..cx as isize + n / 2).step_by(2) {
                    let (ga, gb) = (grad(a, x, y), grad(b, x + dx, y + dy));
                    s += (ga.0 - gb.0).abs() + (ga.1 - gb.1).abs();
                }
            }
            cost[(dy + r) as usize][(dx + r) as usize] = s;
            if s < best.0 {
                best = (s, dx, dy);
            }
        }
    }
    let sub = |m: f32, c: f32, p: f32| if m + p - 2.0 * c > 0.0 { 0.5 * (m - p) / (m + p - 2.0 * c) } else { 0.0 };
    let (bx, by) = ((best.1 + r) as usize, (best.2 + r) as usize);
    let fx = if bx > 0 && bx < 2 * r as usize { sub(cost[by][bx - 1], cost[by][bx], cost[by][bx + 1]) } else { 0.0 };
    let fy = if by > 0 && by < 2 * r as usize { sub(cost[by - 1][bx], cost[by][bx], cost[by + 1][bx]) } else { 0.0 };
    // Confidence: how much the best beats the zero shift's neighbours on average.
    let mean = cost.iter().flatten().sum::<f32>() / ((2 * r + 1) * (2 * r + 1)) as f32;
    (best.1 as f32 + fx, best.2 as f32 + fy, mean / best.0.max(1e-6))
}

struct Stats {
    skin: (f64, f64, f64),
    grey: (f64, f64, f64),
    all: (f64, f64, f64),
    bands: Vec<(f64, f64)>,
    /// The same inside the centre (half the half-diagonal), where the lens changes little.
    centre: Vec<(f64, f64)>,
}

fn compare(old: &image::RgbImage, new: &image::RgbImage) -> Stats {
    let (w, h) = (old.width() as usize, old.height() as usize);
    let (sw, sh) = (w / 6, h / 6);
    let a = rawdev::area_resize(&to_f32(old), w, h, sw, sh);
    let b = rawdev::area_resize(&to_f32(new), w, h, sw, sh);
    let mut skin = (0f64, 0f64, 0f64);
    let mut grey = (0f64, 0f64, 0f64);
    let mut all = (0f64, 0f64, 0f64);
    let mut bands = vec![(0f64, 0f64); 10];
    let mut centre = vec![(0f64, 0f64); 10];
    for i in (0..a.len()).step_by(3) {
        let (pa, pb) = ([a[i], a[i + 1], a[i + 2]], [b[i], b[i + 1], b[i + 2]]);
        let (la, lb) = (fit::lab(pa), fit::lab(pb));
        let (d00, d76) = (fit::delta_e2000(la, lb) as f64, fit::delta_e76(la, lb) as f64);
        let (r, g, bl) = (pa[0] * 255.0, pa[1] * 255.0, pa[2] * 255.0);
        let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * bl;
        let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * bl;
        let chroma = la[1].hypot(la[2]);
        let add = |s: &mut (f64, f64, f64)| {
            s.0 += d00;
            s.1 += d76;
            s.2 += 1.0;
        };
        if (77.0..=127.0).contains(&cb) && (137.0..=173.0).contains(&cr) && (25.0..=90.0).contains(&la[0]) && chroma > 8.0 {
            add(&mut skin);
        }
        if chroma < 6.0 && (30.0..=70.0).contains(&la[0]) {
            add(&mut grey);
        }
        add(&mut all);
        let k = ((la[0] / 10.0) as usize).min(9);
        bands[k].0 += (lb[0] - la[0]) as f64;
        bands[k].1 += 1.0;
        let (x, y) = ((i / 3 % sw) as f32 - sw as f32 / 2.0, (i / 3 / sw) as f32 - sh as f32 / 2.0);
        if x.hypot(y) < (sw as f32).hypot(sh as f32) / 4.0 {
            centre[k].0 += (lb[0] - la[0]) as f64;
            centre[k].1 += 1.0;
        }
    }
    Stats { skin, grey, all, bands, centre }
}

fn mean(s: (f64, f64, f64)) -> String {
    if s.2 == 0.0 { "n/a".into() } else { format!("ΔE00 {:.2} / ΔE76 {:.2} ({} px)", s.0 / s.2, s.1 / s.2, s.2) }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(&args[0]);
    // A fresh fit cache per run, so the times include fitting (a second develop is timed from the cache).
    let cache = tempfile::tempdir().unwrap();
    // SAFETY: set before any thread starts.
    unsafe { std::env::set_var("SIFTSHOT_RAWDEV_CACHE", cache.path()) };
    std::fs::create_dir_all(&out).unwrap();
    // RAWDEV_MAX=<px>: develop at that long edge instead of full size.
    let full = std::env::var("RAWDEV_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(siftshot::develop::FULL);
    // RAWDEV_LENS_OFF=1: compare without any lens correction (the raw base against the camera's picture).
    let edit = if std::env::var("RAWDEV_LENS_OFF").is_ok() {
        Edit { lens: siftshot::lens::LensMode::Off, ..Edit::default() }
    } else {
        Edit::default()
    };
    for f in &args[1..] {
        let p = Path::new(f);
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let o = siftshot::media::read_meta(p).map(|m| m.orientation).unwrap_or(1);
        let t = Instant::now();
        let (cam, _) = siftshot::preview::decode_unoriented(p, full, full).unwrap();
        let t_cam = t.elapsed();
        let old = render_decoded(p, Decoded { image: cam, orientation: o, developed: false }, &edit);
        println!(
            "== {name} ({}x{}, orientation {o}); camera picture decoded in {:.0} ms",
            old.width(),
            old.height(),
            t_cam.as_secs_f64() * 1e3
        );
        // RAWDEV_CROP=<x>,<y> (fractions of the frame): also a 100% crop (640×640) there.
        let crop_at: Option<(f32, f32)> = std::env::var("RAWDEV_CROP").ok().and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        });
        let save = |tag: &str, img: &image::RgbImage| {
            let small = siftshot::preview::fit(img.clone(), 1600);
            std::fs::write(out.join(format!("{name}_{tag}.jpg")), siftshot::preview::encode_jpeg(&small, 90).unwrap()).unwrap();
            if let Some((x, y)) = crop_at {
                let (w, h) = img.dimensions();
                let (cx, cy) = (((x * w as f32) as u32).clamp(320, w - 320) - 320, ((y * h as f32) as u32).clamp(320, h - 320) - 320);
                let c = image::imageops::crop_imm(img, cx, cy, 640, 640).to_image();
                std::fs::write(out.join(format!("{name}_{tag}_crop.jpg")), siftshot::preview::encode_jpeg(&c, 95).unwrap()).unwrap();
            }
        };
        save("camera", &old);
        let lo = luma(&old);
        let routes: &[Route] = if cfg!(target_os = "macos") { &[Route::CoreImage, Route::Arw] } else { &[Route::Arw] };
        for &route in routes {
            let t = Instant::now();
            let Some(d) = rawdev::develop_with(p, full, Some(route)) else {
                println!("  {route:?}: couldn't develop");
                continue;
            };
            let t_dev = t.elapsed();
            let t2 = Instant::now();
            let _ = rawdev::develop_with(p, full, Some(route));
            let t_cached = t2.elapsed();
            let m = &d.model;
            let new = render_decoded(p, Decoded { image: d.image, orientation: o, developed: true }, &edit);
            let t_all = t.elapsed();
            // Below full size the two can round a pixel apart; compare at the camera picture's size.
            assert!(new.width().abs_diff(old.width()) <= 1 && new.height().abs_diff(old.height()) <= 1, "same frame size");
            let new = if new.dimensions() == old.dimensions() {
                new
            } else {
                siftshot::preview::resize(&new, old.width(), old.height(), fast_image_resize::FilterType::Box)
            };
            save(&format!("{route:?}").to_lowercase(), &new);
            let s = compare(&old, &new);
            println!(
                "  {route:?}: developed in {:.0} ms ({:.0} ms with the fit cached), +lens {:.0} ms; fit vs camera JPEG at fit size (unclipped): ΔE00 {:.2} / ΔE76 {:.2}; matrix {:?}",
                t_dev.as_secs_f64() * 1e3,
                t_cached.as_secs_f64() * 1e3,
                (t_all - t_dev).as_secs_f64() * 1e3,
                m.fit_de00,
                m.fit_de,
                m.m.map(|r| r.map(|v| (v * 1000.0).round() / 1000.0))
            );
            println!("    skin: {}\n    mid-grey: {}\n    all: {}", mean(s.skin), mean(s.grey), mean(s.all));
            let bands: Vec<String> = s
                .bands
                .iter()
                .enumerate()
                .filter(|(_, b)| b.1 > 200.0)
                .map(|(i, b)| format!("L*{}-{}: {:+.2}", i * 10, i * 10 + 10, b.0 / b.1))
                .collect();
            println!("    tone (new L* − camera L*): {}", bands.join(", "));
            let centre: Vec<String> = s
                .centre
                .iter()
                .enumerate()
                .filter(|(_, b)| b.1 > 200.0)
                .map(|(i, b)| format!("L*{}-{}: {:+.2}", i * 10, i * 10 + 10, b.0 / b.1))
                .collect();
            println!("    tone in the centre: {}", centre.join(", "));
            // The tone curve: display value at stops around the mid-grey (where the curve gives 0.46).
            let mid = (0..16384).map(|i| m.xmax * (i as f32 / 16383.0).powi(2)).find(|&x| m.curve(x) >= 0.46).unwrap_or(1.0);
            let curve: Vec<String> = (-6..=3).map(|k| format!("{k:+}EV {:.0}", m.curve(mid * 2f32.powi(k)) * 255.0)).collect();
            println!("    fitted curve (8-bit at stops from mid-grey): {}", curve.join(", "));
            let ln = luma(&new);
            let (w, h) = (old.width() as usize, old.height() as usize);
            let places = [
                (w / 2, h / 2, "centre"),
                (w / 6, h / 6, "top left"),
                (w * 5 / 6, h / 6, "top right"),
                (w / 6, h * 5 / 6, "bottom left"),
                (w * 5 / 6, h * 5 / 6, "bottom right"),
            ];
            // In each place, the most detailed patch nearby (block matching needs texture).
            let energy = |cx: usize, cy: usize| {
                let mut e = 0f32;
                for y in (cy - 96..cy + 96).step_by(3) {
                    for x in (cx - 96..cx + 96).step_by(3) {
                        e += (lo[y * w + x + 1] - lo[y * w + x]).abs() + (lo[(y + 1) * w + x] - lo[y * w + x]).abs();
                    }
                }
                e
            };
            let shifts: Vec<String> = places
                .iter()
                .map(|&(x0, y0, n)| {
                    let mut best = (0f32, x0, y0);
                    for j in -3i32..=3 {
                        for i in -3i32..=3 {
                            let (x, y) = ((x0 as i32 + i * w as i32 / 40) as usize, (y0 as i32 + j * h as i32 / 40) as usize);
                            let e = energy(x.clamp(110, w - 110), y.clamp(110, h - 110));
                            if e > best.0 {
                                best = (e, x.clamp(110, w - 110), y.clamp(110, h - 110));
                            }
                        }
                    }
                    let (x, y) = (best.1, best.2);
                    let (dx, dy, conf) = shift(&lo, &ln, w, h, x, y, 6);
                    format!("{n} ({dx:+.2}, {dy:+.2}) px [contrast {conf:.1}]")
                })
                .collect();
            println!("    geometry (new − camera): {}", shifts.join("; "));
        }
    }
}
