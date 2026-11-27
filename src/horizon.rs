//! Auto straighten: how far a photo is from level, and how sure we are (docs/research/README.md, Horizon).
//!
//! Two kinds of evidence, both from straight line segments (a small LSD-style detector: pixels with
//! a strong gradient grown into regions of one edge direction, each region fitted with a line):
//!
//! - **The horizon**: near-horizontal segments that lie on one long line across the frame (a sea or
//!   lake horizon, a long roofline seen square-on). Its tilt is the camera's roll. A long line that
//!   is only part of the frame, or two long lines at different tilts (a table and a wall receding),
//!   are perspective, not roll: not trusted.
//! - **Verticals** (walls, door frames, poles): with the camera pitched up or down they converge
//!   (keystone), so the tilt of any one of them is not the roll. Each vertical's slope is
//!   `tan b = α + β·x` across the frame (x where it crosses the middle row); the vertical through the
//!   centre, `atan α`, is the roll whatever the pitch. Needs at least three verticals that agree.
//!
//! When both are present they must agree. The result carries a confidence (0…1) so the app can say
//! "no horizon found" instead of guessing: people photographed against beds, trees and bodies have
//! no trustworthy line, and a wrong correction is worse than none.
//!
//! Angles follow `develop::Edit::angle`: positive turns the picture clockwise; a horizon running down
//! to the right by t° is levelled by `-t`. Lightroom's CropAngle is the opposite sign (`xmp::lr_crop`).

use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What levels a photo. `angle` is None when nothing trustworthy was found ("no horizon found").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Level {
    /// Edit angle (degrees, positive = clockwise) that levels the photo; 0 = already level.
    pub angle: Option<f32>,
    /// 0…1: how sure. `angle` is only given at [`ACT_FROM`] and above.
    pub confidence: f32,
    /// What it was read from.
    pub source: LevelSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum LevelSource {
    /// Nothing straight and long enough to trust.
    None,
    Horizon,
    Verticals,
    /// Horizon and verticals agree.
    Both,
}

/// Confidence from which a correction is offered.
pub const ACT_FROM: f32 = 0.5;
/// Larger tilts are almost always a deliberate (Dutch) angle or a misread line: not corrected.
pub const MAX_TILT: f32 = 10.0;

/// Analysis size (long edge, px).
const SIZE: u32 = 1024;

/// Level a photo from its file (upright, as the editor shows it). None when it can't be read.
pub fn level_photo(path: &Path) -> Option<Level> {
    let img = crate::preview::decode(path, SIZE)?;
    Some(level(&img))
}

/// Level an upright image.
pub fn level(img: &RgbImage) -> Level {
    let g = gray(img, SIZE);
    let segs = segments(&g);
    let (w, h) = (g.w as f32, g.h as f32);
    let hz = horizon(&segs, w, h);
    let vt = verticals(&segs, w, h);
    // Each is (tilt in degrees, confidence 0…1). Tilt: the line's angle on screen, + = down to the right.
    let (tilt, conf, source) = match (hz, vt) {
        (Some(a), Some(b)) if (a.0 - b.0).abs() <= 0.75 => {
            let t = (a.0 * a.1 + b.0 * b.1) / (a.1 + b.1);
            (t, (a.1 + b.1).min(1.0), LevelSource::Both)
        }
        // Disagreeing evidence: only a much stronger side may speak, and less surely.
        (Some(a), Some(b)) if a.1 >= 2.0 * b.1 => (a.0, a.1 * 0.6, LevelSource::Horizon),
        (Some(a), Some(b)) if b.1 >= 2.0 * a.1 => (b.0, b.1 * 0.6, LevelSource::Verticals),
        (Some(_), Some(_)) => (0.0, 0.0, LevelSource::None),
        (Some(a), None) => (a.0, a.1, LevelSource::Horizon),
        (None, Some(b)) => (b.0, b.1, LevelSource::Verticals),
        (None, None) => (0.0, 0.0, LevelSource::None),
    };
    if source == LevelSource::None || conf < ACT_FROM || tilt.abs() > MAX_TILT {
        return Level { angle: None, confidence: conf, source: if conf < ACT_FROM { LevelSource::None } else { source } };
    }
    // Under a twentieth of a degree is level: nothing to do, but say so.
    let angle = if tilt.abs() < 0.05 { 0.0 } else { -tilt };
    Level { angle: Some((angle * 100.0).round() / 100.0), confidence: (conf * 100.0).round() / 100.0, source }
}

// ---------- image ----------

struct Gray {
    w: usize,
    h: usize,
    d: Vec<f32>,
}

/// Luminance (0…1, display-referred) at most `max` px on the long edge, area-averaged, lightly smoothed.
fn gray(img: &RgbImage, max: u32) -> Gray {
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let k = (iw.max(ih) as f32 / max as f32).max(1.0);
    let (w, h) = (((iw as f32 / k).round() as usize).clamp(3, iw.max(3)), ((ih as f32 / k).round() as usize).clamp(3, ih.max(3)));
    let mut sum = vec![0f32; w * h];
    let mut cnt = vec![0f32; w * h];
    let raw = img.as_raw();
    for y in 0..ih {
        let gy = y * h / ih; // every output pixel gets at least one input pixel (w ≤ iw)
        for x in 0..iw {
            let gx = x * w / iw;
            let p = &raw[(y * iw + x) * 3..(y * iw + x) * 3 + 3];
            sum[gy * w + gx] += (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0;
            cnt[gy * w + gx] += 1.0;
        }
    }
    let d: Vec<f32> = sum.iter().zip(&cnt).map(|(s, c)| s / c.max(1.0)).collect();
    // [1 2 1]/4 both ways: takes the JPEG block grid and sensor noise off without moving edges.
    let mut t = d.clone();
    for y in 0..h {
        for x in 1..w - 1 {
            t[y * w + x] = (d[y * w + x - 1] + 2.0 * d[y * w + x] + d[y * w + x + 1]) / 4.0;
        }
    }
    let mut o = t.clone();
    for y in 1..h - 1 {
        for x in 0..w {
            o[y * w + x] = (t[(y - 1) * w + x] + 2.0 * t[y * w + x] + t[(y + 1) * w + x]) / 4.0;
        }
    }
    Gray { w, h, d: o }
}

// ---------- line segments ----------

/// A straight segment: centre, unit direction (dx ≥ 0 for near-horizontal, dy ≥ 0 for near-vertical
/// is left to the users), length and the sum of gradient along it.
#[derive(Debug, Clone, Copy)]
struct Seg {
    cx: f32,
    cy: f32,
    /// Direction angle in degrees, (-90, 90]: 0 = horizontal, ±90 = vertical; + = down to the right.
    ang: f32,
    len: f32,
    /// Standard error of `ang` (degrees), from the spread of the pixels about the line.
    se: f32,
}

/// LSD-style segments: regions of pixels whose edge direction agrees within 22.5°, grown from the
/// strongest gradients, each fitted by a weighted least-squares line.
fn segments(g: &Gray) -> Vec<Seg> {
    let (w, h) = (g.w, g.h);
    let mut mag = vec![0f32; w * h];
    let mut dir = vec![0f32; w * h]; // level-line angle (along the edge), radians
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let p = |dx: isize, dy: isize| g.d[(y as isize + dy) as usize * w + (x as isize + dx) as usize];
            let gx = (p(1, -1) + 2.0 * p(1, 0) + p(1, 1) - p(-1, -1) - 2.0 * p(-1, 0) - p(-1, 1)) / 8.0;
            let gy = (p(-1, 1) + 2.0 * p(0, 1) + p(1, 1) - p(-1, -1) - 2.0 * p(0, -1) - p(1, -1)) / 8.0;
            mag[y * w + x] = (gx * gx + gy * gy).sqrt();
            dir[y * w + x] = gx.atan2(-gy); // perpendicular to the gradient, keeps polarity
        }
    }
    // LSD's threshold: a quantisation error of 2 grey levels can't swing the angle by more than 22.5°.
    let thr = 2.0 / 255.0 / (22.5f32).to_radians().sin();
    // Seeds strongest first (bucket sort on magnitude).
    const NB: usize = 1024;
    let top = mag.iter().cloned().fold(0f32, f32::max).max(1e-6);
    let mut buckets: Vec<Vec<u32>> = vec![vec![]; NB];
    for (i, &m) in mag.iter().enumerate() {
        if m > thr {
            buckets[((m / top) * (NB - 1) as f32) as usize].push(i as u32);
        }
    }
    let tol = (22.5f32).to_radians();
    let mut used = vec![false; w * h];
    let min_len = (w.max(h) as f32 * 0.03).max(12.0);
    let mut out = vec![];
    let mut region: Vec<usize> = vec![];
    for b in buckets.iter().rev() {
        for &s in b {
            let s = s as usize;
            if used[s] {
                continue;
            }
            region.clear();
            region.push(s);
            used[s] = true;
            let (mut sx, mut sy) = (dir[s].cos(), dir[s].sin());
            let mut ra = dir[s];
            let mut k = 0;
            while k < region.len() {
                let i = region[k];
                k += 1;
                let (x, y) = ((i % w) as isize, (i / w) as isize);
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (nx, ny) = (x + dx, y + dy);
                        if nx < 1 || ny < 1 || nx >= w as isize - 1 || ny >= h as isize - 1 {
                            continue;
                        }
                        let j = ny as usize * w + nx as usize;
                        if used[j] || mag[j] <= thr {
                            continue;
                        }
                        let mut d = (dir[j] - ra).abs();
                        if d > std::f32::consts::PI {
                            d = 2.0 * std::f32::consts::PI - d;
                        }
                        if d <= tol {
                            used[j] = true;
                            region.push(j);
                            sx += dir[j].cos();
                            sy += dir[j].sin();
                            ra = sy.atan2(sx);
                        }
                    }
                }
            }
            if (region.len() as f32) < min_len {
                continue;
            }
            if let Some(sg) = fit_segment(&region, &mag, w)
                && sg.len >= min_len
            {
                out.push(sg);
            }
        }
    }
    out
}

/// Weighted line fit of a region; None when it is a blob rather than a line.
fn fit_segment(region: &[usize], mag: &[f32], w: usize) -> Option<Seg> {
    let (mut sw, mut mx, mut my) = (0f64, 0f64, 0f64);
    for &i in region {
        let m = mag[i] as f64;
        sw += m;
        mx += m * (i % w) as f64;
        my += m * (i / w) as f64;
    }
    let (mx, my) = (mx / sw, my / sw);
    let (mut sxx, mut syy, mut sxy) = (0f64, 0f64, 0f64);
    for &i in region {
        let m = mag[i] as f64;
        let (dx, dy) = ((i % w) as f64 - mx, (i / w) as f64 - my);
        sxx += m * dx * dx;
        syy += m * dy * dy;
        sxy += m * dx * dy;
    }
    let th = 0.5 * (2.0 * sxy).atan2(sxx - syy); // major axis
    let (c, s) = (th.cos(), th.sin());
    let (mut lo, mut hi, mut ss) = (f64::MAX, f64::MIN, 0f64);
    for &i in region {
        let (dx, dy) = ((i % w) as f64 - mx, (i / w) as f64 - my);
        let along = dx * c + dy * s;
        let across = -dx * s + dy * c;
        lo = lo.min(along);
        hi = hi.max(along);
        ss += mag[i] as f64 * across * across;
    }
    let len = hi - lo + 1.0;
    let width = 2.0 * (ss / sw).sqrt() + 1.0;
    // A line is long and thin; and its pixels fill the rectangle it spans (not a curve's chord).
    if len < 6.0 * width || (region.len() as f64) < 0.6 * len {
        return None;
    }
    let mut ang = th.to_degrees();
    if ang > 90.0 {
        ang -= 180.0;
    } else if ang <= -90.0 {
        ang += 180.0;
    }
    // Slope error of a least-squares line: σ / sqrt(Σ along²); σ ~ the pixels' spread about it.
    let n = region.len() as f64;
    let sig = (ss / sw).sqrt().max(0.3);
    let se = (sig / (len * len * n / 12.0).sqrt()).atan().to_degrees();
    Some(Seg { cx: mx as f32, cy: my as f32, ang: ang as f32, len: len as f32, se: se as f32 })
}

// ---------- evidence ----------

/// The horizon: the near-horizontal line that runs across most of the frame. (tilt°, confidence)
fn horizon(segs: &[Seg], w: f32, _h: f32) -> Option<(f32, f32)> {
    let hs: Vec<&Seg> = segs.iter().filter(|s| s.ang.abs() <= 12.0 && s.len >= 0.04 * w).collect();
    if hs.is_empty() {
        return None;
    }
    // Group collinear segments: seeded by the longest, everything within 1.5° and whose ends lie
    // within 2 px (+ 0.3 % of the distance) of the seed's line.
    let mut order: Vec<usize> = (0..hs.len()).collect();
    order.sort_by(|&a, &b| hs[b].len.total_cmp(&hs[a].len));
    let mut taken = vec![false; hs.len()];
    let mut lines: Vec<(f32, f32, f32)> = vec![]; // (tilt, coverage share, mean y)
    for &i in &order {
        if taken[i] {
            continue;
        }
        let s = hs[i];
        let (sn, cs) = s.ang.to_radians().sin_cos();
        let mut members = vec![];
        for (j, t) in hs.iter().enumerate() {
            if taken[j] || (t.ang - s.ang).abs() > 1.5 {
                continue;
            }
            let ok = [-0.5f32, 0.5].iter().all(|e| {
                let (tc, ts) = t.ang.to_radians().sin_cos();
                let (ex, ey) = (t.cx + e * t.len * ts, t.cy + e * t.len * tc);
                let d = (ey - s.cy) * cs - (ex - s.cx) * sn;
                d.abs() <= 2.0 + 0.003 * (ex - s.cx).abs()
            });
            if ok {
                members.push(j);
            }
        }
        for &j in &members {
            taken[j] = true;
        }
        // Tilt: length- and precision-weighted mean of the members' angles.
        let (mut num, mut den) = (0f32, 0f32);
        let mut spans: Vec<(f32, f32)> = vec![];
        let mut my = 0f32;
        for &j in &members {
            let t = hs[j];
            let wgt = t.len / (t.se * t.se + 0.01);
            num += wgt * t.ang;
            den += wgt;
            let half = 0.5 * t.len * t.ang.to_radians().cos();
            spans.push((t.cx - half, t.cx + half));
            my += t.cy * t.len;
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut cover, mut end) = (0f32, f32::MIN);
        for (a, b) in spans {
            let a = a.max(end);
            if b > a {
                cover += b - a;
                end = b;
            }
        }
        let total: f32 = members.iter().map(|&j| hs[j].len).sum();
        lines.push((num / den, cover / w, my / total));
    }
    lines.sort_by(|a, b| b.1.total_cmp(&a.1));
    let best = lines[0];
    if best.1 < 0.35 {
        return None;
    }
    // Another long line at a different tilt: perspective (tables, walls, kerbs), not roll.
    // A horizon right across the frame outweighs a clearly shorter rival (a shoreline, a wave).
    let rival =
        lines[1..].iter().filter(|l| l.1 >= 0.5 * best.1 && (l.0 - best.0).abs() > 0.5 && !(best.1 >= 0.7 && best.1 >= 1.3 * l.1)).count();
    let mut conf = ((best.1 - 0.35) / 0.35).clamp(0.0, 1.0);
    if rival > 0 {
        conf *= 0.4;
    }
    Some((best.0, conf))
}

/// Roll from the verticals through the centre, allowing for keystone. (tilt°, confidence)
fn verticals(segs: &[Seg], w: f32, h: f32) -> Option<(f32, f32)> {
    // Near-vertical segments as (u = where it crosses the middle row, across the long edge from the
    // centre; s = tan of its lean, dx/dy; weight).
    let long = w.max(h);
    let mut v: Vec<(f64, f64, f64, f64)> = segs
        .iter()
        .filter(|s| (90.0 - s.ang.abs()) <= 20.0 && s.len >= 0.06 * h)
        .map(|s| {
            // Lean from vertical, + when the top leans left (x grows going down).
            let lean = if s.ang > 0.0 { 90.0 - s.ang } else { -(90.0 + s.ang) };
            let t = (lean as f64).to_radians().tan();
            let u = (s.cx as f64 + (h as f64 / 2.0 - s.cy as f64) * t - w as f64 / 2.0) / long as f64;
            (u, t, (s.len as f64 / long as f64) / ((s.se as f64).powi(2) + 0.01), s.len as f64)
        })
        .collect();
    if v.len() < 3 {
        return None;
    }
    // Iteratively reweighted fit of t = α + β·u, dropping lines more than 0.6° off the model
    // (a slanted roof, a leaning tree).
    let mut fit = (0f64, 0f64);
    for round in 0..4 {
        let (mut s0, mut su, mut st, mut suu, mut sut) = (0f64, 0f64, 0f64, 0f64, 0f64);
        for &(u, t, wg, _) in &v {
            s0 += wg;
            su += wg * u;
            st += wg * t;
            suu += wg * u * u;
            sut += wg * u * t;
        }
        let det = s0 * suu - su * su;
        let spread = v.iter().map(|p| p.0).fold(f64::MIN, f64::max) - v.iter().map(|p| p.0).fold(f64::MAX, f64::min);
        fit = if det.abs() < 1e-9 * s0 * s0 || spread < 0.15 {
            (st / s0, 0.0) // all in one place: no keystone to separate from roll
        } else {
            ((suu * st - su * sut) / det, (s0 * sut - su * st) / det)
        };
        let lim = if round < 2 { 0.03 } else { 0.0105 }; // ~1.7°, then 0.6°
        v.retain(|&(u, t, _, _)| (t - fit.0 - fit.1 * u).abs() <= lim);
        if v.len() < 3 {
            return None;
        }
    }
    let (alpha, beta) = fit;
    // Keystone beyond a 35° pitch (or a lens this wide) isn't a building seen from the ground.
    if beta.abs() > 1.0 {
        return None;
    }
    let n = v.len() as f64;
    let len_share: f64 = v.iter().map(|p| p.3).sum::<f64>() / h as f64;
    // The lean of the vertical through the centre is the roll; a vertical leaning left at the top
    // (t > 0) means the picture is turned clockwise: tilt = -lean.
    let tilt = -(alpha.atan().to_degrees()) as f32;
    let conf = (((n - 2.0) / 4.0).clamp(0.0, 1.0) * ((len_share - 0.5) / 1.5).clamp(0.0, 1.0)) as f32;
    (conf > 0.0).then_some((tilt, conf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A seascape: sky gradient over a noisy sea, horizon through the centre tilted by `t` degrees
    /// (+ = down to the right).
    pub(crate) fn seascape(t: f32, w: u32, h: u32, seed: u64) -> RgbImage {
        let mut rng = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
        let mut noise = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % 1000) as f32 / 1000.0 - 0.5
        };
        let tn = t.to_radians().tan();
        RgbImage::from_fn(w, h, |x, y| {
            let hy = h as f32 * 0.45 + (x as f32 + 0.5 - w as f32 / 2.0) * tn;
            let a = ((y as f32 + 0.5 - hy) + 0.5).clamp(0.0, 1.0);
            let f = y as f32 / h as f32;
            let sky = [150.0 + 60.0 * f, 180.0 + 40.0 * f, 235.0];
            let n = 24.0 * noise();
            let sea = [30.0 + n, 70.0 + n, 110.0 + n];
            Rgb(std::array::from_fn(|i| (sky[i] * (1.0 - a) + sea[i] * a).clamp(0.0, 255.0) as u8))
        })
    }

    #[test]
    fn levels_tilted_horizons_at_known_angles() {
        for (i, t) in [-6.0f32, -2.5, -1.0, -0.4, 0.0, 0.3, 0.8, 2.0, 4.5].into_iter().enumerate() {
            let img = seascape(t, 1200, 800, i as u64 + 1);
            let l = level(&img);
            let a = l.angle.unwrap_or_else(|| panic!("tilt {t}: {l:?}"));
            assert!((a + t).abs() <= 0.15, "tilt {t}: got {a} ({l:?})");
            assert!(l.confidence >= ACT_FROM && l.source == LevelSource::Horizon, "{l:?}");
        }
    }

    /// The angle it returns, applied with `develop::geometry`, makes the horizon level: the sign
    /// convention end to end (Edit angle + = clockwise, horizon down-right levelled by a negative angle).
    #[test]
    fn its_angle_levels_the_photo() {
        let img = seascape(3.0, 1200, 800, 7);
        let a = level(&img).angle.unwrap();
        assert!(a < 0.0);
        let fixed = crate::develop::geometry(&img, &crate::develop::Edit { angle: a, ..Default::default() });
        let again = level(&fixed);
        assert!(again.angle.unwrap().abs() <= 0.15, "{again:?}");
    }

    /// A portrait-format frame is judged upright, like the editor shows it.
    #[test]
    fn portrait_frames() {
        let img = seascape(-1.5, 800, 1200, 3);
        let a = level(&img).angle.unwrap();
        assert!((a - 1.5).abs() <= 0.15, "{a}");
    }

    /// A façade shot looking up: verticals converge (keystone) but the one through the centre is
    /// plumb, so only the roll is corrected, not the convergence.
    #[test]
    fn verticals_with_keystone() {
        for roll in [0.0f32, 1.5, -2.5] {
            let (w, h) = (1200u32, 800u32);
            let (r, vy) = (roll.to_radians(), -4000.0f32); // vanishing point far above the frame
            let mut img = RgbImage::from_pixel(w, h, Rgb([200, 196, 190]));
            // Window edges and pillars: lines through the vanishing point, rotated by the roll.
            for k in 0..9 {
                let x0 = 80.0 + k as f32 * 130.0 - w as f32 / 2.0; // where it meets the bottom edge, from centre
                for y in 0..h {
                    let yc = y as f32 - h as f32 / 2.0;
                    // Unrotated: the line from (x0, h/2) to (0, vy).
                    let s = (yc - h as f32 / 2.0) / (vy - h as f32 / 2.0);
                    let xu = x0 * (1.0 - s);
                    // Rotate the point (xu, yc) clockwise by the roll about the centre.
                    let (xr, _yr) = (xu * r.cos() - yc * r.sin(), xu * r.sin() + yc * r.cos());
                    for dx in 0..10 {
                        let px = (xr + w as f32 / 2.0) as i32 + dx;
                        if (0..w as i32).contains(&px) {
                            img.put_pixel(px as u32, y, Rgb([70, 60, 55]));
                        }
                    }
                }
            }
            let l = level(&img);
            assert_eq!(l.source, LevelSource::Verticals, "roll {roll}: {l:?}");
            let a = l.angle.unwrap();
            assert!((a + roll).abs() <= 0.3, "roll {roll}: got {a}");
        }
    }

    /// People, no horizon: soft shapes and short edges give nothing to act on.
    #[test]
    fn people_without_a_horizon_say_so() {
        let (w, h) = (1200u32, 800u32);
        let mut img = RgbImage::from_fn(w, h, |x, y| Rgb([(90 + (x / 40 + y / 50) % 3 * 20) as u8, 120, 140]));
        // Heads and bodies: ellipses at slight angles, a sloping shoulder line.
        for (cx, cy, rx, ry) in
            [(400.0, 300.0, 70.0, 95.0), (780.0, 330.0, 65.0, 90.0), (400.0, 650.0, 190.0, 260.0), (780.0, 680.0, 180.0, 250.0)]
        {
            for y in 0..h {
                for x in 0..w {
                    let (dx, dy) = ((x as f32 - cx) / rx, (y as f32 - cy) / ry);
                    if dx * dx + dy * dy <= 1.0 {
                        img.put_pixel(x, y, Rgb([220, 180, 150]));
                    }
                }
            }
        }
        let l = level(&img);
        assert_eq!(l.angle, None, "{l:?}");
        assert!(l.confidence < ACT_FROM);
    }

    /// A short line (a tabletop across a third of the frame) isn't a horizon.
    #[test]
    fn a_short_line_is_not_a_horizon() {
        let mut img = RgbImage::from_pixel(1200, 800, Rgb([180, 170, 160]));
        for x in 300..650u32 {
            let y = 500 + (x as f32 * 0.03) as u32;
            for yy in y..800 {
                img.put_pixel(x, yy, Rgb([90, 70, 50]));
            }
        }
        assert_eq!(level(&img).angle, None);
    }
}
