//! The lift check (stream UICLUB, ADR 0028): what a `people` lift draws that the photo doesn't have
//! (ADR 0027, docs/research/matteedge.md), run as part of a suggestion's check and reported beside
//! the keep-out check (`autoface::Check::lift`). Read only: two renders in memory at [`SCAN_PX`].
//!
//! The photo is rendered with its edit (A) and with the mask's EV at nearly 0 (B: no lift, no
//! falloff, everything else the same; Pop, Sheen, Mist, Halation, roll-off and Blacks off in both,
//! so the ratio is the lift's alone). The lift is `L = log2(A / B)` in linear light; flagged:
//!
//! - **edge**: long chains of pixels where L changes faster than [`TOL`] EV per 1% of the long
//!   edge across one surface of the photo (along the lift's gradient, [`ACROSS`] either side of
//!   the step, every channel within [`SAME`] EV: a cut across a skirt or a shoulder, not the lift's
//!   feather beside a person's outline or a light trail), where the lift changes by [`STEP`] within
//!   1% of the long edge round it, hard ([`HARD`]) and showing ([`SHOWS`] of display brightness);
//! - **hole**: places the lift dips (0.6 EV under the most lifted within 2% of the long edge)
//!   enclosed by pixels lifted more, on the same surface;
//! - **split skin**: one connected patch of visible skin partly lifted and partly in the falloff (a
//!   missed arm, half a body). Skin is a skin test, not brightness: hue [`SKIN_HUE`], saturation
//!   [`SKIN_SAT`], lit ([`SKIN_LIT`]) and inside a person (Vision's matte of the photo, where there
//!   is one). Without it, orange laser lines (saturated, outside anyone) and the dark brown above a
//!   head (too dark to be lit skin) were taken for skin (stream UICLUB: DSC01288, DSC01294,
//!   DSC01315).
//!
//! `examples/liftscan.rs` runs it over real picks with contact-sheet tiles.

use super::grade::SubjectShape;
use super::{Base, Edit};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The long edge the check renders at (the scan's constants are shares of the long edge). 768: at 512 a cut
/// read barely over [`HARD`] and a small hole (DSC01218) was lost on the 05ba64e people code;
/// 768 catches all 11 of the 69 picks it flagged at 1024, ~0.22 s a photo (stream UICLUB).
pub const SCAN_PX: u32 = 768;
/// How fast the lift may change away from the photo's edges, EV per 1% of the long edge.
pub const TOL: f32 = 0.5;
/// A flagged edge changes the lift by at least this much (EV) within 1% of the long edge…
pub const STEP: f32 = 0.6;
/// …and the display brightness by at least this (0…1: 15 of 255 levels).
pub const SHOWS: f32 = 0.06;
/// A flagged edge is hard: its steepest tenth changes the lift by at least this much per 1% of the
/// long edge (the people lift's own feather round an outline, `matte::SOFT`, `matte::GROW`, is
/// gentler).
pub const HARD: f32 = 2.5;
/// A flagged edge chain at least this long (a share of the long edge).
pub const EDGE_LEN: f32 = 0.03;
/// Visible: display luminance of the brighter render at least this.
pub const VISIBLE: f32 = 0.08;
/// One surface: the photo (each channel, softened by 0.3% of the long edge) all along a line across
/// a step, this far either side (a share of the long edge), within `SAME` EV.
pub const ACROSS: f32 = 0.012;
pub const SAME: f32 = 0.6;
/// Skin: hue (degrees) in this range…
pub const SKIN_HUE: (f32, f32) = (0.0, 45.0);
/// …saturation (HSV) in this range (laser lines and coloured light are past the top)…
pub const SKIN_SAT: (f32, f32) = (0.15, 0.75);
/// …lit: display luminance at least this (the dark brown of hair or a room isn't lit skin)…
pub const SKIN_LIT: f32 = 0.18;
/// …and inside a person: the photo's matte at least this.
pub const SKIN_PERSON: f32 = 0.5;

/// One place the lift check flagged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct LiftFlag {
    /// "edge", "hole" or "split skin".
    pub what: String,
    /// Centre, fractions of the cropped output.
    pub x: f32,
    pub y: f32,
    /// Its extent (an edge's length; a hole's or skin's side), a share of the long edge.
    pub size: f32,
    /// An edge's steepness, EV per 1% of the long edge (0 for the rest).
    #[serde(default)]
    pub slope: f32,
}

/// The lift check of a `people` lift.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct LiftCheck {
    /// Nothing flagged.
    pub ok: bool,
    /// Why not, in a sentence with the place.
    pub why: Option<String>,
    pub flags: Vec<LiftFlag>,
}

/// A scan's flag with its pixels (for pictures of it).
#[derive(Debug, Clone)]
pub struct Found {
    pub flag: LiftFlag,
    pub pixels: Vec<usize>,
}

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
    match image::ImageBuffer::<image::Luma<f32>, Vec<f32>>::from_raw(w as u32, h as u32, v.to_vec()) {
        Some(g) => image::imageops::blur(&g, s).into_raw(),
        None => v.to_vec(),
    }
}

/// Sobel gradient magnitude, per px.
fn grad(v: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0f32; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let p = |dx: i64, dy: i64| v[(y as i64 + dy) as usize * w + (x as i64 + dx) as usize];
            let gx = (p(1, -1) + 2.0 * p(1, 0) + p(1, 1) - p(-1, -1) - 2.0 * p(-1, 0) - p(-1, 1)) / 8.0;
            let gy = (p(-1, 1) + 2.0 * p(0, 1) + p(1, 1) - p(-1, -1) - 2.0 * p(0, -1) - p(1, -1)) / 8.0;
            out[y * w + x] = gx.hypot(gy);
        }
    }
    out
}

/// 8-connected pieces of `on`: label per pixel, and each piece's pixels (piece 0 is empty).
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

/// Hue (degrees) and HSV saturation of a pixel.
fn hue_sat(p: &image::Rgb<u8>) -> (f32, f32) {
    let c = p.0.map(|v| v as f32 / 255.0);
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = mx - mn + 1e-9;
    let h = if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } * 60.0;
    (h, if mx > 0.0 { (mx - mn) / mx } else { 0.0 })
}

/// Is a pixel of B skin (see the module)? `person`: how much it is a person (1 without a matte).
pub fn is_skin(p: &image::Rgb<u8>, person: f32) -> bool {
    let (h, s) = hue_sat(p);
    (SKIN_HUE.0..=SKIN_HUE.1).contains(&h)
        && (SKIN_SAT.0..=SKIN_SAT.1).contains(&s)
        && lum(p).powf(1.0 / 2.2) >= SKIN_LIT
        && person >= SKIN_PERSON
}

fn centre(p: &[usize], w: usize, h: usize) -> [f32; 2] {
    let (sx, sy) = p.iter().fold((0f32, 0f32), |s, &i| (s.0 + (i % w) as f32, s.1 + (i / w) as f32));
    let n = p.len().max(1) as f32;
    [sx / n / w as f32, sy / n / h as f32]
}

/// The scan of one frame: A (as rendered) and B (no lift), the same size; `person` per pixel of
/// them (0…1; None: no matte, skin needn't be in a person). Returns what it flags and the lift L.
pub fn scan(a: &RgbImage, b: &RgbImage, person: Option<&[f32]>) -> (Vec<Found>, Vec<f32>) {
    let (w, h) = (a.width() as usize, a.height() as usize);
    if w < 8 || h < 8 || a.dimensions() != b.dimensions() {
        return (vec![], vec![]);
    }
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
    // it along the lift's gradient.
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
    let r1 = (0.01 * le).round() as usize;
    let hi = dilate(&ls.iter().map(|v| v + 10.0).collect::<Vec<_>>(), w, h, r1);
    let lo = dilate(&ls.iter().map(|v| 10.0 - v).collect::<Vec<_>>(), w, h, r1);
    let bright = dilate(&lb.iter().map(|v| v.powf(1.0 / 2.2)).collect::<Vec<_>>(), w, h, r1);
    let median = |mut v: Vec<f32>, q: usize| {
        v.sort_by(f32::total_cmp);
        v[(v.len() * q / 10).min(v.len() - 1)]
    };
    for p in ps.into_iter().skip(1) {
        let range = median(p.iter().map(|&i| (hi[i] - 10.0) + (lo[i] - 10.0)).collect(), 5);
        let shows = median(p.iter().map(|&i| bright[i] * (1.0 - (-((hi[i] - 10.0) + (lo[i] - 10.0)) / 2.2).exp2())).collect(), 5);
        if range < STEP || shows < SHOWS {
            continue;
        }
        let slope = median(p.iter().map(|&i| gl[i] * pct).collect(), 9);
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
            found.push(Found { flag: LiftFlag { what: "edge".into(), x: at[0], y: at[1], size: ext, slope }, pixels: p });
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
            let at = centre(p, w, h);
            let size = (p.len() as f32 / (w * h) as f32).sqrt();
            found.push(Found { flag: LiftFlag { what: "hole".into(), x: at[0], y: at[1], size, slope: 0.0 }, pixels: p.clone() });
        }
    }
    // Split skin: one patch of visible skin, partly lifted, partly in the falloff.
    let skin: Vec<bool> =
        b.pixels().enumerate().map(|(i, p)| vis[i] && is_skin(p, person.and_then(|m| m.get(i).copied()).unwrap_or(1.0))).collect();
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
            let at = centre(&down, w, h);
            let size = (down.len() as f32 / (w * h) as f32).sqrt();
            found.push(Found { flag: LiftFlag { what: "split skin".into(), x: at[0], y: at[1], size, slope: 0.0 }, pixels: down });
        }
    }
    (found, l)
}

/// The edit the check renders (A): the tools that act on the picture's own brightness off.
pub fn plain(e: &Edit) -> Edit {
    Edit { pop: 0.0, sheen: 0.0, mist: 0.0, halation: 0.0, rolloff: 0.0, blacks: 0.0, ..e.clone() }
}

/// The two renders of an edit (A, B) at `px` and the photo's person matte in them; None when the
/// edit has no `people` lift or the photo can't be rendered.
pub fn renders(file: &Path, edit: &Edit, px: u32) -> Option<(RgbImage, RgbImage, Option<Vec<f32>>)> {
    let e = edit.sanitize();
    if e.mask.as_ref().is_none_or(|m| m.subject != SubjectShape::People) {
        return None;
    }
    let e = plain(&e);
    // Decoded so the cropped output is at least `px`, then brought to `px` (the constants are shares
    // of the long edge; a tight crop would otherwise scan a small picture).
    let size = super::export::Size::LongEdge { px };
    let d = super::decode_base(file, super::decode_size(&e, &size), e.profile.base(Base::Best))?;
    let fit = |img: RgbImage| {
        let (w, h) = img.dimensions();
        let (nw, nh) = size.fit(w, h);
        if (nw, nh) == (w, h) { img } else { image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle) }
    };
    let a = fit(super::render_decoded(file, d.clone(), &e));
    let mut flat = e.clone();
    if let Some(m) = flat.mask.as_mut() {
        m.ev = 1e-3;
    }
    let b = fit(super::render_decoded(file, d, &flat));
    let (w, h) = (a.width() as f32, a.height() as f32);
    let person = super::matte::for_photo(file).map(|matte| {
        let aspect = super::subjects::aspect_of(file).unwrap_or(w / h.max(1.0));
        let placed = super::matte::Placed {
            matte,
            map: super::matte::OutputMap::new(e.quarter, &e.geometry_of(), aspect),
            exposure: e.exposure,
            knee: super::process(e.process).knee,
        };
        (0..a.width() * a.height())
            .map(|i| placed.person((i % a.width()) as f32 + 0.5, (i / a.width()) as f32 + 0.5, w, h))
            .collect::<Vec<f32>>()
    });
    Some((a, b, person))
}

/// What a list of flags says, in a sentence.
fn why_of(flags: &[LiftFlag]) -> Option<String> {
    let f = flags.first()?;
    let what = match f.what.as_str() {
        "edge" => "the lift has a hard edge the photo doesn't",
        "hole" => "the lift has a hole",
        _ => "skin is half lifted, half in the falloff",
    };
    let more = if flags.len() > 1 { format!(" (and {} more)", flags.len() - 1) } else { String::new() };
    Some(format!("{what} at ({:.2}, {:.2}){more}: the lift may miss part of a person", f.x, f.y))
}

/// The lift check of `edit` on `file` (see the module); None when the edit has no `people` lift or
/// the photo can't be rendered.
pub fn check(file: &Path, edit: &Edit) -> Option<LiftCheck> {
    let (a, b, person) = renders(file, edit, SCAN_PX)?;
    let (found, _) = scan(&a, &b, person.as_deref());
    let flags: Vec<LiftFlag> = found.into_iter().map(|f| f.flag).collect();
    Some(LiftCheck { ok: flags.is_empty(), why: why_of(&flags), flags })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two renders of a lit figure on a dark floor: B the photo, A with the lift.
    fn pair(lift: impl Fn(u32, u32) -> f32) -> (RgbImage, RgbImage) {
        let b = RgbImage::from_fn(600, 450, |x, y| {
            let n = ((x * 7 + y * 13) % 5) as u8;
            if (180..420).contains(&x) && (60..450).contains(&y) {
                image::Rgb([150 + n, 105 + n, 85 + n])
            } else {
                image::Rgb([20 + n, 18, 24])
            }
        });
        let a = RgbImage::from_fn(600, 450, |x, y| {
            let p = b.get_pixel(x, y);
            let g = lift(x, y).exp2();
            image::Rgb(p.0.map(|c| {
                let l = lin(c) * g;
                let s = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
                (s.clamp(0.0, 1.0) * 255.0).round() as u8
            }))
        });
        (a, b)
    }

    /// A lift that follows the figure's outline (feathered beside it) flags nothing; one that cuts
    /// across the figure's skin flags a hard edge and split skin; orange light outside anyone isn't
    /// skin.
    #[test]
    fn a_cut_across_skin_is_flagged_and_the_outline_is_not() {
        let feather = |x: u32, _y: u32| {
            let d = (x as f32 - 300.0).abs() - 120.0; // inside the figure: negative
            (1.0 - (d / 6.0).clamp(0.0, 1.0)) * 1.2
        };
        let (a, b) = pair(feather);
        let (found, _) = scan(&a, &b, None);
        assert!(found.is_empty(), "{:?}", found.iter().map(|f| &f.flag).collect::<Vec<_>>());
        let cut = |x: u32, y: u32| if (180..420).contains(&x) && y < 240 { 1.6 } else { 0.0 };
        let (a, b) = pair(cut);
        let (found, _) = scan(&a, &b, None);
        let what: Vec<&str> = found.iter().map(|f| f.flag.what.as_str()).collect();
        assert!(what.contains(&"edge") && what.contains(&"split skin"), "{what:?}");
        // The same cut with the figure outside every person: no split skin (an edge still).
        let none = vec![0.0; 600 * 450];
        let (found, _) = scan(&a, &b, Some(&none));
        assert!(!found.iter().any(|f| f.flag.what == "split skin"));
        // Saturated orange (a laser line) and dark brown aren't skin; lit skin is.
        assert!(!is_skin(&image::Rgb([250, 120, 10]), 1.0));
        assert!(!is_skin(&image::Rgb([40, 28, 20]), 1.0));
        assert!(is_skin(&image::Rgb([200, 140, 110]), 1.0));
        assert!(!is_skin(&image::Rgb([200, 140, 110]), 0.0));
    }
}
