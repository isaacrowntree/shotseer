//! Process 3's presence tools (stream POP): Pop and Sheen, local contrast on luminance through the
//! subject mask, like Lightroom's Clarity and Texture through a mask. Mirrored in
//! `app/frontend/src/lib/gldevelop.ts` (its luminance-grid, blur and main passes).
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
//!   noise nor the highlights are crunched); Sheen adds `sheen × gain × dark × up × limited d`, `dark`
//!   high where the local mean is dark, `up` where the pixel is above it (glints on dark hair);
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
/// Mirrored by gldevelop.ts's blur pass.
fn blur(data: &[f32], gw: usize, gh: usize, sigma: f32) -> Vec<f32> {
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
pub struct Presence {
    pop: f32,
    sheen: f32,
    pop_gain: f32,
    sheen_gain: f32,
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
            .map(|&(a, g, r)| (if a != 0.0 { g } else { 0 }, r))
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
            halo: p.halo,
            mask: e.mask.as_ref().and_then(|m| m.sanitize_keep(true)),
            w: w as f32,
            h: h as f32,
            pop_level,
            sheen_level,
        })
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
            l2 += self.pop * self.pop_gain * inside * 4.0 * l * (1.0 - l) * limit(d);
        }
        if let Some(sl) = &self.sheen_level {
            let b = sl.sample(x, y);
            let d = l - b;
            let dark = 1.0 - smoothstep(0.1, 0.5, b);
            let up = smoothstep(0.0, 0.04, d);
            l2 += self.sheen * self.sheen_gain * inside * dark * up * limit(d);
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
            Rgb([v(18), v(0), v(-10)])
        })
    }

    fn subject() -> Mask {
        Mask { ellipses: vec![Ellipse { cx: 0.5, cy: 0.5, rx: 0.2, ry: 0.3, feather: 0.4 }], ev: 0.0 }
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
        let pop = Edit { pop: 35.0, mask: Some(subject()), ..Default::default() }.sanitize();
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
    }

    /// Luminance only: every pixel's channels keep their ratios (hue and chroma ratio), a skin patch
    /// within 1%.
    #[test]
    fn presence_keeps_hue_and_skin() {
        let skin = RgbImage::from_fn(200, 200, |x, y| {
            let k = if (x / 5 + y / 7) % 2 == 0 { 1.0 } else { 0.8 } * if x < 100 { 1.0 } else { 0.5 };
            Rgb([(200.0 * k) as u8, (150.0 * k) as u8, (120.0 * k) as u8])
        });
        for e in [Edit { pop: 100.0, ..Default::default() }, Edit { sheen: 100.0, ..Default::default() }] {
            let mut out = skin.clone();
            tone(&mut out, &e);
            assert_ne!(out, skin, "{e:?} changes something");
            for (p, q) in skin.pixels().zip(out.pixels()) {
                let (p, q) = (p.0.map(|v| v as f32), q.0.map(|v| v as f32));
                let ratio = |c: [f32; 3]| ((c[0] - c[2]) / c[0], c[1] / c[0]);
                let (a, b) = (ratio(p), ratio(q));
                assert!((a.0 - b.0).abs() < 0.01 + 1.5 / q[0] && (a.1 - b.1).abs() < 0.01 + 1.5 / q[0], "{p:?} → {q:?}");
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

    /// Sheen: thin bright strands on dark hair gain contrast against it; the black background and flat
    /// mid-tones barely move.
    #[test]
    fn sheen_brightens_glints_on_dark_hair() {
        let hair = RgbImage::from_fn(300, 200, |x, y| {
            let strand = (x + y / 3) % 11 == 0;
            if x < 150 { if strand { Rgb([90, 80, 70]) } else { Rgb([28, 24, 20]) } } else { Rgb([8, 8, 8]) }
        });
        let mut out = hair.clone();
        tone(&mut out, &Edit { sheen: 40.0, ..Default::default() });
        let (mut s0, mut s1, mut b0, mut b1, mut n, mut m) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
        for y in 20..180 {
            for x in 20..130 {
                let (p, q) = (hair.get_pixel(x, y)[1] as f32, out.get_pixel(x, y)[1] as f32);
                if (x + y / 3) % 11 == 0 {
                    (s0, s1, n) = (s0 + p, s1 + q, n + 1.0);
                } else if (x + y / 3) % 11 > 2 && (x + y / 3) % 11 < 9 {
                    (b0, b1, m) = (b0 + p, b1 + q, m + 1.0);
                }
            }
        }
        let (before, after) = (s0 / n - b0 / m, s1 / n - b1 / m);
        assert!(after > before * 1.15, "strand contrast {before} → {after}");
        assert!((b1 / m - b0 / m).abs() <= 1.0, "the hair between the strands stays: {} → {}", b0 / m, b1 / m);
        assert_eq!(out.get_pixel(250, 100), hair.get_pixel(250, 100), "flat black background untouched");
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
        assert_eq!((pasted.pop, pasted.sheen, pasted.process), (50.0, 30.0, PRESENCE_PROCESS));
        // Unset, they don't serialize.
        assert!(!serde_json::to_string(&e).unwrap().contains("pop"));
    }
}
