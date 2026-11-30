//! Stream MATTEEDGE: finds what a `people` lift draws that the photo doesn't have (ADR 0027,
//! docs/research/matteedge.md). Read only: edits are changed in memory, renders stay in memory or go
//! to `<out dir>`.
//!
//! `cargo run --release --example liftscan -- <out dir> <photos.txt | photo>… [--edit history|saved]`
//!
//! Per photo, its edit in `people` mode (`history`, the default: the newest saved step that followed
//! the people, roles and all, which is what the owner saw; `saved`: the saved edit put in `people`
//! mode with the roles found now) rendered as it is (A) and with the mask's EV at nearly 0 (B: no
//! lift, no falloff, everything else the same; Pop, Sheen, Mist, Halation, roll-off and Blacks off
//! in both, so the ratio is the lift's alone). The lift is `L = log2(A / B)` in linear light; it
//! flags:
//!
//! - **edges**: long chains of pixels where L changes faster than [`TOL`] EV per 1% of the long
//!   edge across one surface of the photo (along the lift's gradient, [`ACROSS`] either side of
//!   the step, every channel within [`SAME`] EV: a cut across a skirt or a shoulder, not the
//!   lift's feather beside a person's outline or a light trail), where the lift changes by [`STEP`] within 1% of the long edge round it
//!   (not the texture the tone curve leaves in the ratio), hard ([`HARD`]) and showing ([`SHOWS`]
//!   of display brightness: a feathered halo over a near-black room doesn't);
//! - **holes**: places the lift dips (0.6 EV under the most lifted within 2% of the long edge)
//!   enclosed by pixels lifted more, on the same surface (the source inside within 1 EV of the
//!   ring round it);
//! - **split skin**: one connected patch of visible skin partly lifted and partly in the falloff
//!   (a missed arm, half a body).
//!
//! Writes `<name>-lift.png` (L as grey, flags in red) and `<name>-render.jpg` per flagged photo, and
//! with `--all` for every photo (`--look`: also `<name>-look.jpg`, the edit with every tool on).
//! Prints one line per photo and a summary.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]

use image::{GrayImage, RgbImage};
use siftshot::develop::grade::SubjectShape;
use siftshot::develop::people::PersonRole;
use siftshot::develop::{Edit, decode_base, render_decoded};
use std::path::{Path, PathBuf};

/// The scan's long edge, px.
const EDGE: u32 = 1024;
/// How fast the lift may change away from the photo's edges, EV per 1% of the long edge.
const TOL: f32 = 0.5;
/// A flagged edge changes the lift by at least this much (EV) within 1% of the long edge, and
/// the display brightness by at least `SHOWS` (0…1: 15 of 255 levels).
const STEP: f32 = 0.6;
const SHOWS: f32 = 0.06;
/// A flagged edge is hard: its steepest tenth changes the lift by at least this much per 1% of the
/// long edge (a 2.3 EV step feathered over less than about 1.2% of it; the people lift's own
/// feather round an outline, `matte::SOFT` and `matte::GROW`, is gentler).
const HARD: f32 = 2.5;
/// A flagged edge chain at least this long (a share of the long edge).
const EDGE_LEN: f32 = 0.03;
/// Visible: display luminance of the brighter render at least this.
const VISIBLE: f32 = 0.08;
/// One surface: the photo (each channel, softened by 0.3% of the long edge) all along a line across
/// a step, this far either side along the lift's gradient (a share of the long edge), within
/// `SAME` EV.
const ACROSS: f32 = 0.012;
const SAME: f32 = 0.6;

/// Grey dilation by a (2r+1)² square.
fn dilate(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut a = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            a[y * w + x] = (x.saturating_sub(r)..(x + r + 1).min(w)).map(|i| v[y * w + i]).fold(0.0, f32::max);
        }
    }
    let mut b = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            b[y * w + x] = (y.saturating_sub(r)..(y + r + 1).min(h)).map(|j| a[j * w + x]).fold(0.0, f32::max);
        }
    }
    b
}

fn lin(v: u8) -> f32 {
    let x = v as f32 / 255.0;
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}

fn lum(p: &image::Rgb<u8>) -> f32 {
    0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2])
}

fn blur(v: &[f32], w: usize, h: usize, s: f32) -> Vec<f32> {
    let g = image::ImageBuffer::<image::Luma<f32>, Vec<f32>>::from_raw(w as u32, h as u32, v.to_vec()).unwrap();
    image::imageops::blur(&g, s).into_raw()
}

/// Sobel gradient magnitude, per px.
fn grad(v: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0f32; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let p = |dx: i64, dy: i64| v[(y as i64 + dy) as usize * w + (x as i64 + dx) as usize];
            let gx = (p(1, -1) + 2.0 * p(1, 0) + p(1, 1) - p(-1, -1) - 2.0 * p(-1, 0) - p(-1, 1)) / 8.0;
            let gy = (p(-1, 1) + 2.0 * p(0, 1) + p(1, 1) - p(-1, -1) - 2.0 * p(0, -1) - p(1, -1)) / 8.0;
            out[y * w + x] = gx.hypot(gy);
        }
    }
    out
}

/// 8-connected pieces of `on`: label per pixel, and each piece's pixels.
fn pieces(on: &[bool], w: usize, h: usize) -> (Vec<u32>, Vec<Vec<usize>>) {
    let mut lab = vec![0u32; w * h];
    let mut out: Vec<Vec<usize>> = vec![vec![]];
    for s in 0..w * h {
        if !on[s] || lab[s] != 0 {
            continue;
        }
        let l = out.len() as u32;
        let mut px = vec![];
        let mut st = vec![s];
        lab[s] = l;
        while let Some(i) = st.pop() {
            px.push(i);
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if on[j] && lab[j] == 0 {
                        lab[j] = l;
                        st.push(j);
                    }
                }
            }
        }
        out.push(px);
    }
    (lab, out)
}

struct Found {
    what: &'static str,
    /// An edge's steepness (EV per 1% of the long edge), 0 for the rest.
    slope: f32,
    at: [f32; 2],
    size: f32,
    pixels: Vec<usize>,
}

/// The scan of one frame: A (as rendered) and B (no lift).
fn scan(a: &RgbImage, b: &RgbImage) -> (Vec<Found>, Vec<f32>) {
    let (w, h) = (a.width() as usize, a.height() as usize);
    let le = w.max(h) as f32;
    let pct = 0.01 * le;
    let e = 0.002f32;
    let la: Vec<f32> = a.pixels().map(lum).collect();
    let lb: Vec<f32> = b.pixels().map(lum).collect();
    let l: Vec<f32> = la.iter().zip(&lb).map(|(x, y)| ((x + e) / (y + e)).log2()).collect();
    let ls = blur(&l, w, h, 1.0);
    let src: Vec<f32> = blur(&lb.iter().map(|v| (v + e).log2()).collect::<Vec<_>>(), w, h, 1.0);
    let gl = grad(&ls, w, h);
    // Visible: display luminance (≈ lin^(1/2.2)) of the brighter one, not clipped in B.
    let vis: Vec<bool> = la
        .iter()
        .zip(&lb)
        .zip(b.pixels())
        .map(|((x, y), p)| x.max(*y).powf(1.0 / 2.2) >= VISIBLE && p.0.iter().all(|&c| c < 250))
        .collect();
    // Does the step cross one surface? The photo (each channel, log2, softened) all the way across
    // it along the lift's gradient: a skirt or a shoulder, not a person's outline, a cap against
    // a wall of the same brightness or a thin light trail.
    let chan = |c: usize| blur(&b.pixels().map(|p| (lin(p[c]) + e).log2()).collect::<Vec<_>>(), w, h, 0.003 * le);
    let soft = [chan(0), chan(1), chan(2)];
    let d = ACROSS * le;
    let across = |i: usize| {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let at =
            |dx: i64, dy: i64| ls[((y as i64 + dy).clamp(0, h as i64 - 1) * w as i64 + (x as i64 + dx).clamp(0, w as i64 - 1)) as usize];
        let (gx, gy) = (at(1, 0) - at(-1, 0), at(0, 1) - at(0, -1));
        let n = gx.hypot(gy).max(1e-9);
        soft.iter().all(|ch| {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for k in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
                let (sx, sy) =
                    ((x + k * d * gx / n).round().clamp(0.0, w as f32 - 1.0), (y + k * d * gy / n).round().clamp(0.0, h as f32 - 1.0));
                let v = ch[sy as usize * w + sx as usize];
                (lo, hi) = (lo.min(v), hi.max(v));
            }
            hi - lo < SAME
        })
    };
    let mut found = vec![];
    // Edges: the lift stepping across one surface of the photo.
    let on: Vec<bool> = (0..w * h).map(|i| vis[i] && gl[i] * pct > TOL && across(i)).collect();
    let (_, ps) = pieces(&on, w, h);
    // How much the lift changes round a point (within 1% of the long edge): a step is a change of
    // the lift, not the texture the tone curve leaves in the ratio over the falloff.
    let r1 = (0.01 * le).round() as usize;
    let hi = dilate(&ls.iter().map(|v| v + 10.0).collect::<Vec<_>>(), w, h, r1);
    let lo = dilate(&ls.iter().map(|v| 10.0 - v).collect::<Vec<_>>(), w, h, r1);
    // How much that change shows: the display brightness it takes away from the brightest of the
    // photo there (B's display luminance, ≈ lin^(1/2.2)).
    let bright = dilate(&lb.iter().map(|v| v.powf(1.0 / 2.2)).collect::<Vec<_>>(), w, h, r1);
    for p in ps.into_iter().skip(1) {
        let mut range: Vec<f32> = p.iter().map(|&i| (hi[i] - 10.0) + (lo[i] - 10.0)).collect();
        range.sort_by(f32::total_cmp);
        let mut shows: Vec<f32> = p.iter().map(|&i| bright[i] * (1.0 - (-((hi[i] - 10.0) + (lo[i] - 10.0)) / 2.2).exp2())).collect();
        shows.sort_by(f32::total_cmp);
        if range[range.len() / 2] < STEP || shows[shows.len() / 2] < SHOWS {
            continue;
        }
        let mut slope: Vec<f32> = p.iter().map(|&i| gl[i] * pct).collect();
        slope.sort_by(f32::total_cmp);
        let (slope, shows, range) = (slope[slope.len() * 9 / 10], shows[shows.len() / 2], range[range.len() / 2]);
        if slope < HARD {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for &i in &p {
            (x0, y0, x1, y1) = (x0.min(i % w), y0.min(i / w), x1.max(i % w), y1.max(i / w));
        }
        let ext = ((x1 - x0) as f32).hypot((y1 - y0) as f32) / le;
        if ext >= EDGE_LEN {
            let at = [(x0 + x1) as f32 / 2.0 / w as f32, (y0 + y1) as f32 / 2.0 / h as f32];
            if std::env::var_os("LIFTSCAN_STATS").is_some() {
                eprintln!(
                    "  edge ({:.2},{:.2}) len {ext:.3} slope p90 {slope:.2} EV/1% range {range:.2} EV shows {shows:.3}",
                    at[0], at[1]
                );
            }
            found.push(Found { what: "edge", at, size: ext, pixels: p, slope });
        }
    }
    // Holes: dips below the lift round them (within 2% of the long edge), enclosed by pixels lifted
    // more, on the same surface (the source inside within 1 EV of the ring round it).
    let lmax = dilate(&l.iter().map(|v| v + 10.0).collect::<Vec<_>>(), w, h, (0.02 * le) as usize);
    let dip: Vec<bool> = (0..w * h).map(|i| l[i] + 10.0 < lmax[i] - 0.6).collect();
    let (lab, ps) = pieces(&dip, w, h);
    for (k, p) in ps.iter().enumerate().skip(1) {
        if p.len() as f32 > 0.05 * (w * h) as f32 || (p.len() as f32) < 0.0002 * (w * h) as f32 {
            continue;
        }
        let inside_l = p.iter().map(|&i| l[i]).sum::<f32>() / p.len() as f32;
        let mut border = false;
        let (mut ring, mut ring_up, mut ring_src) = (0usize, 0usize, 0f64);
        for &i in p {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                border = true;
                break;
            }
            for j in [i - 1, i + 1, i - w, i + w] {
                if lab[j] as usize != k {
                    ring += 1;
                    ring_src += src[j] as f64;
                    if l[j] >= inside_l + 0.4 {
                        ring_up += 1;
                    }
                }
            }
        }
        if border || ring == 0 || (ring_up as f32) < 0.9 * ring as f32 {
            continue;
        }
        let inside = p.iter().map(|&i| src[i] as f64).sum::<f64>() / p.len() as f64;
        let visible = p.iter().filter(|&&i| vis[i]).count() as f32 / p.len() as f32;
        if (inside - ring_src / ring as f64).abs() < 1.0 && visible > 0.3 {
            let (sx, sy) = p.iter().fold((0f32, 0f32), |s, &i| (s.0 + (i % w) as f32, s.1 + (i / w) as f32));
            let n = p.len() as f32;
            found.push(Found {
                what: "hole",
                slope: 0.0,
                at: [sx / n / w as f32, sy / n / h as f32],
                size: (n / (w * h) as f32).sqrt(),
                pixels: p.clone(),
            });
        }
    }
    // Split skin: one patch of visible skin, partly lifted, partly in the falloff.
    let skin: Vec<bool> =
        b.pixels().zip(&vis).map(|(p, &v)| v && siftshot::develop::grade::skin_weight(p.0.map(|c| c as f32 / 255.0)).0 > 0.3).collect();
    let (_, ps) = pieces(&skin, w, h);
    for p in ps.into_iter().skip(1) {
        let n = p.len() as f32;
        if n < 0.002 * (w * h) as f32 {
            continue;
        }
        let top = p.iter().map(|&i| l[i]).fold(f32::MIN, f32::max);
        let up = p.iter().filter(|&&i| l[i] > top - 0.4).count() as f32;
        let down: Vec<usize> = p.iter().copied().filter(|&i| l[i] < top - 1.0).collect();
        if up / n >= 0.15 && down.len() as f32 / n >= 0.15 && down.len() as f32 >= 0.0005 * (w * h) as f32 {
            let (sx, sy) = down.iter().fold((0f32, 0f32), |s, &i| (s.0 + (i % w) as f32, s.1 + (i / w) as f32));
            let m = down.len() as f32;
            found.push(Found {
                what: "split skin",
                slope: 0.0,
                at: [sx / m / w as f32, sy / m / h as f32],
                size: (m / (w * h) as f32).sqrt(),
                pixels: down,
            });
        }
    }
    (found, l)
}

/// The edit to scan: the newest step that followed the people (`history`), else the saved edit in
/// `people` mode with the roles found now.
fn edit_of(f: &Path, from_history: bool, engine: Option<&siftshot::faces::Engine>) -> Option<Edit> {
    if from_history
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&out).unwrap();
    let all = args.iter().any(|a| a == "--all");
    let from_history = !args.windows(2).any(|w| w[0] == "--edit" && w[1] == "saved");
    let mut files = vec![];
    for a in args[2..].iter().filter(|a| !a.starts_with("--") && *a != "saved" && *a != "history") {
        if a.ends_with(".txt") {
            files.extend(std::fs::read_to_string(a).unwrap().lines().filter(|l| !l.trim().is_empty()).map(|l| PathBuf::from(l.trim())));
        } else {
            files.push(PathBuf::from(a));
        }
    }
    let engine = siftshot::faces::Engine::load();
    let mut flagged = vec![];
    for f in &files {
        let f = siftshot::develop::edit_key(f);
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        let Some(edit) = edit_of(&f, from_history, engine.as_ref()) else {
            println!("{name}: no mask");
            continue;
        };
        let Some(d) = decode_base(&f, EDGE, siftshot::develop::Base::Best) else {
            println!("{name}: can't decode");
            continue;
        };
        // `--look`: the edit as it renders (every tool on), for before/after crops.
        if args.iter().any(|a| a == "--look") {
            let big = decode_base(&f, 2048, siftshot::develop::Base::Best).unwrap();
            let full = render_decoded(&f, big, &edit);
            std::fs::write(out.join(format!("{name}-look.jpg")), siftshot::preview::encode_jpeg(&full, 92).unwrap()).unwrap();
        }
        // The tools that act on the picture's own brightness (Pop, Sheen, Mist, Halation, roll-off,
        // Blacks) off in both: what's left between them is the lift alone.
        let edit = Edit { pop: 0.0, sheen: 0.0, mist: 0.0, halation: 0.0, rolloff: 0.0, blacks: 0.0, ..edit };
        let a = render_decoded(&f, d.clone(), &edit);
        let mut flat = edit.clone();
        if let Some(m) = flat.mask.as_mut() {
            m.ev = 1e-3;
        }
        let b = render_decoded(&f, d, &flat);
        let (found, l) = scan(&a, &b);
        let line: Vec<String> = found
            .iter()
            .map(|x| {
                let slope = if x.slope > 0.0 { format!(", {:.1} EV/1%", x.slope) } else { String::new() };
                format!("{} ({:.2},{:.2}) {:.3}{slope}", x.what, x.at[0], x.at[1], x.size)
            })
            .collect();
        println!("{name}: {}", if found.is_empty() { "clean".to_string() } else { format!("FLAGGED {}", line.join("; ")) });
        if !found.is_empty() {
            flagged.push(name.clone());
        }
        if all || !found.is_empty() {
            let (w, h) = a.dimensions();
            let mut vis = RgbImage::from_fn(w, h, |x, y| {
                let v = ((l[(y * w + x) as usize] + 3.0) / 3.5 * 255.0).clamp(0.0, 255.0) as u8;
                image::Rgb([v, v, v])
            });
            for x in &found {
                let c = match x.what {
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
                let s = 200u32.min(w).min(h);
                let cx = ((x.at[0] * w as f32) as i64 - s as i64 / 2).clamp(0, (w - s) as i64) as u32;
                let cy = ((x.at[1] * h as f32) as i64 - s as i64 / 2).clamp(0, (h - s) as i64) as u32;
                let mut tile = RgbImage::new(s * 2 + 4, s);
                image::imageops::replace(&mut tile, &image::imageops::crop_imm(&a, cx, cy, s, s).to_image(), 0, 0);
                image::imageops::replace(&mut tile, &image::imageops::crop_imm(&vis, cx, cy, s, s).to_image(), (s + 4) as i64, 0);
                tile.save(out.join(format!("tile-{name}-{k}-{}.png", x.what.replace(' ', "_")))).unwrap();
            }
            std::fs::write(out.join(format!("{name}-render.jpg")), siftshot::preview::encode_jpeg(&a, 90).unwrap()).unwrap();
            let _ = GrayImage::new(1, 1);
        }
    }
    println!("\n{} of {} flagged: {}", flagged.len(), files.len(), flagged.join(" "));
}
