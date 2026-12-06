//! Process 6's Face retouch (ADR 0032): wrinkles on facial skin softened where they are, the skin's
//! pores and every feature left as they were. Mirrored in `src/develop/gpu` (the Edit view's shaders:
//! `rdown`, `retouch`).
//!
//! Frequency separation on the developed picture's luminance (display space), only through the
//! facial-skin mask (`skin`):
//!
//! - **Where**: `m` = the skin map placed in this output (`skin::Placed`: the face's skin, feathered,
//!   less eyes, brows, lips and nostrils) × [`skin_test`] of the pixel itself (hair over the forehead,
//!   sunglasses, a beard: out, at the render's own resolution).
//! - **Bands**: two blurs of the luminance at radii that follow the main face's width
//!   (`retouch_fine`, `retouch_coarse` × it), each a *normalised* blur over the skin alone
//!   (`blur(l·m) / blur(m)`), so the eyes, the hair or the background next to the skin never pull its
//!   blurs (no halo round the eyes or at the face's edge). Above the fine radius (`l − B_fine`) is the
//!   texture: pores, fine hairs, the skin's grain: never touched. Below the coarse radius (`B_coarse`)
//!   is the face's shape and light: never touched. Between them (`d = B_fine − B_coarse`) are the
//!   wrinkles: crow's feet, forehead lines, under-eye lines.
//! - **How**: the mid band is taken back, the dark creases (`d < 0`) by `retouch_fill`, the ridges
//!   beside them by `retouch_flatten` (less: dodging the creases' shadows is what retouchers do,
//!   rather than flattening the skin), with a coring that leaves large differences alone
//!   (`1 / (1 + (d / retouch_core)²)`: a cheekbone's or a nose's edge isn't a wrinkle). The amount is
//!   Amount, plus Under-eyes in the under-eye zone (the map's second channel), at most all of it.
//!
//! The new luminance is applied to every channel by one factor (hue and saturation kept). Grids as
//! Mist's (cell means, then a Gaussian on the grid, sampled bilinearly), each sized so its sigma is
//! about `retouch_cells` cells; the CPU builds them only round the skin.

use super::presence::{blur, grid_dims};
use super::skin::Placed;
use super::{Edit, Process};
use image::RgbImage;
use rayon::prelude::*;

const LUM: [f32; 3] = [0.2126, 0.7152, 0.0722];

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much a display-space colour (0…1) can be facial skin: reddish-orange hues (22° ± 40°), some
/// saturation but not a lot, not near black. Wider than Skin luminance's band (`grade::skin_weight`):
/// it only has to tell skin from what lies on it inside the face's outline. Mirrored in `skin.wgsl`.
pub fn skin_test(c: [f32; 3]) -> f32 {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let d = mx - mn + 1e-9;
    let h = if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } * 60.0;
    let s = if mx > 0.0 { (mx - mn) / (mx + 1e-9) } else { 0.0 };
    let dh = ((h - 22.0 + 180.0).rem_euclid(360.0) - 180.0).abs();
    let hue = smoothstep(0.0, 0.4, (1.0 - dh / 40.0).clamp(0.0, 1.0));
    hue * smoothstep(0.05, 0.15, s) * (1.0 - smoothstep(0.75, 0.9, s)) * smoothstep(0.06, 0.18, mx)
}

/// A grid's size and its Gaussian's sigma (cells) for a blur of `radius` (a share of the output's long
/// edge) on a `w`×`h` output: about [`Process::retouch_cells`] cells of sigma, never finer than a pixel.
/// Mirrored in `lib/gpu/uniforms.ts`.
pub fn grid_for(w: u32, h: u32, radius: f32, cells: f32) -> ((u32, u32), f32) {
    let long = w.max(h).max(1);
    let g = if radius > 0.0 { ((cells / radius) - 1e-3).ceil().clamp(1.0, long as f32) as u32 } else { long };
    let dims = grid_dims(w, h, g);
    (dims, radius * dims.0.max(dims.1) as f32)
}

/// The radii (shares of the output's long edge) of the fine and the coarse blur for the main face's
/// width `face` (a share of the output's long edge).
pub fn radii(p: &Process, face: f32) -> (f32, f32) {
    (p.retouch_fine * face, p.retouch_coarse * face)
}

/// Two quantities (`l·m`, `m`) averaged on a grid and blurred, kept only over a window of cells round
/// the skin (everything else is zero, so the blur there is too).
struct Grid {
    gw: usize,
    gh: usize,
    sx: f32,
    sy: f32,
    x0: usize,
    y0: usize,
    ww: usize,
    wh: usize,
    a: Vec<f32>,
    m: Vec<f32>,
}

impl Grid {
    /// `lm` and `m` per output pixel (`w`×`h`, zero outside `bbox` = x0, y0, x1, y1 exclusive).
    fn new(lm: &[f32], m: &[f32], w: u32, h: u32, dims: (u32, u32), sigma: f32, bbox: [usize; 4]) -> Grid {
        let (gw, gh) = (dims.0 as usize, dims.1 as usize);
        let edge = |i: usize, n: usize, len: u32| (i as u64 * len as u64).div_ceil(n as u64) as usize;
        let r = ((3.0 * sigma).ceil() as usize).clamp(1, 32);
        let margin = 2 * r + 2;
        let cell = |p: usize, n: usize, len: u32| (p as u64 * n as u64 / len as u64) as usize;
        let x0 = cell(bbox[0], gw, w).saturating_sub(margin);
        let y0 = cell(bbox[1], gh, h).saturating_sub(margin);
        let x1 = (cell(bbox[2].saturating_sub(1), gw, w) + margin + 1).min(gw);
        let y1 = (cell(bbox[3].saturating_sub(1), gh, h) + margin + 1).min(gh);
        let (ww, wh) = (x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1));
        let mut sa = vec![0f32; ww * wh];
        let mut sm = vec![0f32; ww * wh];
        sa.par_chunks_mut(ww).zip(sm.par_chunks_mut(ww)).enumerate().for_each(|(j, (ra, rm))| {
            let gj = y0 + j;
            let (py0, py1) = (edge(gj, gh, h), edge(gj + 1, gh, h));
            for (i, (oa, om)) in ra.iter_mut().zip(rm.iter_mut()).enumerate() {
                let gi = x0 + i;
                let (px0, px1) = (edge(gi, gw, w), edge(gi + 1, gw, w));
                let (mut s1, mut s2) = (0f32, 0f32);
                for y in py0..py1 {
                    let row = y * w as usize;
                    for x in px0..px1 {
                        s1 += lm[row + x];
                        s2 += m[row + x];
                    }
                }
                let n = ((px1 - px0) * (py1 - py0)).max(1) as f32;
                *oa = s1 / n;
                *om = s2 / n;
            }
        });
        Grid {
            gw,
            gh,
            sx: gw as f32 / w as f32,
            sy: gh as f32 / h as f32,
            x0,
            y0,
            ww,
            wh,
            a: blur(&sa, ww, wh, sigma),
            m: blur(&sm, ww, wh, sigma),
        }
    }

    /// The normalised blur at output pixel centre (`x`, `y`): `blur(l·m) / blur(m)`, or `l` where the
    /// skin's weight there is next to nothing. Bilinear, edges clamped (as `grid.wgsl`).
    #[inline]
    fn at(&self, x: f32, y: f32, l: f32) -> f32 {
        let u = x * self.sx - 0.5;
        let v = y * self.sy - 0.5;
        let (i0, j0) = (u.floor(), v.floor());
        let (fu, fv) = (u - i0, v - j0);
        let ci = |i: f32| ((i as i64).clamp(0, self.gw as i64 - 1) as usize).saturating_sub(self.x0).min(self.ww - 1);
        let cj = |j: f32| ((j as i64).clamp(0, self.gh as i64 - 1) as usize).saturating_sub(self.y0).min(self.wh - 1);
        let (a, b) = (ci(i0), ci(i0 + 1.0));
        let (c, d) = (cj(j0), cj(j0 + 1.0));
        let s = |data: &[f32]| {
            let at = |i: usize, j: usize| data[j * self.ww + i];
            let top = at(a, c) + (at(b, c) - at(a, c)) * fu;
            let bot = at(a, d) + (at(b, d) - at(a, d)) * fu;
            top + (bot - top) * fv
        };
        let m = s(&self.m);
        if m > 1e-3 { s(&self.a) / m } else { l }
    }
}

/// The retouched luminance of a pixel of luminance `l`: the mid band `d` = `b_fine − b_coarse` taken
/// back by `amt` (0…1), creases by `fill`, ridges by `flatten`, large differences left by the coring.
/// Mirrored in `retouch.wgsl`.
#[inline]
pub fn retouched(l: f32, b_fine: f32, b_coarse: f32, amt: f32, p: &Process) -> f32 {
    let d = b_fine - b_coarse;
    let k = if d < 0.0 { p.retouch_fill } else { p.retouch_flatten };
    let core = 1.0 / (1.0 + (d / p.retouch_core).powi(2));
    (l - amt * k * core * d).max(0.0)
}

/// The edit's Face retouch on a developed picture, in place: nothing without its skin map placed
/// (`skin::resolve`) or in a process without it.
pub fn apply(img: &mut RgbImage, e: &Edit, p: &Process) {
    let (a, ae) = ((e.retouch / 100.0).clamp(0.0, 1.0), (e.retouch_eyes / 100.0).clamp(0.0, 1.0));
    let Some(sk) = e.skin.as_deref() else { return };
    apply_placed(img, a, ae, sk, p);
}

fn apply_placed(img: &mut RgbImage, a: f32, ae: f32, sk: &Placed, p: &Process) {
    let (w, h) = img.dimensions();
    if p.retouch_coarse <= 0.0 || (a <= 0.0 && ae <= 0.0) || w == 0 || h == 0 {
        return;
    }
    let (wu, hu) = (w as usize, h as usize);
    let (fw, fh) = (w as f32, h as f32);
    // Per pixel: the map (skin, under-eyes), the skin test, luminance; and the skin's box.
    let px = |x: usize, y: usize| {
        let i = (y * wu + x) * 3;
        let r = img.as_raw();
        [r[i] as f32 / 255.0, r[i + 1] as f32 / 255.0, r[i + 2] as f32 / 255.0]
    };
    // Per row: the mask, the under-eye weight, luminance, and the columns the skin spans.
    type Row = (Vec<f32>, Vec<f32>, Vec<f32>, Option<[usize; 2]>);
    let rows: Vec<Row> = (0..hu)
        .into_par_iter()
        .map(|y| {
            let (mut m, mut lm, mut eye) = (vec![0f32; wu], vec![0f32; wu], vec![0f32; wu]);
            let mut span: Option<[usize; 2]> = None;
            for x in 0..wu {
                let (s, ue) = sk.at(x as f32 + 0.5, y as f32 + 0.5, fw, fh);
                if s <= 0.0 {
                    continue;
                }
                let c = px(x, y);
                let wgt = s * skin_test(c);
                if wgt <= 0.0 {
                    continue;
                }
                let l = LUM[0] * c[0] + LUM[1] * c[1] + LUM[2] * c[2];
                m[x] = wgt;
                lm[x] = l * wgt;
                eye[x] = ue;
                span = Some(span.map_or([x, x + 1], |s| [s[0], x + 1]));
            }
            (m, lm, eye, span)
        })
        .collect();
    let mut bbox = [usize::MAX, usize::MAX, 0, 0];
    for (y, r) in rows.iter().enumerate() {
        if let Some([x0, x1]) = r.3 {
            bbox = [bbox[0].min(x0), bbox[1].min(y), bbox[2].max(x1), bbox[3].max(y + 1)];
        }
    }
    if bbox[2] == 0 {
        return;
    }
    let mut m = Vec::with_capacity(wu * hu);
    let mut lm = Vec::with_capacity(wu * hu);
    let mut eyes = Vec::with_capacity(wu * hu);
    for r in rows {
        m.extend(r.0);
        lm.extend(r.1);
        eyes.extend(r.2);
    }
    let (rf, rc) = radii(p, sk.face);
    let (df, sf) = grid_for(w, h, rf, p.retouch_cells);
    let (dc, sc) = grid_for(w, h, rc, p.retouch_cells);
    let (fine, coarse) = rayon::join(|| Grid::new(&lm, &m, w, h, df, sf, bbox), || Grid::new(&lm, &m, w, h, dc, sc, bbox));
    let row_len = wu * 3;
    img.par_chunks_mut(row_len).enumerate().skip(bbox[1]).take(bbox[3] - bbox[1]).for_each(|(y, row)| {
        for x in bbox[0]..bbox[2] {
            let k = y * wu + x;
            let wgt = m[k];
            if wgt <= 0.0 {
                continue;
            }
            let c = [row[x * 3] as f32 / 255.0, row[x * 3 + 1] as f32 / 255.0, row[x * 3 + 2] as f32 / 255.0];
            let l = LUM[0] * c[0] + LUM[1] * c[1] + LUM[2] * c[2];
            if l <= 1e-4 {
                continue;
            }
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let amt = (a + ae * eyes[k]).min(1.0) * wgt;
            let l2 = retouched(l, fine.at(fx, fy, l), coarse.at(fx, fy, l), amt, p);
            let mut f = l2 / l;
            let mx = c[0].max(c[1]).max(c[2]);
            if f > 1.0 && mx > 0.0 {
                f = f.min((1.0 / mx).max(1.0));
            }
            for i in 0..3 {
                row[x * 3 + i] = (c[i] * f * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::matte::OutputMap;
    use crate::develop::skin::SkinMap;
    use crate::develop::{Geometry, RETOUCH_PROCESS, process, tone};
    use std::sync::Arc;

    const W: u32 = 600;
    const H: u32 = 400;

    /// A skin map over the whole frame's middle: a feathered disc (the "face") at (300, 200), radius
    /// 150 px, the under-eye zone its upper half; the face 300 px wide (half the long edge).
    fn map() -> Arc<SkinMap> {
        let (w, h) = (300u32, 200u32);
        let mut skin = vec![0u8; (w * h) as usize];
        let mut eyes = vec![0u8; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let r = ((x as f32 + 0.5 - 150.0).hypot(y as f32 + 0.5 - 100.0)) / 75.0;
                let i = (y * w + x) as usize;
                skin[i] = ((1.0 - smoothstep(0.85, 1.0, r)) * 255.0).round() as u8;
                eyes[i] = if y < 100 { skin[i] } else { 0 };
            }
        }
        Arc::new(SkinMap { w, h, skin, eyes, face: 0.5 })
    }

    fn placed() -> Arc<Placed> {
        let m = map();
        Arc::new(Placed { at: OutputMap::new(0, &Geometry::default(), 1.5), face: m.face, map: m })
    }

    /// Skin (200, 150, 120) with "wrinkles" (a sine of 12 px period across y, ±10 codes: mid band) and
    /// "pores" (a fixed ±6-code pattern alternating every pixel: the high band), outside a grey wall.
    fn face_img() -> RgbImage {
        RgbImage::from_fn(W, H, |x, y| {
            let inside = (x as f32 + 0.5 - 300.0).hypot(y as f32 + 0.5 - 200.0) < 160.0;
            if !inside {
                return image::Rgb([90, 90, 92]);
            }
            let wr = 10.0 * (y as f32 * std::f32::consts::TAU / 12.0).sin();
            let pore = if (x + y) % 2 == 0 { 6.0 } else { -6.0 };
            let v = |b: f32| (b + wr + pore).round().clamp(0.0, 255.0) as u8;
            image::Rgb([v(200.0), v(150.0), v(120.0)])
        })
    }

    fn luma(img: &RgbImage, x: u32, y: u32) -> f32 {
        let p = img.get_pixel(x, y);
        LUM[0] * p[0] as f32 + LUM[1] * p[1] as f32 + LUM[2] * p[2] as f32
    }

    /// The wrinkle band's and the pores' amplitude over a patch near the face's centre: the sine's
    /// projection (rows averaged over a 2-px period kills the pores), and the pixel-to-neighbour
    /// alternation.
    fn bands(img: &RgbImage) -> (f32, f32) {
        // Six whole periods (72 rows), the mean taken out, so the projection sees the sine alone.
        let rows = 156..228u32;
        let mean = rows.clone().flat_map(|y| (260..340u32).map(move |x| (x, y))).map(|(x, y)| luma(img, x, y)).sum::<f32>() / (72.0 * 80.0);
        let (mut sin, mut cos, mut pore, mut n) = (0f32, 0f32, 0f32, 0f32);
        for y in rows {
            for x in (260..340u32).step_by(2) {
                let l = (luma(img, x, y) + luma(img, x + 1, y)) / 2.0 - mean;
                let t = y as f32 * std::f32::consts::TAU / 12.0;
                sin += l * t.sin();
                cos += l * t.cos();
                pore += (luma(img, x, y) - luma(img, x + 1, y)).abs() / 2.0;
                n += 1.0;
            }
        }
        (2.0 * (sin * sin + cos * cos).sqrt() / n, pore / n)
    }

    fn retouch(src: &RgbImage, a: f32, eyes: f32) -> RgbImage {
        let mut out = src.clone();
        tone(&mut out, &Edit { retouch: a, retouch_eyes: eyes, skin: Some(placed()), ..Default::default() });
        out
    }

    /// The wrinkle band is mostly gone at 100, the pores kept, and nothing outside the skin moves.
    #[test]
    fn wrinkles_go_pores_stay_outside_untouched() {
        let src = face_img();
        let (w0, p0) = bands(&src);
        assert!(w0 > 8.0 && p0 > 5.0, "the test picture: wrinkles {w0}, pores {p0}");
        let out = retouch(&src, 100.0, 0.0);
        let (w1, p1) = bands(&out);
        assert!(w1 < w0 * 0.4, "wrinkles reduced ≥ 60%: {w0} → {w1}");
        assert!(p1 > p0 * 0.85, "pores kept ≥ 85%: {p0} → {p1}");
        let half = bands(&retouch(&src, 50.0, 0.0)).0;
        assert!(half < w0 * 0.8 && half > w1, "50 is between: {w0} → {half} → {w1}");
        // Outside the map (the wall, and the skin past the map's disc), every pixel as it was.
        for (x, y) in [(10, 10), (590, 390), (300, 5), (300, 395), (120, 200)] {
            assert_eq!(out.get_pixel(x, y), src.get_pixel(x, y), "{x},{y}");
        }
        // The face's tone (its low band) is kept: the patch's mean luminance within a code.
        let mean =
            |i: &RgbImage| (160..240).flat_map(|y| (260..340).map(move |x| (x, y))).map(|(x, y)| luma(i, x, y)).sum::<f32>() / 6400.0;
        assert!((mean(&out) - mean(&src)).abs() < 1.5, "tone kept: {} → {}", mean(&src), mean(&out));
    }

    /// Creases (dark lines) are lifted more than ridges are pulled down.
    #[test]
    fn creases_are_filled_more_than_ridges_flattened() {
        let src = face_img();
        let out = retouch(&src, 100.0, 0.0);
        // Rows at the sine's trough (y ≡ 9 mod 12) and crest (y ≡ 3).
        let row = |img: &RgbImage, y: u32| (270..330).map(|x| luma(img, x, y)).sum::<f32>() / 60.0;
        let (lift, drop) = (row(&out, 201) - row(&src, 201), row(&src, 195) - row(&out, 195));
        assert!(lift > 0.0 && drop > 0.0 && lift > drop * 1.2, "lift {lift} vs drop {drop}");
    }

    /// Under-eyes adds to Amount in its zone only (the upper half here).
    #[test]
    fn under_eyes_acts_in_its_zone() {
        let src = face_img();
        let out = retouch(&src, 0.0, 100.0);
        let amp = |img: &RgbImage, y0: u32| {
            let r: Vec<f32> = (y0..y0 + 24).map(|y| (280..320).map(|x| luma(img, x, y)).sum::<f32>() / 40.0).collect();
            r.iter().copied().fold(f32::MIN, f32::max) - r.iter().copied().fold(f32::MAX, f32::min)
        };
        assert!(amp(&out, 150) < amp(&src, 150) * 0.5, "under the eyes: {} → {}", amp(&src, 150), amp(&out, 150));
        assert!((amp(&out, 230) - amp(&src, 230)).abs() < 1.5, "below them, untouched");
    }

    /// A strong edge inside the skin (a cheekbone's shadow) keeps its contrast: the coring.
    #[test]
    fn strong_edges_are_kept() {
        let src = RgbImage::from_fn(W, H, |x, _| if x < 300 { image::Rgb([220, 170, 140]) } else { image::Rgb([140, 95, 70]) });
        let out = retouch(&src, 100.0, 0.0);
        let step = |i: &RgbImage| luma(i, 290, 200) - luma(i, 310, 200);
        assert!(step(&out) > step(&src) * 0.85, "edge {} → {}", step(&src), step(&out));
    }

    /// Hair and sunglasses on the face (not skin-coloured) are left alone and don't pull the skin's blur.
    #[test]
    fn non_skin_on_the_face_is_left_alone() {
        let mut src = face_img();
        for y in 180..200 {
            for x in 250..350 {
                src.put_pixel(x, y, image::Rgb([20, 20, 22])); // sunglasses
            }
        }
        let out = retouch(&src, 100.0, 0.0);
        for (x, y) in [(260, 185), (300, 190), (340, 199)] {
            assert_eq!(out.get_pixel(x, y), src.get_pixel(x, y), "the glasses at {x},{y}");
        }
        // Just below them the skin isn't darkened by their blur (no halo): within the wrinkle's range.
        let (a, b) = (luma(&src, 300, 203), luma(&out, 300, 203));
        assert!(b > a - 4.0, "no dark halo below the glasses: {a} → {b}");
    }

    /// 0 is the identity; a process before 6 has no retouch; taking it up moves an edit to process 6;
    /// it isn't saved when unset and says its words in the history.
    #[test]
    fn retouch_is_process_six() {
        let src = face_img();
        assert_eq!(retouch(&src, 0.0, 0.0), src);
        let mut b = src.clone();
        crate::develop::tone_with(&mut b, &Edit { retouch: 100.0, process: 5, skin: Some(placed()), ..Default::default() }, process(5));
        assert_eq!(b, src, "process 5 has no retouch");
        assert_eq!(Edit { retouch: 30.0, process: 1, ..Default::default() }.sanitize().process, RETOUCH_PROCESS);
        assert_eq!(Edit { retouch_eyes: 30.0, process: 2, ..Default::default() }.sanitize().process, RETOUCH_PROCESS);
        assert!(!serde_json::to_string(&Edit::default()).unwrap().contains("retouch"));
        let e = Edit { retouch: 40.0, ..Default::default() };
        assert!(serde_json::to_string(&e).unwrap().contains("\"retouch\":40"));
        assert!(
            !serde_json::to_string(&Edit { skin: Some(placed()), ..e.clone() }).unwrap().contains("skin"),
            "the placed map is never saved"
        );
        assert_eq!(crate::develop::history::describe(&Edit::default(), &e), "Wrinkles +40");
        // Without its map (no face engine, no face) it does nothing.
        let mut c = src.clone();
        tone(&mut c, &e);
        assert_eq!(c, src);
    }

    /// Radii follow the face: the same face twice the size in a picture twice the size, scaled
    /// back, matches the small render.
    #[test]
    fn retouch_is_size_free() {
        let src = face_img();
        let big = image::imageops::resize(&src, 1200, 800, image::imageops::FilterType::Triangle);
        let small = image::imageops::resize(&big, 600, 400, image::imageops::FilterType::Triangle);
        let diff = |a: f32| {
            let x = image::imageops::resize(&retouch(&big, a, 0.0), 600, 400, image::imageops::FilterType::Triangle);
            let y = retouch(&small, a, 0.0);
            x.pixels().zip(y.pixels()).map(|(p, q)| (0..3).map(|k| (p[k] as f64 - q[k] as f64).abs()).sum::<f64>()).sum::<f64>()
                / (600.0 * 400.0 * 3.0)
        };
        let (plain, on) = (diff(0.0), diff(100.0));
        assert!(on < plain + 0.6, "size-free: {plain} without, {on} with");
    }

    #[test]
    fn skin_test_tells_skin_from_what_lies_on_it() {
        let t = |r: u8, g: u8, b: u8| skin_test([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]);
        for (r, g, b) in [(200, 150, 120), (235, 190, 165), (120, 80, 60), (250, 215, 190), (170, 110, 80)] {
            assert!(t(r, g, b) > 0.5, "skin {r},{g},{b}: {}", t(r, g, b));
        }
        for (r, g, b) in [(20, 20, 22), (90, 90, 92), (40, 70, 160), (60, 140, 60), (12, 8, 6), (245, 245, 245)] {
            assert!(t(r, g, b) < 0.1, "not skin {r},{g},{b}: {}", t(r, g, b));
        }
    }
}
