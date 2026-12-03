//! Process 3's presence tools (stream POP): Pop and Sheen, local contrast on luminance through the
//! subject mask, like Lightroom's Clarity and Texture through a mask. Mirrored in
//! `src/develop/gpu` (the Edit view's shaders) (its luminance-grid, blur and main passes).
//!
//! Both act in display space after contrast, on the luminance `y` (Rec. 709 weights, 0…1) against a
//! blurred copy of it, the local mean `b`:
//!
//! - the luminance is averaged on a grid whose long edge is `grid` cells (fewer when the output is
//!   smaller), so the result doesn't depend on the output's size (the preview and the export match);
//!   cell `i` holds the output pixels `x` with `x·gw / w = i` (integers);
//! - the grid is blurred by a Gaussian of sigma `radius × grid long edge` cells, separably, edges
//!   clamped, then sampled bilinearly at each pixel centre;
//! - the difference `d = y − b` is halo-limited, `d / (1 + |d| / halo)`;
//! - Pop adds `pop × gain × 4y(1 − y) × limited d` (mid-tones most, so neither the black background's
//!   noise nor the highlights are crunched);
//! - Sheen is for long hair only (the owner: no face, skin or wisp changes): its weight `hair` is 0 on
//!   the faces (`Mask::faces`, feathered), on skin (the orange band Skin luminance uses, at any
//!   luminance: so warm brown hair, which shares skin's hue, gets less of it than black hair) and on
//!   saturated colour. Strands (luminance
//!   0.02…0.25, above their fine local mean) are lifted by up to `sheen_lift` EV, then
//!   `sheen × gain × dark × up × limited d` adds fine local contrast, `dark` high where the local mean
//!   is dark, `up` where the pixel is above it;
//! - inside the subject mask in full (`1 − Mask::weight`), the whole frame without a mask;
//! - the pixel's RGB is scaled by one factor, new `y` / old `y` (held so no channel passes 1): hue and
//!   the ratios between channels never change, so skin stays as shot.

use super::grade::Mask;
use super::{Edit, Process};
use rayon::prelude::*;

const LUM: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// The grid's size for a `w`×`h` output and a long edge of `grid` cells (at most the output's).
pub fn grid_dims(w: u32, h: u32, grid: u32) -> (u32, u32) {
    let l = w.max(h).max(1) as u64;
    let g = (grid as u64).min(l).max(1);
    let d = |v: u32| ((v as u64 * g).div_ceil(l)).max(1) as u32;
    (d(w), d(h))
}

/// One blurred-luminance level, ready to sample at an output pixel.
pub struct Level {
    gw: usize,
    gh: usize,
    sx: f32,
    sy: f32,
    data: Vec<f32>,
}

impl Level {
    /// Bilinear at output pixel centre (`x`, `y`).
    #[inline]
    pub fn sample(&self, x: f32, y: f32) -> f32 {
        let u = x * self.sx - 0.5;
        let v = y * self.sy - 0.5;
        let (i0, j0) = (u.floor(), v.floor());
        let (fu, fv) = (u - i0, v - j0);
        let ci = |i: f32| (i as i64).clamp(0, self.gw as i64 - 1) as usize;
        let cj = |j: f32| (j as i64).clamp(0, self.gh as i64 - 1) as usize;
        let (a, b) = (ci(i0), ci(i0 + 1.0));
        let (c, d) = (cj(j0), cj(j0 + 1.0));
        let at = |i: usize, j: usize| self.data[j * self.gw + i];
        let top = at(a, c) + (at(b, c) - at(a, c)) * fu;
        let bot = at(a, d) + (at(b, d) - at(a, d)) * fu;
        top + (bot - top) * fv
    }
}

/// Gaussian blur of a `gw`×`gh` grid, sigma in cells, horizontal then vertical, edges clamped.
/// Mirrored by develop::gpu's blur pass; `mist` blurs its grids with it too.
pub(super) fn blur(data: &[f32], gw: usize, gh: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.0 {
        return data.to_vec();
    }
    let r = ((3.0 * sigma).ceil() as i64).clamp(1, 32);
    let w: Vec<f32> = (-r..=r).map(|k| (-((k * k) as f32) / (2.0 * sigma * sigma)).exp()).collect();
    let pass = |src: &[f32], horizontal: bool| -> Vec<f32> {
        let mut out = vec![0f32; gw * gh];
        out.par_chunks_mut(gw).enumerate().for_each(|(j, row)| {
            for (i, o) in row.iter_mut().enumerate() {
                let (mut sum, mut ws) = (0f32, 0f32);
                for k in -r..=r {
                    let wk = w[(k + r) as usize];
                    let v = if horizontal {
                        src[j * gw + (i as i64 + k).clamp(0, gw as i64 - 1) as usize]
                    } else {
                        src[(j as i64 + k).clamp(0, gh as i64 - 1) as usize * gw + i]
                    };
                    sum += wk * v;
                    ws += wk;
                }
                *o = sum / ws;
            }
        });
        out
    };
    let h = pass(data, true);
    pass(&h, false)
}

/// The luminance a pixel's presence works on (display space, after contrast), 0…1.
#[inline]
pub fn luma(c: [f32; 3]) -> f32 {
    (LUM[0] * c[0] + LUM[1] * c[1] + LUM[2] * c[2]).clamp(0.0, 1.0)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One edit's Pop and Sheen for a `w`×`h` output.
/// Sheen's backdrop: the luminance of the wider surroundings (the Pop level, 1.5% of the long edge)
/// below which hair counts as against a dark background, fading out by the second value.
pub const BACKDROP: (f32, f32) = (0.05, 0.12);

pub struct Presence {
    pop: f32,
    sheen: f32,
    pop_gain: f32,
    sheen_gain: f32,
    sheen_lift: f32,
    halo: f32,
    mask: Option<Mask>,
    w: f32,
    h: f32,
    pop_level: Option<Level>,
    sheen_level: Option<Level>,
}

impl Presence {
    /// None when the process has no presence tools or the edit uses neither. `luma_at(x, y)` is the
    /// output pixel's [`luma`] before presence (called once per pixel, rows in parallel).
    pub fn new(e: &Edit, p: &Process, w: u32, h: u32, luma_at: impl Fn(u32, u32) -> f32 + Sync) -> Option<Presence> {
        let pop = if p.pop_radius > 0.0 { e.pop / 100.0 } else { 0.0 };
        let sheen = if p.sheen_radius > 0.0 { e.sheen / 100.0 } else { 0.0 };
        if pop == 0.0 && sheen == 0.0 || w == 0 || h == 0 {
            return None;
        }
        let levels: Vec<(u32, f32)> = [(pop, p.pop_grid, p.pop_radius), (sheen, p.sheen_grid, p.sheen_radius)]
            .iter()
            .enumerate()
            // The Pop level doubles as Sheen's backdrop (the wider surroundings), so it's built for either.
            .map(|(k, &(a, g, r))| (if a != 0.0 || (k == 0 && sheen != 0.0) { g } else { 0 }, r))
            .collect();
        let dims: Vec<(usize, usize)> = levels
            .iter()
            .map(|&(g, _)| {
                if g > 0 {
                    let (a, b) = grid_dims(w, h, g);
                    (a as usize, b as usize)
                } else {
                    (0, 0)
                }
            })
            .collect();
        // Per output row: its luminance summed into each level's cells (rows in order: deterministic).
        let rows: Vec<[Vec<f32>; 2]> = (0..h)
            .into_par_iter()
            .map(|y| {
                let mut sums = [vec![0f32; dims[0].0], vec![0f32; dims[1].0]];
                for x in 0..w {
                    let l = luma_at(x, y);
                    for (k, &(gw, _)) in dims.iter().enumerate() {
                        if gw > 0 {
                            sums[k][(x as u64 * gw as u64 / w as u64) as usize] += l;
                        }
                    }
                }
                sums
            })
            .collect();
        let mut built: [Option<Level>; 2] = [None, None];
        for (k, &(gw, gh)) in dims.iter().enumerate() {
            if gw == 0 {
                continue;
            }
            let cell = |i: usize, n: usize, len: u32| {
                let a = (i as u64 * len as u64).div_ceil(n as u64) as u32;
                let b = ((i as u64 + 1) * len as u64).div_ceil(n as u64) as u32;
                (a, b)
            };
            let mut grid = vec![0f32; gw * gh];
            grid.par_chunks_mut(gw).enumerate().for_each(|(j, out)| {
                let (y0, y1) = cell(j, gh, h);
                for (i, o) in out.iter_mut().enumerate() {
                    let (x0, x1) = cell(i, gw, w);
                    let mut s = 0f32;
                    for row in &rows[y0 as usize..y1 as usize] {
                        s += row[k][i];
                    }
                    let n = ((x1 - x0) * (y1 - y0)).max(1) as f32;
                    *o = s / n;
                }
            });
            let sigma = levels[k].1 * gw.max(gh) as f32;
            built[k] = Some(Level { gw, gh, sx: gw as f32 / w as f32, sy: gh as f32 / h as f32, data: blur(&grid, gw, gh, sigma) });
        }
        let [pop_level, sheen_level] = built;
        Some(Presence {
            pop,
            sheen,
            pop_gain: p.pop_gain,
            sheen_gain: p.sheen_gain,
            sheen_lift: p.sheen_lift,
            halo: p.halo,
            mask: e.mask.as_ref().and_then(|m| m.sanitize_keep(true)),
            w: w as f32,
            h: h as f32,
            pop_level,
            sheen_level,
        })
    }

    /// How much Pop reaches a pixel: never faces or skin (a bald head is skin), so faces keep their
    /// texture as shot (the owner: "no facial changes"); bodies, clothes and hair get the crispness.
    #[inline]
    fn not_face(&self, c: [f32; 3], x: f32, y: f32) -> f32 {
        let face = self.mask.as_ref().map_or(1.0, |m| m.face_weight(x, y, self.w, self.h));
        if face <= 0.0 {
            return 0.0;
        }
        let (skin, _) = super::grade::skin_weight(c.map(|v| v.clamp(0.0, 1.0)));
        face * (1.0 - smoothstep(0.05, 0.3, skin))
    }

    /// How much a pixel is long hair for Sheen: 0 on faces, skin and saturated colour.
    #[inline]
    fn hair(&self, c: [f32; 3], x: f32, y: f32) -> f32 {
        let face = self.mask.as_ref().map_or(1.0, |m| m.face_weight(x, y, self.w, self.h));
        if face <= 0.0 {
            return 0.0;
        }
        let (skin, s) = super::grade::skin_weight(c.map(|v| v.clamp(0.0, 1.0)));
        face * (1.0 - smoothstep(0.05, 0.3, skin)) * (1.0 - smoothstep(0.5, 0.8, s))
    }

    /// Display space (after contrast), at output pixel centre (`x`, `y`): every channel scaled by one
    /// factor, so the hue and the channels' ratios are kept.
    #[inline]
    pub fn apply(&self, c: [f32; 3], x: f32, y: f32) -> [f32; 3] {
        let inside = self.mask.as_ref().map_or(1.0, |m| 1.0 - m.weight(x, y, self.w, self.h));
        if inside <= 0.0 {
            return c;
        }
        let l = luma(c);
        if l <= 1e-4 {
            return c;
        }
        let limit = |d: f32| d / (1.0 + d.abs() / self.halo);
        let mut l2 = l;
        if let Some(pl) = &self.pop_level {
            let d = l - pl.sample(x, y);
            let hold = self.mask.as_ref().map_or(1.0, |m| m.pop_hold(x, y, self.w, self.h));
            l2 += self.pop * self.pop_gain * inside * hold * self.not_face(c, x, y) * 4.0 * l * (1.0 - l) * limit(d);
        }
        if let Some(sl) = &self.sheen_level {
            let hair = self.hair(c, x, y);
            if hair > 0.0 {
                let b = sl.sample(x, y);
                let d = l - b;
                let up = smoothstep(0.0, 0.02, d);
                let band = smoothstep(0.01, 0.04, l) * (1.0 - smoothstep(0.18, 0.3, l));
                // Only hair against a dark backdrop (the owner: "should only be on black / dark
                // backgrounds"): curls over skin or clothes left light trails, the fine contrast
                // brightening the skin beside every dark strand.
                let backdrop = self.pop_level.as_ref().map_or(1.0, |pl| 1.0 - smoothstep(BACKDROP.0, BACKDROP.1, pl.sample(x, y)));
                let w = self.sheen * inside * hair * up * backdrop;
                let dark = 1.0 - smoothstep(0.1, 0.5, b);
                l2 = l2 * (self.sheen_lift * w * band).exp2() + self.sheen_gain * w * dark * limit(d);
            }
        }
        let mut k = l2.clamp(0.0, 1.0) / l;
        let mx = c[0].max(c[1]).max(c[2]);
        if k > 1.0 && mx > 0.0 {
            k = k.min((1.0 / mx).max(1.0));
        }
        c.map(|v| v * k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::grade::{Ellipse, Mask};
    use crate::develop::{Edit, PRESENCE_PROCESS, process, tone};
    use image::{Rgb, RgbImage};

    /// A dark club-like frame: a black room with a mid-grey textured "person" (stripes of clothing,
    /// arms) in the middle and the same texture in the far corner, outside the subject.
    fn club_frame() -> RgbImage {
        RgbImage::from_fn(400, 300, |x, y| {
            let tex = if (x / 6 + y / 9) % 2 == 0 { 30 } else { -30 };
            let person = ((x as f32 - 200.0) / 70.0).powi(2) + ((y as f32 - 150.0) / 110.0).powi(2) < 1.0;
            let corner = x < 60 && y < 60;
            let base: i32 = if person || corner { 110 } else { 14 };
            let v = |k: i32| (base + if person || corner { tex } else { 0 } + k).clamp(0, 255) as u8;
            // Clothing: a cool grey (not skin, which Pop and Sheen leave alone).
            Rgb([v(-8), v(0), v(14)])
        })
    }

    fn subject() -> Mask {
        Mask {
            ellipses: vec![Ellipse { cx: 0.5, cy: 0.5, rx: 0.2, ry: 0.3, feather: 0.4, angle: 0.0 }],
            ev: 0.0,
            faces: vec![],
            keepouts: vec![],
            ..Default::default()
        }
    }

    /// Local contrast: the standard deviation of luminance in a window.
    fn local_sd(img: &RgbImage, x0: u32, y0: u32, n: u32) -> f32 {
        let ls: Vec<f32> = (y0..y0 + n)
            .flat_map(|y| (x0..x0 + n).map(move |x| (x, y)))
            .map(|(x, y)| {
                let p = img.get_pixel(x, y).0;
                LUM[0] * p[0] as f32 + LUM[1] * p[1] as f32 + LUM[2] * p[2] as f32
            })
            .collect();
        let m = ls.iter().sum::<f32>() / ls.len() as f32;
        (ls.iter().map(|v| (v - m).powi(2)).sum::<f32>() / ls.len() as f32).sqrt()
    }

    fn render(e: &Edit) -> RgbImage {
        let mut img = club_frame();
        tone(&mut img, e);
        img
    }

    /// Pop raises local contrast inside the subject mask and leaves outside it alone; without a mask
    /// the whole frame pops. Crisp, not crunchy: the club setting (35) lifts the subject's local
    /// contrast by a fifth to a half, and nothing clips.
    #[test]
    fn pop_raises_local_contrast_inside_the_mask_only() {
        let flat = render(&Edit { mask: Some(subject()), ..Default::default() });
        let pop = Edit { pop: 35.0, mask: Some(subject()), process: 1, ..Default::default() }.sanitize();
        assert_eq!(pop.process, PRESENCE_PROCESS, "Pop moves the edit to process 3");
        assert!(pop.mask.is_some(), "a mask that darkens nothing is kept for Pop");
        let out = render(&pop);
        let (a, b) = (local_sd(&flat, 180, 130, 40), local_sd(&out, 180, 130, 40));
        assert!(b > a * 1.2 && b < a * 1.5, "inside: {a} → {b}");
        let (a, b) = (local_sd(&flat, 5, 5, 40), local_sd(&out, 5, 5, 40));
        assert_eq!(a, b, "outside the mask: untouched");
        assert!(out.pixels().all(|p| p.0.iter().all(|&v| v < 255)), "nothing clips");
        // No mask: the whole frame.
        let whole = render(&Edit { pop: 35.0, ..Default::default() });
        assert!(local_sd(&whole, 5, 5, 40) > local_sd(&flat, 5, 5, 40) * 1.2);
        // The flat black room isn't crunched (its noise floor stays where it was).
        assert_eq!(whole.get_pixel(300, 20), flat.get_pixel(300, 20));
        // A face kept out (Mask::faces) keeps its texture as shot: Pop never reaches faces.
        let (w, h) = (flat.width() as f32, flat.height() as f32);
        let l = w.max(h);
        let face = Ellipse { cx: 180.0 / w, cy: 130.0 / h, rx: 70.0 / l, ry: 70.0 / l, feather: 0.25, angle: 0.0 };
        let kept = Edit { pop: 35.0, mask: Some(Mask { faces: vec![face], ..subject() }), ..Default::default() };
        let (a, b) = (local_sd(&flat, 180, 130, 30), local_sd(&render(&kept), 180, 130, 30));
        assert!((b - a).abs() <= a * 0.01 + 0.01, "a kept-out face: {a} → {b}");
    }

    /// Luminance only: every pixel's channels keep their ratios (hue and chroma ratio), a skin patch
    /// within 1%.
    #[test]
    fn presence_keeps_hue_and_skin() {
        let skin = RgbImage::from_fn(200, 200, |x, y| {
            let k = if (x / 5 + y / 7) % 2 == 0 { 1.0 } else { 0.8 } * if x < 100 { 1.0 } else { 0.5 };
            Rgb([(200.0 * k) as u8, (150.0 * k) as u8, (120.0 * k) as u8])
        });
        // Sheen leaves skin alone altogether (long hair only).
        let mut sheened = skin.clone();
        tone(&mut sheened, &Edit { sheen: 100.0, ..Default::default() });
        assert_eq!(sheened, skin, "Sheen never touches skin");
        // Nor does Pop (faces and skin keep their texture as shot: the owner's "no facial changes").
        let mut popped = skin.clone();
        tone(&mut popped, &Edit { pop: 100.0, ..Default::default() });
        assert_eq!(popped, skin, "Pop never touches skin");
        // On clothing Pop changes luminance only: every pixel keeps its channels' ratios.
        let cloth = RgbImage::from_fn(200, 200, |x, y| {
            let k = if (x / 5 + y / 7) % 2 == 0 { 1.0 } else { 0.8 } * if x < 100 { 1.0 } else { 0.5 };
            Rgb([(110.0 * k) as u8, (130.0 * k) as u8, (170.0 * k) as u8])
        });
        for e in [Edit { pop: 100.0, ..Default::default() }] {
            let mut out = cloth.clone();
            tone(&mut out, &e);
            assert_ne!(out, cloth, "{e:?} changes something");
            for (p, q) in cloth.pixels().zip(out.pixels()) {
                let (p, q) = (p.0.map(|v| v as f32), q.0.map(|v| v as f32));
                let ratio = |c: [f32; 3]| ((c[2] - c[0]) / c[2], c[1] / c[2]);
                let (a, b) = (ratio(p), ratio(q));
                assert!((a.0 - b.0).abs() < 0.01 + 1.5 / q[2] && (a.1 - b.1).abs() < 0.01 + 1.5 / q[2], "{p:?} → {q:?}");
            }
        }
        // A flat mid-tone skin patch: nothing to pop, unchanged within 1%.
        let flat = RgbImage::from_pixel(120, 120, Rgb([196, 150, 124]));
        let mut out = flat.clone();
        tone(&mut out, &Edit { pop: 100.0, sheen: 100.0, ..Default::default() });
        for p in out.pixels() {
            for k in 0..3 {
                assert!((p[k] as f32 - flat.get_pixel(0, 0)[k] as f32).abs() <= flat.get_pixel(0, 0)[k] as f32 * 0.01, "{p:?}");
            }
        }
    }

    /// The 97th percentile of the green channel over the pixels `pick` chooses.
    fn p97(img: &RgbImage, pick: impl Fn(u32, u32) -> bool) -> f32 {
        let mut v: Vec<u8> = img.enumerate_pixels().filter(|(x, y, _)| pick(*x, *y)).map(|(_, _, p)| p[1]).collect();
        v.sort_unstable();
        v[(v.len() - 1) * 97 / 100] as f32
    }

    /// A portrait: a skin-coloured face (with its face box) above a long mass of dark hair (base about
    /// 0.05, thin strands about 0.12, display), in a black room, all inside the subject mask.
    fn portrait() -> (RgbImage, Mask) {
        let strand = |x: u32, y: u32| (x + y / 3).is_multiple_of(9);
        let face = |x: u32, y: u32| ((x as f32 - 200.0) / 40.0).powi(2) + ((y as f32 - 80.0) / 50.0).powi(2) < 1.0;
        let hair = |x: u32, y: u32| (120..280).contains(&x) && (60..290).contains(&y);
        let img = RgbImage::from_fn(400, 300, |x, y| {
            if face(x, y) {
                if (x + y) % 7 == 0 { Rgb([210, 160, 130]) } else { Rgb([196, 150, 124]) }
            } else if hair(x, y) {
                if strand(x, y) { Rgb([33, 32, 31]) } else { Rgb([14, 13, 13]) }
            } else {
                Rgb([3, 3, 3])
            }
        });
        let m = Mask {
            ellipses: vec![Ellipse { cx: 0.5, cy: 0.55, rx: 0.3, ry: 0.42, feather: 0.3, angle: 0.0 }],
            ev: 0.0,
            // The face box (80×100 px) grown and feathered as `suggest::club` does.
            faces: vec![Ellipse { cx: 0.5, cy: 80.0 / 300.0, rx: 40.0 / 400.0 * 1.67, ry: 50.0 / 400.0 * 1.67, feather: 0.25, angle: 0.0 }],
            keepouts: vec![],
            ..Default::default()
        };
        (img, m)
    }

    /// Hair lying over a lit body gets no Sheen (it left light trails on the skin beside each curl,
    /// DSC00975); the same strands against a black room still do.
    #[test]
    fn sheen_only_where_the_backdrop_is_dark() {
        let (w, h) = (400u32, 300u32);
        // Dark strands every 9 px with a faint highlight; left half over a dim purple-lit body
        // (no skin hue: the case the skin test missed), right half over black.
        let img = RgbImage::from_fn(w, h, |x, _| {
            let strand = x % 9;
            let lit = x < w / 2;
            match (lit, strand) {
                (_, 0) => Rgb([60, 55, 62]),
                (_, 1..=3) => Rgb([14, 12, 16]),
                (true, _) => Rgb([92, 70, 104]),
                (false, _) => Rgb([4, 4, 5]),
            }
        });
        let mut out = img.clone();
        tone(&mut out, &Edit { sheen: 100.0, ..Default::default() });
        let change = |x0: u32, x1: u32| {
            let mut m = 0i32;
            for y in 100..200 {
                for x in x0..x1 {
                    let (a, b) = (img.get_pixel(x, y), out.get_pixel(x, y));
                    m = m.max((0..3).map(|c| (b[c] as i32 - a[c] as i32).abs()).max().unwrap_or(0));
                }
            }
            m
        };
        assert!(change(40, 160) <= 2, "hair over a lit body changed by {}", change(40, 160));
        assert!(change(240, 360) >= 8, "hair against black should still gain sheen ({})", change(240, 360));
    }

    /// Sheen lifts the highlights on long hair (strands), leaves the hair between them, the face, the
    /// skin and the black room alone, and keeps the hue.
    #[test]
    fn sheen_lifts_long_hair_only() {
        let (src, mask) = portrait();
        let mut out = src.clone();
        tone(&mut out, &Edit { sheen: 60.0, mask: Some(mask.clone()), ..Default::default() });
        let strands = |x: u32, y: u32| (130..270).contains(&x) && (150..280).contains(&y) && (x + y / 3).is_multiple_of(9);
        let between = |x: u32, y: u32| (130..270).contains(&x) && (150..280).contains(&y) && (x + y / 3) % 9 >= 3 && (x + y / 3) % 9 <= 6;
        let (s0, s1) = (p97(&src, strands), p97(&out, strands));
        let (b0, b1) = (p97(&src, between), p97(&out, between));
        assert!(s1 >= s0 * 1.8, "strand p97 {s0} → {s1} (×{:.2})", s1 / s0);
        assert!(b1 < b0 * 1.2, "between the strands {b0} → {b1}");
        // The face and its skin: unchanged within 0.5%.
        for y in 40..120 {
            for x in 170..230 {
                let (p, q) = (src.get_pixel(x, y), out.get_pixel(x, y));
                if p[0] > 150 {
                    for k in 0..3 {
                        assert!((p[k] as f32 - q[k] as f32).abs() <= (p[k] as f32 * 0.005).max(0.5), "face at {x},{y}: {p:?} → {q:?}");
                    }
                }
            }
        }
        assert_eq!(out.get_pixel(20, 20), src.get_pixel(20, 20), "the black room stays black");
        // Hue kept on every lifted strand pixel.
        for (p, q) in src.pixels().zip(out.pixels()) {
            if q != p {
                let (p, q) = (p.0.map(|v| v as f32), q.0.map(|v| v as f32));
                assert!(((p[0] - p[2]) / p[1] - (q[0] - q[2]) / q[1]).abs() < 0.08 + 2.0 / q[1], "{p:?} → {q:?}");
            }
        }
        // The club look on it (Pop 35 and Sheen through the mask with the face kept out): skin hue kept.
        let mut club = src.clone();
        tone(&mut club, &Edit { pop: 35.0, sheen: 50.0, mask: Some(mask), ..Default::default() });
        for y in 50..110 {
            for x in 180..220 {
                let (p, q) = (src.get_pixel(x, y).0.map(|v| v as f32), club.get_pixel(x, y).0.map(|v| v as f32));
                assert!((p[1] / p[0] - q[1] / q[0]).abs() < 0.01 && (p[2] / p[0] - q[2] / q[0]).abs() < 0.01, "skin {p:?} → {q:?}");
            }
        }
    }

    /// Processes 1 and 2 render exactly as before (Pop and Sheen don't exist there), presence is
    /// deterministic, and the result doesn't depend on the output's size.
    #[test]
    fn presence_is_process_three_deterministic_and_size_free() {
        assert!(process(2).pop_radius == 0.0 && process(3).pop_radius > 0.0);
        let src = club_frame();
        let e = Edit { exposure: 0.4, contrast: 10.0, blacks: -20.0, ..Default::default() };
        let (mut a, mut b) = (src.clone(), src.clone());
        crate::develop::tone_with(&mut a, &e, process(2));
        crate::develop::tone_with(&mut b, &Edit { pop: 80.0, sheen: 80.0, ..e.clone() }, process(2));
        assert_eq!(a, b, "process 2's maths has no presence");
        let mut c = src.clone();
        crate::develop::tone_with(&mut c, &Edit { process: 3, ..e.clone() }, process(3));
        assert_eq!(a, c, "process 3 renders process 2's tools the same");
        let p = Edit { pop: 50.0, sheen: 30.0, mask: Some(subject()), ..e.clone() };
        let (mut x, mut y) = (src.clone(), src.clone());
        tone(&mut x, &p);
        tone(&mut y, &p);
        assert_eq!(x, y, "deterministic");
        // Twice the size: the same picture (the grid is a share of the long edge): resampled back, it
        // differs from the small render no more than without presence.
        let big = image::imageops::resize(&src, 800, 600, image::imageops::FilterType::Nearest);
        let diff = |e: &Edit| {
            let (mut z, mut w) = (big.clone(), src.clone());
            tone(&mut z, e);
            tone(&mut w, e);
            let z = image::imageops::resize(&z, 400, 300, image::imageops::FilterType::Triangle);
            z.pixels().zip(w.pixels()).map(|(p, q)| (0..3).map(|k| (p[k] as f64 - q[k] as f64).abs()).sum::<f64>()).sum::<f64>()
                / (400.0 * 300.0 * 3.0)
        };
        let (plain, popped) = (diff(&e), diff(&Edit { pop: 50.0, sheen: 30.0, mask: Some(subject()), ..e.clone() }));
        assert!(popped < plain + 0.35, "size-free: {plain} without, {popped} with");
        // History words; copying Light carries them.
        assert_eq!(crate::develop::history::describe(&Edit::default(), &Edit { pop: 35.0, ..Default::default() }), "Pop +35");
        let pasted = crate::develop::history::paste(&Edit::default(), &p, &[crate::develop::history::Tool::Light]);
        assert_eq!((pasted.pop, pasted.sheen, pasted.process), (50.0, 30.0, p.process));
        assert!(p.process >= PRESENCE_PROCESS);
        // Unset, they don't serialize.
        assert!(!serde_json::to_string(&e).unwrap().contains("pop"));
    }
}
