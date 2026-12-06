//! Auto straighten: how far a photo is from level, and how sure we are (docs/research/README.md, Horizon).
//!
//! Two kinds of evidence, both from straight line segments (a small LSD-style detector: pixels with
//! a strong gradient grown into regions of one edge direction, each region fitted with a line):
//!
//! - **The horizon**: near-horizontal segments that lie on one long line across the frame (a sea or
//!   lake horizon, a long roofline seen square-on). Its tilt is the camera's roll. A long line that
//!   is only part of the frame, or two long lines at different tilts (a table and a wall receding),
//!   are perspective, not roll: not trusted.
//! - **The sea horizon** (`band_horizon`, docs/research/README.md, third round): a straight step
//!   between calm sky and the water, found strip by strip and fitted across the frame with RANSAC,
//!   so a misty low-contrast edge, a person standing across it (left out by Vision's person
//!   segmentation on a Mac) and the sun's glare only take strips away. The highest well-supported
//!   such line, not the stronger shoreline or surf below it.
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
    Some(diagnose_photo(&img).level)
}

/// Level an upright image.
pub fn level(img: &RgbImage) -> Level {
    diagnose(img, None).level
}

/// What the detector saw, for `examples/horizon_debug.rs` and the tests. Coordinates are in the
/// analysis image ([`analysis_image`]).
#[derive(Debug, Clone)]
pub struct Diagnosis {
    pub level: Level,
    /// Every straight segment found.
    pub segments: Vec<SegLine>,
    /// The segments the horizon was read from (segment route).
    pub horizon_segments: Vec<SegLine>,
    /// The horizon as `y = a·x + b` (analysis px), when one was found, trusted or not.
    pub horizon_line: Option<(f32, f32)>,
    /// Where people are (left out of the horizon), when known.
    pub person: Option<Mask>,
    /// Why it answered as it did, in words.
    pub why: String,
}

/// A segment's ends and its angle (degrees, + = down to the right).
#[derive(Debug, Clone, Copy)]
pub struct SegLine {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub ang: f32,
}

/// A yes/no mask at the analysis size.
#[derive(Debug, Clone)]
pub struct Mask {
    pub w: usize,
    pub h: usize,
    pub bits: Vec<bool>,
}

impl Mask {
    pub fn get(&self, x: usize, y: usize) -> bool {
        x < self.w && y < self.h && self.bits[y * self.w + x]
    }
}

/// The picture at the size the detector works on.
pub fn analysis_image(img: &RgbImage) -> RgbImage {
    let (w, h) = analysis_size(img.width() as usize, img.height() as usize, SIZE);
    image::imageops::resize(img, w as u32, h as u32, image::imageops::FilterType::Triangle)
}

/// [`diagnose`] with the people in the picture left out where Vision can find them (macOS).
pub fn diagnose_photo(img: &RgbImage) -> Diagnosis {
    #[cfg(target_os = "macos")]
    {
        let off = matches!(std::env::var("SHOTSEER_FACES").as_deref(), Ok("onnx") | Ok("off"));
        if !off
            && crate::faces::vision::available()
            && let Ok(Some(m)) = crate::faces::vision::person_matte(img)
        {
            return diagnose(img, Some(&m));
        }
    }
    diagnose(img, None)
}

/// Level an upright image and say what was seen; `people`: a person matte (any size, > 100 = person).
pub fn diagnose(img: &RgbImage, people: Option<&image::GrayImage>) -> Diagnosis {
    let g = gray(img, SIZE);
    let person = people.map(|m| person_mask(m, g.w, g.h)).filter(|m| m.bits.iter().any(|&b| b));
    let segs = segments(&g);
    let (w, h) = (g.w as f32, g.h as f32);
    let hz = horizon(&segs, w, h);
    // SHOTSEER_HORIZON_BANDS=0: the line route alone (as before the band route), for comparisons.
    let band = if std::env::var("SHOTSEER_HORIZON_BANDS").as_deref() == Ok("0") {
        BandRead { read: None, line: None, why: "off".into() }
    } else {
        band_horizon(img, person.as_ref())
    };
    let vt = verticals(&segs, w, h);
    let mut why = vec![format!("lines: {}", hz.why), format!("bands: {}", band.why)];
    why.push(match vt {
        Some((t, c)) => format!("verticals: {t:+.2}° at {c:.2}"),
        None => "verticals: none".into(),
    });
    // The horizon from the two routes: the segments (any long straight line) and the bands (a
    // straight step under calm sky, followed column by column: more precise, and it survives
    // people, glare and haze). Agreeing, the bands' angle; disagreeing, the surer one, less surely.
    let (hread, sea, hline) = match (hz.read, band.read) {
        (Some(s), Some(b)) if (s.0 - b.0).abs() <= 0.5 => {
            let t = if b.1 >= s.1 { b.0 } else { (s.0 * s.1 + b.0 * b.1) / (s.1 + b.1).max(1e-6) };
            (Some((t, (s.1.max(b.1) + 0.25 * s.1.min(b.1)).min(1.0))), b.1 >= s.1, if b.1 >= s.1 { band.line } else { hz.line })
        }
        // Disagreeing, a sure sea horizon wins: the long line was the surf or the shoreline.
        (Some(s), Some(b)) if b.1 >= ACT_FROM || b.1 > s.1 => (Some((b.0, b.1 * 0.9)), true, band.line),
        (Some(s), Some(b)) => (Some((s.0, s.1 * (1.0 - 0.5 * b.1))), false, hz.line),
        (Some(s), None) => (Some(s), false, hz.line),
        (None, Some(b)) => (Some(b), true, band.line),
        (None, None) => (None, false, band.line.or(hz.line)),
    };
    let mut d = Diagnosis {
        level: Level { angle: None, confidence: 0.0, source: LevelSource::None },
        segments: segs.iter().map(Seg::ends).collect(),
        horizon_segments: hz.members.iter().map(|&i| segs[i].ends()).collect(),
        horizon_line: hline,
        person,
        why: String::new(),
    };
    // Each is (tilt in degrees, confidence 0…1). Tilt: the line's angle on screen, + = down to the right.
    let (tilt, conf, source) = match (hread, vt) {
        (Some(a), Some(b)) if (a.0 - b.0).abs() <= 0.75 => {
            let t = (a.0 * a.1 + b.0 * b.1) / (a.1 + b.1);
            (t, (a.1 + b.1).min(1.0), LevelSource::Both)
        }
        // A sea horizon outranks verticals it disagrees with (palms, people, masts lean).
        (Some(a), Some(b)) if sea && a.1 >= b.1 => (a.0, a.1 * 0.85, LevelSource::Horizon),
        // Disagreeing evidence: only a much stronger side may speak, and less surely.
        (Some(a), Some(b)) if a.1 >= 2.0 * b.1 => (a.0, a.1 * 0.6, LevelSource::Horizon),
        (Some(a), Some(b)) if b.1 >= 2.0 * a.1 => (b.0, b.1 * 0.6, LevelSource::Verticals),
        (Some(_), Some(_)) => {
            why.push("horizon and verticals disagree".into());
            (0.0, 0.0, LevelSource::None)
        }
        (Some(a), None) => (a.0, a.1, LevelSource::Horizon),
        (None, Some(b)) => (b.0, b.1, LevelSource::Verticals),
        (None, None) => (0.0, 0.0, LevelSource::None),
    };
    if source == LevelSource::None || conf < ACT_FROM || tilt.abs() > MAX_TILT {
        if conf >= ACT_FROM && tilt.abs() > MAX_TILT {
            why.push(format!("{tilt:+.1}° is past {MAX_TILT}°"));
        } else if source != LevelSource::None {
            why.push(format!("confidence {conf:.2} under {ACT_FROM}"));
        }
        d.level = Level { angle: None, confidence: conf, source: if conf < ACT_FROM { LevelSource::None } else { source } };
        d.why = why.join("; ");
        return d;
    }
    // Under a twentieth of a degree is level: nothing to do, but say so.
    let angle = if tilt.abs() < 0.05 { 0.0 } else { -tilt };
    d.level = Level { angle: Some((angle * 100.0).round() / 100.0), confidence: (conf * 100.0).round() / 100.0, source };
    d.why = why.join("; ");
    d
}

/// A person matte (any size) as a mask at the analysis size, grown a little so the outline's own
/// edges fall inside it.
fn person_mask(m: &image::GrayImage, w: usize, h: usize) -> Mask {
    let r = image::imageops::resize(m, w as u32, h as u32, image::imageops::FilterType::Triangle);
    let on: Vec<bool> = r.pixels().map(|p| p[0] > 100).collect();
    let grow = (w.max(h) / 200).max(2) as isize;
    let mut bits = vec![false; w * h];
    for y in 0..h as isize {
        for x in 0..w as isize {
            if !on[y as usize * w + x as usize] {
                continue;
            }
            for dy in -grow..=grow {
                for dx in -grow..=grow {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                        bits[ny as usize * w + nx as usize] = true;
                    }
                }
            }
        }
    }
    Mask { w, h, bits }
}

// ---------- image ----------

struct Gray {
    w: usize,
    h: usize,
    d: Vec<f32>,
}

/// Luminance (0…1, display-referred) at most `max` px on the long edge, area-averaged, lightly smoothed.
fn analysis_size(iw: usize, ih: usize, max: u32) -> (usize, usize) {
    let k = (iw.max(ih) as f32 / max as f32).max(1.0);
    (((iw as f32 / k).round() as usize).clamp(3, iw.max(3)), ((ih as f32 / k).round() as usize).clamp(3, ih.max(3)))
}

fn gray(img: &RgbImage, max: u32) -> Gray {
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let (w, h) = analysis_size(iw, ih, max);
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

impl Seg {
    fn ends(&self) -> SegLine {
        let (s, c) = self.ang.to_radians().sin_cos();
        let (hx, hy) = (0.5 * self.len * c, 0.5 * self.len * s);
        SegLine { x0: self.cx - hx, y0: self.cy - hy, x1: self.cx + hx, y1: self.cy + hy, ang: self.ang }
    }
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
    let top = mag.iter().copied().fold(0f32, f32::max).max(1e-6);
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

/// What the segment route made of the horizon.
struct HorizonRead {
    /// (tilt°, confidence), None when there's no candidate at all.
    read: Option<(f32, f32)>,
    /// Indices into the segments of the best line's members.
    members: Vec<usize>,
    /// The best line as `y = a·x + b`.
    line: Option<(f32, f32)>,
    why: String,
}

/// Collinear segments: (tilt°, share of the width covered, members, line `(a, b)`).
type Collinear = (f32, f32, Vec<usize>, (f32, f32));

/// The horizon: the near-horizontal line that runs across most of the frame.
fn horizon(segs: &[Seg], w: f32, _h: f32) -> HorizonRead {
    let idx: Vec<usize> = (0..segs.len()).filter(|&i| segs[i].ang.abs() <= 12.0 && segs[i].len >= 0.04 * w).collect();
    let hs: Vec<&Seg> = idx.iter().map(|&i| &segs[i]).collect();
    if hs.is_empty() {
        return HorizonRead { read: None, members: vec![], line: None, why: "no near-horizontal segment".into() };
    }
    // Group collinear segments: seeded by the longest, everything within 1.5° and whose ends lie
    // within 2 px (+ 0.3 % of the distance) of the seed's line.
    let mut order: Vec<usize> = (0..hs.len()).collect();
    order.sort_by(|&a, &b| hs[b].len.total_cmp(&hs[a].len));
    let mut taken = vec![false; hs.len()];
    // (tilt, coverage share, members, line)
    let mut lines: Vec<Collinear> = vec![];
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
        for &j in &members {
            let t = hs[j];
            let wgt = t.len / (t.se * t.se + 0.01);
            num += wgt * t.ang;
            den += wgt;
            let half = 0.5 * t.len * t.ang.to_radians().cos();
            spans.push((t.cx - half, t.cx + half));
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
        let tilt = num / den;
        let a = tilt.to_radians().tan();
        lines.push((tilt, cover / w, members.iter().map(|&j| idx[j]).collect(), (a, s.cy - a * s.cx)));
    }
    lines.sort_by(|a, b| b.1.total_cmp(&a.1));
    let best = &lines[0];
    let (members, line) = (best.2.clone(), Some(best.3));
    if best.1 < 0.35 {
        let why = format!("longest line {:+.2}° covers {:.0}% of the width (needs 35%)", best.0, best.1 * 100.0);
        return HorizonRead { read: None, members, line, why };
    }
    // Another long line at a different tilt: perspective (tables, walls, kerbs), not roll.
    // A horizon right across the frame outweighs a clearly shorter rival (a shoreline, a wave).
    let rivals: Vec<_> = lines[1..]
        .iter()
        .filter(|l| l.1 >= 0.5 * best.1 && (l.0 - best.0).abs() > 0.5 && !(best.1 >= 0.7 && best.1 >= 1.3 * l.1))
        .collect();
    let mut conf = ((best.1 - 0.35) / 0.35).clamp(0.0, 1.0);
    let mut why = format!("{:+.2}° across {:.0}% of the width", best.0, best.1 * 100.0);
    if let Some(r) = rivals.first() {
        conf *= 0.4;
        why += &format!(", rival {:+.2}° across {:.0}%", r.0, r.1 * 100.0);
    }
    HorizonRead { read: Some((best.0, conf)), members, line, why }
}

// ---------- the sea horizon: sky over water ----------

/// Strips across the width the band route reads.
const STRIPS: usize = 40;
/// Rows each side of a step (analysis px): wide enough for a horizon softened by a diffusion filter.
const STEP: usize = 4;

/// A line through two strips' steps and the strips that bear it out.
#[derive(Clone, Copy)]
struct Fit {
    n: usize,
    s: f32,
    a: f32,
    b: f32,
    e: (f32, f32),
    set: u64,
}

/// What the band route made of the horizon.
struct BandRead {
    /// (tilt°, confidence)
    read: Option<(f32, f32)>,
    /// `y = a·x + b` (analysis px), trusted or not.
    line: Option<(f32, f32)>,
    why: String,
}

/// One strip's possible horizon: where (y, sub-pixel), its step in brightness and colour.
#[derive(Clone, Copy)]
struct Cand {
    y: f32,
    dl: f32,
    dc: f32,
    s: f32,
}

/// Brightness and colour (blue against red) of the analysis image, people left out (NaN).
fn planes(img: &RgbImage, person: Option<&Mask>) -> (usize, usize, Vec<f32>, Vec<f32>) {
    let small = analysis_image(img);
    let (w, h) = (small.width() as usize, small.height() as usize);
    let (mut l, mut c) = (vec![0f32; w * h], vec![0f32; w * h]);
    for (i, p) in small.pixels().enumerate() {
        if person.is_some_and(|m| m.w == w && m.h == h && m.bits[i]) {
            (l[i], c[i]) = (f32::NAN, f32::NAN);
            continue;
        }
        let [r, g, b] = p.0.map(|v| v as f32 / 255.0);
        l[i] = 0.299 * r + 0.587 * g + 0.114 * b;
        c[i] = 0.5 * (b - r);
    }
    (w, h, l, c)
}

/// Column profile: the mean of each row over columns `x0..x1`, NaN where under half is left.
fn profile(p: &[f32], w: usize, h: usize, x0: usize, x1: usize) -> Vec<f32> {
    (0..h)
        .map(|y| {
            let (mut s, mut n) = (0f32, 0usize);
            for v in &p[y * w + x0..y * w + x1] {
                if !v.is_nan() {
                    s += v;
                    n += 1;
                }
            }
            if 2 * n >= x1 - x0 { s / n as f32 } else { f32::NAN }
        })
        .collect()
}

/// The step across row `y` of a profile: the mean of `k` rows below less the mean of `k` above
/// (NaN when any is unknown).
fn step(p: &[f32], y: usize, k: usize) -> f32 {
    if y < k || y + k >= p.len() {
        return f32::NAN;
    }
    let below: f32 = p[y + 1..=y + k].iter().sum();
    let above: f32 = p[y - k..y].iter().sum();
    (below - above) / k as f32
}

/// Where along a profile the picture steps from one band to another with calm above it (sky):
/// the strongest few, strongest first.
fn strip_candidates(pl: &[f32], pc: &[f32], h: usize) -> Vec<Cand> {
    let st: Vec<(f32, f32, f32)> = (0..h)
        .map(|y| {
            let (dl, dc) = (step(pl, y, STEP), step(pc, y, STEP));
            (dl, dc, (dl * dl + dc * dc).sqrt())
        })
        .collect();
    // How busy the picture is just above each row: the largest small-scale step there.
    let fine: Vec<f32> = (0..h)
        .map(|y| {
            let (a, b) = (step(pl, y, 2), step(pc, y, 2));
            (a * a + b * b).sqrt()
        })
        .collect();
    let calm_rows = (h as f32 * 0.1) as usize;
    let mut out: Vec<Cand> = vec![];
    // Below a whole band of sky: the top band of a stripy picture (tiles, blinds) has calm above it
    // only because the frame ends there.
    for y in calm_rows.max(STEP)..h.saturating_sub(STEP) {
        let s = st[y].2;
        // A visible step (≈1.5 grey levels), and the peak of its neighbourhood.
        if s.is_nan() || s < 0.006 || (y - STEP..=y + STEP).any(|j| j != y && st[j].2 > s) {
            continue;
        }
        // Sky above: nothing in the band above steps by more than a third as much.
        let top = y.saturating_sub(calm_rows);
        let (mut busy, mut seen) = (0f32, 0usize);
        for f in &fine[top..y.saturating_sub(STEP + 2).max(top)] {
            if !f.is_nan() {
                busy = busy.max(*f);
                seen += 1;
            }
        }
        if seen < calm_rows / 3 || busy > 0.35 * s {
            continue;
        }
        // Sub-pixel: the parabola through the peak and its neighbours.
        let (a, b, c) = (st[y - 1].2, s, st[y + 1].2);
        let den = a - 2.0 * b + c;
        let off = if den.abs() > 1e-9 && !a.is_nan() && !c.is_nan() { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
        // The step lies between row y and y + 1.
        out.push(Cand { y: y as f32 + 0.5 + off, dl: st[y].0, dc: st[y].1, s });
    }
    out.sort_by(|a, b| b.s.total_cmp(&a.s));
    out.truncate(5);
    out
}

/// Whether two steps are the same kind (brighter or darker, bluer or redder): cosine ≥ 0.7.
fn alike(a: (f32, f32), b: (f32, f32)) -> bool {
    let n = (a.0 * a.0 + a.1 * a.1).sqrt() * (b.0 * b.0 + b.1 * b.1).sqrt();
    n > 0.0 && (a.0 * b.0 + a.1 * b.1) / n >= 0.7
}

/// The sea horizon: one straight step between calm sky and the water, found strip by strip down the
/// frame and fitted across it with RANSAC, so a person standing across it, the sun's glare on it,
/// a misty low-contrast edge or a vignette only take strips away.
fn band_horizon(img: &RgbImage, person: Option<&Mask>) -> BandRead {
    let none = |why: &str| BandRead { read: None, line: None, why: why.into() };
    let (w, h, l, c) = planes(img, person);
    if w < STRIPS * 4 || h < 40 {
        return none("too small");
    }
    let sw = w as f32 / STRIPS as f32;
    let strips: Vec<(f32, Vec<Cand>)> = (0..STRIPS)
        .map(|i| {
            let (x0, x1) = ((i as f32 * sw) as usize, (((i + 1) as f32 * sw) as usize).min(w));
            let (pl, pc) = (profile(&l, w, h, x0, x1), profile(&c, w, h, x0, x1));
            ((x0 + x1) as f32 / 2.0, strip_candidates(&pl, &pc, h))
        })
        .collect();
    let max_slope = (MAX_TILT + 2.0).to_radians().tan();
    let tol = 2.5; // px: a strip's step sits on the line at the strip's middle, give or take noise
    // Support of a line: the strips with a like step on it. (count, strength, which strips)
    let support = |a: f32, b: f32, e: (f32, f32)| {
        let (mut n, mut s, mut set) = (0usize, 0f32, 0u64);
        for (i, (x, cs)) in strips.iter().enumerate() {
            if let Some(k) = cs.iter().find(|k| (k.y - (a * x + b)).abs() <= tol && alike((k.dl, k.dc), e)) {
                n += 1;
                s += k.s;
                set |= 1 << i;
            }
        }
        (n, s, set)
    };
    // Every pair of candidates from strips at least a quarter of the width apart.
    let mut lines: Vec<Fit> = vec![];
    for i in 0..STRIPS {
        for j in i + STRIPS / 4..STRIPS {
            for p in &strips[i].1 {
                for q in &strips[j].1 {
                    let e = (p.dl + q.dl, p.dc + q.dc);
                    if !alike((p.dl, p.dc), (q.dl, q.dc)) {
                        continue;
                    }
                    let a = (q.y - p.y) / (strips[j].0 - strips[i].0);
                    if a.abs() > max_slope {
                        continue;
                    }
                    let b = p.y - a * strips[i].0;
                    let (n, s, set) = support(a, b, e);
                    lines.push(Fit { n, s, a, b, e, set });
                }
            }
        }
    }
    if lines.is_empty() {
        return none("no step from calm sky runs across the frame");
    }
    lines.sort_by(|x, y| y.n.cmp(&x.n).then(y.s.total_cmp(&x.s)));
    // The sea horizon is the highest of the well-supported lines: below it come the surf, the
    // shoreline and a pool's edge, often stronger steps (bright water on dark sand) but not level.
    let mid = |l: &Fit| l.a * w as f32 / 2.0 + l.b;
    let strong = (lines[0].n / 2).max(10);
    let top = lines.iter().filter(|l| l.n >= strong).map(mid).fold(f32::MAX, f32::min);
    let pick = lines.iter().position(|l| l.n >= strong && mid(l) <= top + 4.0).unwrap_or(0);
    let Fit { n: n0, a: a0, b: b0, e: e0, .. } = lines[pick];
    // Refine column by column near the line: the strongest like step within 3 px, sub-pixel.
    let en = (e0.0 * e0.0 + e0.1 * e0.1).sqrt();
    let (ul, uc) = (e0.0 / en, e0.1 / en);
    let mut pts: Vec<(f32, f32, f32)> = vec![]; // (x, y, weight)
    let mut strengths = vec![];
    // Columns where the line can't be seen: behind a person, in the sun's blown glare, off the frame.
    let (mut sampled, mut hidden) = (0usize, 0usize);
    for x in (2..w - 2).step_by(2) {
        sampled += 1;
        let yp = a0 * x as f32 + b0;
        let (pl, pc) = (column(&l, w, h, x, yp), column(&c, w, h, x, yp));
        let Some((pl, pc, y0)) = pl.zip(pc).map(|((pl, y0), (pc, _))| (pl, pc, y0)) else {
            hidden += 1;
            continue;
        };
        let mid = (yp - y0 as f32) as isize;
        // Hidden: a person's matte, or blown on both sides of the line (the sun's glare sitting on
        // it). A white sky blown above a darker sea is the horizon itself, the hazy case this route
        // is for, so one clipped side isn't enough.
        let cut = mid.clamp(0, pl.len() as isize) as usize;
        let blown = |s: &[f32]| !s.is_empty() && s.iter().sum::<f32>() / s.len() as f32 > 0.96;
        if pl.iter().any(|v| v.is_nan()) || (blown(&pl[..cut]) && blown(&pl[cut..])) {
            hidden += 1;
            continue;
        }
        let proj: Vec<f32> = (0..pl.len()).map(|i| ul * step(&pl, i, STEP) + uc * step(&pc, i, STEP)).collect();
        let mut best: Option<(usize, f32)> = None;
        for i in (mid - 3).max(1)..=(mid + 3).min(proj.len() as isize - 2) {
            let v = proj[i as usize];
            if !v.is_nan() && v > 0.0 && best.is_none_or(|b| v > b.1) {
                best = Some((i as usize, v));
            }
        }
        let Some((i, v)) = best else { continue };
        let (pa, pb) = (proj[i - 1], proj[i + 1]);
        let den = pa - 2.0 * v + pb;
        let off = if den.abs() > 1e-9 && !pa.is_nan() && !pb.is_nan() { (0.5 * (pa - pb) / den).clamp(-0.5, 0.5) } else { 0.0 };
        pts.push((x as f32, y0 as f32 + i as f32 + 0.5 + off, v));
        strengths.push(v);
    }
    if pts.len() < 8 {
        return none("the line it found can't be followed column by column");
    }
    strengths.sort_by(f32::total_cmp);
    let med = strengths[strengths.len() / 2];
    pts.retain(|p| p.2 >= 0.4 * med);
    // Robust fit: Tukey's biweight, 1.5 px.
    let (mut a, mut b) = (a0, b0);
    let mut wts = vec![1f32; pts.len()];
    for _ in 0..6 {
        let (mut s0, mut sx, mut sy, mut sxx, mut sxy) = (0f64, 0f64, 0f64, 0f64, 0f64);
        for (p, &wt) in pts.iter().zip(&wts) {
            let (x, y, wt) = (p.0 as f64, p.1 as f64, wt as f64);
            s0 += wt;
            sx += wt * x;
            sy += wt * y;
            sxx += wt * x * x;
            sxy += wt * x * y;
        }
        let det = s0 * sxx - sx * sx;
        if det.abs() < 1e-9 {
            break;
        }
        a = ((s0 * sxy - sx * sy) / det) as f32;
        b = ((sxx * sy - sx * sxy) / det) as f32;
        for (p, wt) in pts.iter().zip(wts.iter_mut()) {
            let r = (p.1 - (a * p.0 + b)) / 1.5;
            *wt = if r.abs() < 1.0 { (1.0 - r * r).powi(2) } else { 0.0 };
        }
    }
    let inl: Vec<&(f32, f32, f32)> = pts.iter().zip(&wts).filter(|(_, wt)| **wt > 0.0).map(|(p, _)| p).collect();
    let tilt = a.atan().to_degrees();
    let line = Some((a, b));
    if inl.len() < 8 {
        return BandRead { read: None, line, why: "the line doesn't hold column by column".into() };
    }
    let rms = (inl.iter().map(|p| (p.1 - (a * p.0 + b)).powi(2)).sum::<f32>() / inl.len() as f32).sqrt();
    // How much of the width the horizon was seen across, and from where to where.
    let cover = inl.len() as f32 / (sampled - hidden).max(1) as f32;
    let lo = inl.iter().map(|p| p.0).fold(f32::MAX, f32::min);
    let hi = inl.iter().map(|p| p.0).fold(f32::MIN, f32::max);
    // The stretch it was seen along. (Counting hidden columns beyond it as seen let photo booths and
    // crowds through on the owner's frames.)
    let extent = (hi - lo) / w as f32;
    // Seen in more than eight strips (fully trusted from fourteen), across a good part of the
    // width, and straight.
    let mut conf = ((cover - 0.25) / 0.3).clamp(0.0, 1.0) * ((1.6 - rms) / 0.8).clamp(0.0, 1.0) * ((n0 as f32 - 8.0) / 6.0).clamp(0.0, 1.0);
    let mut why = format!(
        "sea horizon {tilt:+.2}° in {n0}/{STRIPS} strips, seen in {:.0}% of the columns where it isn't hidden ({:.0}% hidden; from {:.0}% to {:.0}%), {rms:.2} px off the line",
        cover * 100.0,
        hidden as f32 / sampled as f32 * 100.0,
        lo / w as f32 * 100.0,
        hi / w as f32 * 100.0
    );
    if extent < 0.6 {
        conf = 0.0;
        why += ", too short a stretch";
    }
    // Another line at another tilt that crosses it in the frame, well supported by strips of its
    // own: two contradicting horizons. (A shoreline below at another tilt is just a beach.)
    let (_, _, mine) = support(a, b, e0);
    if let Some(r) = lines.iter().find(|r| {
        let rt = r.a.atan().to_degrees();
        let (left, right) = (r.b - b, (r.a - a) * w as f32 + r.b - b);
        let own = (r.set & !mine).count_ones() as f32;
        (rt - tilt).abs() > 0.5 && left * right <= 0.0 && own >= (0.5 * n0 as f32).max(8.0)
    }) {
        conf *= 0.5;
        why += &format!(", rival {:+.2}° in {} strips", r.a.atan().to_degrees(), r.n);
    }
    BandRead { read: Some((tilt, conf)), line, why }
}

/// The column at `x` (5 px wide) from 8 px above `y` to 8 px below, kept inside the frame, and its
/// first row; None where too little of it is in the frame.
fn column(p: &[f32], w: usize, h: usize, x: usize, y: f32) -> Option<(Vec<f32>, usize)> {
    let (yi, h_) = (y as isize, h as isize);
    let y0 = (yi - 3 - STEP as isize - 1).clamp(0, h_) as usize;
    let y1 = (yi + 4 + STEP as isize + 1).clamp(0, h_) as usize;
    if y1 <= y0 + 2 * STEP + 2 {
        return None;
    }
    let (x0, x1) = (x.saturating_sub(2), (x + 3).min(w));
    Some((profile(&p[y0 * w..y1 * w], w, y1 - y0, x0, x1), y0))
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

    /// A golden-hour beach as the owner shoots it: a sea horizon tilted by `t`°, at `at` of the
    /// height, with a person standing across it, the sun's glare sitting on it, a diffusion
    /// filter's haze (low contrast, a soft edge, bloom) and a vignette. Also the person's matte.
    fn beach(t: f32, w: u32, h: u32, at: f32, seed: u64) -> (RgbImage, image::GrayImage) {
        let mut rng = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
        let mut noise = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % 1000) as f32 / 1000.0 - 0.5
        };
        let tn = t.to_radians().tan();
        let (fw, fh) = (w as f32, h as f32);
        // The person: a body from below the frame up past the horizon, a head on top.
        let (px, pw) = (fw * 0.42, fw * 0.14);
        let (top, head) = (fh * at - fh * 0.25, fh * 0.07);
        let person = |x: f32, y: f32| {
            let body = (x - px).abs() < pw / 2.0 && y > top + head;
            let (dx, dy) = ((x - px) / (head * 0.8), (y - top) / head);
            body || dx * dx + dy * dy <= 1.0
        };
        // The sun on the horizon, right of the person.
        let (sx, sy) = (fw * 0.68, fh * at + (fw * 0.68 - fw / 2.0) * tn - fh * 0.02);
        let mut img = RgbImage::from_fn(w, h, |x, y| {
            let (xf, yf) = (x as f32 + 0.5, y as f32 + 0.5);
            let hy = fh * at + (xf - fw / 2.0) * tn;
            let a = ((yf - hy) + 0.5).clamp(0.0, 1.0);
            let f = yf / fh;
            // Hazy evening sky over a sea only a little darker, waves as noise.
            let sky = [205.0 - 30.0 * f, 175.0 - 20.0 * f, 150.0];
            let n = 14.0 * noise();
            let sea = [176.0 + n, 150.0 + n, 128.0 + n];
            let mut c: [f32; 3] = std::array::from_fn(|i| sky[i] * (1.0 - a) + sea[i] * a);
            if person(xf, yf) {
                c = [40.0, 32.0, 30.0];
            }
            // Glare: a blown disc and a wide bloom.
            let d = ((xf - sx).powi(2) + (yf - sy).powi(2)).sqrt() / fw;
            let g = 255.0 * (-(d / 0.05).powi(2)).exp() + 60.0 * (-(d / 0.18).powi(2)).exp();
            // Vignette: the corners a stop down.
            let r2 = ((xf / fw - 0.5).powi(2) + (yf / fh - 0.5).powi(2)) / 0.5;
            let v = 1.0 - 0.5 * r2;
            Rgb(c.map(|c| ((c + g) * v).clamp(0.0, 255.0) as u8))
        });
        // The filter's softness: the edge spread over several pixels.
        img = image::imageops::blur(&img, fw / 700.0);
        let matte = image::GrayImage::from_fn(w, h, |x, y| image::Luma([if person(x as f32 + 0.5, y as f32 + 0.5) { 255 } else { 0 }]));
        (img, matte)
    }

    /// The owner's beach frames: a person across the horizon, glare, haze, a vignette, small and
    /// larger tilts, landscape and portrait; with and without the person's matte.
    #[test]
    fn levels_a_hazy_beach_horizon_behind_a_person() {
        for (i, t) in [-5.0f32, -2.0, -0.5, 0.5, 1.5, 3.0, 5.0].into_iter().enumerate() {
            for (w, h, at) in [(1200u32, 800u32, 0.45f32), (800, 1200, 0.55)] {
                let (img, matte) = beach(t, w, h, at, i as u64 + 11);
                for m in [None, Some(&matte)] {
                    let d = diagnose(&img, m);
                    let a = d.level.angle.unwrap_or_else(|| panic!("tilt {t} {w}x{h} matte {}: {}", m.is_some(), d.why));
                    assert!((a + t).abs() <= 0.15, "tilt {t} {w}x{h}: got {a} ({})", d.why);
                }
            }
        }
    }

    /// The old route alone refuses a hazy horizon (that was the bug), the band route finds it.
    #[test]
    fn a_hazy_horizon_is_found_by_its_bands() {
        let (img, _) = beach(1.2, 1200, 800, 0.45, 5);
        let g = gray(&img, SIZE);
        let segs = segments(&g);
        let band = band_horizon(&img, None);
        let (t, c) = band.read.unwrap_or_else(|| panic!("{}", band.why));
        assert!((t - 1.2).abs() <= 0.1 && c >= ACT_FROM, "{}", band.why);
        let old = horizon(&segs, g.w as f32, g.h as f32);
        assert!(old.read.is_none_or(|r| r.1 < ACT_FROM), "the line route alone: {}", old.why);
    }

    /// A beach: the shoreline below (bright water on dark sand, a much stronger edge, and not
    /// level) must not win over the faint sea horizon above it.
    #[test]
    fn the_horizon_not_the_shoreline() {
        for t in [-1.0f32, 0.6, 2.5] {
            let (mut img, _) = beach(t, 1200, 800, 0.4, 3);
            let s = (t + 1.8).to_radians().tan();
            for (x, y, p) in img.enumerate_pixels_mut() {
                if y as f32 > 800.0 * 0.62 + (x as f32 - 600.0) * s {
                    *p = Rgb([45, 38, 34]);
                }
            }
            let d = diagnose(&img, None);
            let a = d.level.angle.unwrap_or_else(|| panic!("tilt {t}: {}", d.why));
            assert!((a + t).abs() <= 0.15, "tilt {t}: got {a} ({})", d.why);
        }
    }

    /// A hazy sky blown to pure white over a darker sea: the clipped side is the sky, not glare, so
    /// the band route still follows the edge column by column.
    #[test]
    fn a_blown_white_sky_over_the_sea() {
        for (i, t) in [-3.0f32, -0.7, 1.2, 4.0].into_iter().enumerate() {
            let mut rng = (i as u64 + 21).wrapping_mul(0x9E3779B97F4A7C15) | 1;
            let mut noise = move || {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                (rng % 1000) as f32 / 1000.0 - 0.5
            };
            let tn = t.to_radians().tan();
            let img = RgbImage::from_fn(1200, 800, |x, y| {
                let hy = 800.0 * 0.45 + (x as f32 + 0.5 - 600.0) * tn;
                if (y as f32 + 0.5) < hy {
                    return Rgb([255, 255, 255]);
                }
                let n = 14.0 * noise();
                Rgb([150.0 + n, 160.0 + n, 170.0 + n].map(|v| v.clamp(0.0, 255.0) as u8))
            });
            let band = band_horizon(&img, None);
            let (a, c) = band.read.unwrap_or_else(|| panic!("tilt {t}: {}", band.why));
            assert!((a - t).abs() <= 0.15 && c >= ACT_FROM, "tilt {t}: {}", band.why);
            let d = diagnose(&img, None);
            let a = d.level.angle.unwrap_or_else(|| panic!("tilt {t}: {}", d.why));
            assert!((a + t).abs() <= 0.15, "tilt {t}: got {a} ({})", d.why);
        }
    }

    /// A horizon at the bottom edge, or tilted off the frame there, is read without panicking.
    #[test]
    fn a_horizon_at_the_bottom_edge() {
        for (t, at) in [(0.0f32, 0.985), (2.0, 0.97), (-4.0, 0.99), (6.0, 0.95)] {
            let (img, _) = beach(t, 1200, 800, at, 9);
            let _ = band_horizon(&img, None);
            let _ = diagnose(&img, None);
        }
        // The line's ends above the top and below the bottom of the frame: the column is clamped.
        let p = vec![0.5f32; 100 * 50];
        assert!(column(&p, 100, 50, 10, -30.0).is_none());
        assert!(column(&p, 100, 50, 10, 80.0).is_none());
        assert!(column(&p, 100, 50, 10, 45.0).is_some_and(|(c, y0)| y0 + c.len() <= 50));
    }

    /// Regularly repeating horizontal edges (tiles, a brick wall) aren't a sky over the sea.
    #[test]
    fn repeating_edges_are_not_a_sea_horizon() {
        let img = RgbImage::from_fn(1200, 800, |x, y| {
            let v = if (y / 60) % 2 == 0 { 150 } else { 120 } + ((x / 7) % 2) as u8 * 6;
            Rgb([v, v, v])
        });
        let b = band_horizon(&img, None);
        assert!(b.read.is_none_or(|r| r.1 < ACT_FROM), "{}", b.why);
    }
}
