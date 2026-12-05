//! Sensor dust: specks found by stacking many photos from one camera body (ADR 0007).
//!
//! A speck sits on the sensor's filter stack and shades the same sensor pixels in every photo
//! until it moves, darkening what is behind it by a share (a multiplication of linear light).
//! So, per body (make, model, serial) and per day:
//!
//! 1. Each photo is decoded at half the size of its full embedded JPEG (DCT scaling; about
//!    3500 px for a 33 MP Sony), **in sensor orientation** (EXIF orientation not applied), so
//!    portrait and landscape shots vote on the same pixels.
//! 2. Linear luminance (sRGB decoded), in log: a speck is then a dip of `ln T` whatever the
//!    brightness. Only **smooth** pixels may vote: a pixel is smooth when few pixels in a
//!    33 px window around it have a fine-scale gradient above 2 % (sky, walls, water; a speck
//!    is too small a share of the window to hide itself), and it isn't clipped or near black.
//! 3. The residual is the log luminance minus a background fitted over smooth pixels only
//!    (normalised convolution, so a bright edge beside the sky can't fake a dark ring; near the
//!    frame's edge of order 1, a local plane, so a gradient meeting the edge leaves no band there).
//! 4. Residuals are averaged per pixel over the photos where that pixel was smooth (two stacks:
//!    narrow apertures, f/5 and up, at half size; wide ones at quarter size, where specks are
//!    big and faint). Dark blobs in the stack that stand out from its noise are candidates.
//! 5. Every candidate is measured again in each photo where its area is smooth: a profile fit
//!    over a quadratic background gives depth, radius, edge hardness and a signal-to-noise
//!    ratio. A candidate is dust when it is confirmed in at least 3 photos and in at least half
//!    of the photos that could show it; people, birds and waves move, dust doesn't.
//!
//! Results are cached per day in the library's `.shotseer/dust-v1/` (versioned, rebuilt freely).

pub mod aperture;
pub mod body;
pub mod decode;
pub mod fix;
pub mod hand;
mod line;
pub mod remove;
pub mod report;
pub mod synth;

pub use aperture::Aperture;
pub use remove::{Heal, Spot};

use crate::media::{Kind, classify, open_tiff, read_meta};
use image::RgbImage;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Bumped whenever detection changes: older caches are ignored and rebuilt (ADR 0001).
pub const VERSION: u32 = 4;

/// Radius of the closing that keeps deep specks from masking themselves (px of the half-size image).
const CLOSE_R: usize = 8;

// ---------- planes ----------

#[derive(Clone)]
struct Plane {
    w: usize,
    h: usize,
    d: Vec<f32>,
}

impl Plane {
    fn new(w: usize, h: usize) -> Plane {
        Plane { w, h, d: vec![0.0; w * h] }
    }
    fn at(&self, x: usize, y: usize) -> f32 {
        self.d[y * self.w + x]
    }
    /// Box mean of radius r along rows (window clipped at the edges).
    fn box_rows(&mut self, r: usize) {
        let w = self.w;
        self.d.par_chunks_mut(w).for_each(|row| {
            let src = row.to_vec();
            let mut acc: f32 = src[..(r + 1).min(w)].iter().sum();
            let mut n = (r + 1).min(w);
            for x in 0..w {
                row[x] = acc / n as f32;
                if x + r + 1 < w {
                    acc += src[x + r + 1];
                    n += 1;
                }
                if x >= r {
                    acc -= src[x - r];
                    n -= 1;
                }
            }
        });
    }
    /// Box mean of radius r down columns, out of place: bands of rows in parallel, each keeping
    /// a running sum per column (whole rows at a time, so it vectorises; no transposes).
    fn box_cols(&self, r: usize) -> Plane {
        let (w, h) = (self.w, self.h);
        let mut out = Plane::new(w, h);
        if w == 0 || h == 0 {
            return out;
        }
        let band = (h / (rayon::current_num_threads() * 2)).max(32);
        let src = &self.d;
        let row = |y: usize| &src[y * w..(y + 1) * w];
        out.d.par_chunks_mut(band * w).enumerate().for_each(|(bi, chunk)| {
            let y0 = bi * band;
            let (lo, hi) = (y0.saturating_sub(r), (y0 + r).min(h - 1));
            let mut acc = vec![0f32; w];
            for y in lo..=hi {
                acc.iter_mut().zip(row(y)).for_each(|(a, v)| *a += v);
            }
            let mut n = hi - lo + 1;
            for (k, o) in chunk.chunks_mut(w).enumerate() {
                let y = y0 + k;
                let inv = 1.0 / n as f32;
                o.iter_mut().zip(&acc).for_each(|(o, a)| *o = a * inv);
                if y + r + 1 < h {
                    acc.iter_mut().zip(row(y + r + 1)).for_each(|(a, v)| *a += v);
                    n += 1;
                }
                if y >= r {
                    acc.iter_mut().zip(row(y - r)).for_each(|(a, v)| *a -= v);
                    n -= 1;
                }
            }
        });
        out
    }
    /// Running max (`max`) or min over a window of radius r along rows and down columns (van
    /// Herk / Gil-Werman: three comparisons per pixel whatever r; windows clipped at the edges).
    fn morph(&self, r: usize, max: bool) -> Plane {
        let op = |a: f32, b: f32| if max { a.max(b) } else { a.min(b) };
        let (w, h) = (self.w, self.h);
        let k = 2 * r + 1;
        // Along rows.
        let mut rows = Plane::new(w, h);
        rows.d.par_chunks_mut(w.max(1)).zip(self.d.par_chunks(w.max(1))).for_each(|(o, s)| {
            let (mut g, mut hh) = (vec![0f32; w], vec![0f32; w]);
            for x in 0..w {
                g[x] = if x % k == 0 { s[x] } else { op(g[x - 1], s[x]) };
            }
            for x in (0..w).rev() {
                hh[x] = if x == w - 1 || (x + 1) % k == 0 { s[x] } else { op(hh[x + 1], s[x]) };
            }
            for (x, o) in o.iter_mut().enumerate() {
                let (a, b) = (x.saturating_sub(r), (x + r).min(w - 1));
                *o = op(hh[a], g[b]);
            }
        });
        // Down columns, whole rows at a time.
        let mut g = Plane::new(w, h);
        let mut hh = Plane::new(w, h);
        for y in 0..h {
            let (prev, cur) = g.d.split_at_mut(y * w);
            let cur = &mut cur[..w];
            let src = &rows.d[y * w..(y + 1) * w];
            if y % k == 0 {
                cur.copy_from_slice(src);
            } else {
                let p = &prev[(y - 1) * w..];
                cur.iter_mut().zip(src).zip(p).for_each(|((c, s), p)| *c = op(*p, *s));
            }
        }
        for y in (0..h).rev() {
            let (cur, next) = hh.d.split_at_mut((y + 1) * w);
            let cur = &mut cur[y * w..];
            let src = &rows.d[y * w..(y + 1) * w];
            if y == h - 1 || (y + 1) % k == 0 {
                cur.copy_from_slice(src);
            } else {
                cur.iter_mut().zip(src).zip(&next[..w]).for_each(|((c, s), n)| *c = op(*n, *s));
            }
        }
        let mut out = Plane::new(w, h);
        out.d.par_chunks_mut(w.max(1)).enumerate().for_each(|(y, o)| {
            let (a, b) = (y.saturating_sub(r), (y + r).min(h - 1));
            let (ha, gb) = (&hh.d[a * w..(a + 1) * w], &g.d[b * w..(b + 1) * w]);
            o.iter_mut().zip(ha).zip(gb).for_each(|((o, x), y)| *o = op(*x, *y));
        });
        out
    }
    fn box_blur(&self, r: usize) -> Plane {
        let mut a = self.clone();
        a.box_rows(r);
        a.box_cols(r)
    }
    /// Gaussian of sigma (three box passes).
    fn gauss(&self, sigma: f32) -> Plane {
        let r = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round().max(1.0) as usize;
        self.box_blur(r).box_blur(r).box_blur(r)
    }
}

/// `blur(v·m) / blur(m)`: a blur of `v` over the pixels where `m` is 1 only.
fn masked_gauss(v: &Plane, m: &[bool], sigma: f32) -> (Plane, Plane) {
    let mut vm = v.clone();
    let mut mm = Plane::new(v.w, v.h);
    for i in 0..v.d.len() {
        if m[i] {
            mm.d[i] = 1.0;
        } else {
            vm.d[i] = 0.0;
        }
    }
    let (vb, mb) = (vm.gauss(sigma), mm.gauss(sigma));
    let out = Plane { w: v.w, h: v.h, d: vb.d.iter().zip(&mb.d).map(|(a, b)| if *b > 1e-3 { a / b } else { 0.0 }).collect() };
    (out, mb)
}

/// The smooth-area background of `v` for a wide blur (`sigma` px), on `f`×`f` blocks and
/// interpolated back: the background is smooth at this scale, so this costs 1/f² of a full-size blur.
///
/// In the open it is [`masked_gauss`]: the mean of the smooth pixels under a Gaussian window. Where
/// the frame's edge cuts that window off, the mean of a brightness gradient sits at the window's
/// centroid, not at the pixel: a sky darkening towards an edge (or vignetting, which does so at the
/// same sensor pixels in every photo) left a dark band along the edges that the stack reported as a
/// row of specks, each then fitted in every photo. So there the mean hands over to a plane fitted
/// to the same weighted pixels (normalised convolution of order 1), which follows the gradient to
/// the edge. Only there: a fit does no better than the mean in the open, and around people and
/// buildings (holes in the smooth mask) it would extrapolate across them. (A quadric would also
/// follow the curve of strong vignetting into the corners, but its fits are noisy at the block
/// scale and raised the stack's noise along the edges of real photos.)
fn masked_gauss_coarse(v: &Plane, m: &[bool], sigma: f32, f: usize) -> Plane {
    let (w, h) = (v.w, v.h);
    let (cw, ch) = (w.div_ceil(f), h.div_ceil(f));
    // The mean: block sums of v and of the mask, blurred.
    let mut vm = Plane::new(cw, ch);
    let mut mm = Plane::new(cw, ch);
    vm.d.par_chunks_mut(cw).zip(mm.d.par_chunks_mut(cw)).enumerate().for_each(|(cy, (rv, rm))| {
        for y in cy * f..((cy + 1) * f).min(h) {
            for x in 0..w {
                let i = y * w + x;
                if m[i] {
                    rv[x / f] += v.d[i];
                    rm[x / f] += 1.0;
                }
            }
        }
    });
    let sc = sigma / f as f32;
    let (mut vb, mb) = (vm.gauss(sc), mm.gauss(sc));
    let floor = 1e-3 * (f * f) as f32;
    // Near the edge a plane's value at the block's centre replaces the mean (as the blurred sum it
    // stands for: value × weight). `Plane::gauss` is three boxes of radius r: the frame cuts its
    // window off up to 3r blocks in; the plane takes over fully a window radius nearer the edge.
    let r = (((4.0 * sc * sc + 1.0).sqrt() - 1.0) / 2.0).round().max(1.0) as usize;
    let sd = (3.0 * (((2 * r + 1) * (2 * r + 1) - 1) as f64 / 12.0)).sqrt();
    let reach = (3 * r) as f64 + 1.0;
    let owned = (reach - 0.5).ceil() as usize;
    // Each edge's strip of blocks, deep enough (3r more) that its blurred sums are exact over the
    // `owned` blocks it fits (the corners belong to the top and bottom strips).
    let depth = owned + 3 * r;
    let (dx, dy) = (depth.min(cw), depth.min(ch));
    let (top, bottom) = (owned.min(ch), ch.saturating_sub(owned).max(owned.min(ch)));
    let strips = [
        (0, cw, 0, dy, 0..top, 0..cw),
        (0, cw, ch - dy, ch, bottom..ch, 0..cw),
        (0, dx, 0, ch, top..bottom, 0..owned.min(cw)),
        (cw - dx, cw, 0, ch, top..bottom, cw.saturating_sub(owned).max(owned.min(cw))..cw),
    ];
    for (x0, x1, y0, y1, rows, cols) in strips {
        let planes = edge_planes(v, m, f, (x0, x1, y0, y1), r);
        for cy in rows {
            for cx in cols.clone() {
                let c = cy * cw + cx;
                let s0 = mb.d[c];
                let (bx, by) = (cx as f64 + 0.5, cy as f64 + 0.5);
                let edge = bx.min(cw as f64 - bx).min(by).min(ch as f64 - by);
                let t = ((reach - edge) / sd).clamp(0.0, 1.0);
                let Some(plane) = planes[(cy - y0) * (x1 - x0) + (cx - x0)] else { continue };
                if s0 > floor && t > 0.0 {
                    let mean = (vb.d[c] / s0) as f64;
                    vb.d[c] = ((t * plane + (1.0 - t) * mean) * s0 as f64) as f32;
                }
            }
        }
    }
    // Back to full size, bilinearly; past the outermost block centres (half a block at the
    // frame's edge) continued along the same line rather than held flat.
    let lerp_axis = |p: usize, n: usize| {
        let c = (p as f32 + 0.5) / f as f32 - 0.5;
        let i = (c.max(0.0) as usize).min(n.saturating_sub(2));
        (i, (i + 1).min(n - 1), if n > 1 { c - i as f32 } else { 0.0 })
    };
    let xs: Vec<(usize, usize, f32)> = (0..w).map(|x| lerp_axis(x, cw)).collect();
    let mut out = Plane::new(w, h);
    out.d.par_chunks_mut(w).enumerate().for_each(|(y, o)| {
        let (y0, y1, fy) = lerp_axis(y, ch);
        for (x, ov) in o.iter_mut().enumerate() {
            let (x0, x1, fx) = xs[x];
            let at = |p: &Plane, fx: f32, fy: f32| {
                let a = p.d[y0 * cw + x0] + (p.d[y0 * cw + x1] - p.d[y0 * cw + x0]) * fx;
                let b = p.d[y1 * cw + x0] + (p.d[y1 * cw + x1] - p.d[y1 * cw + x0]) * fx;
                a + (b - a) * fy
            };
            let mw = at(&mb, fx, fy);
            *ov = if mw > floor {
                at(&vb, fx, fy) / mw
            } else {
                // Continuing the weights outwards can take them to nothing: hold flat there.
                let (fx, fy) = (fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0));
                let mw = at(&mb, fx, fy);
                if mw > floor { at(&vb, fx, fy) / mw } else { 0.0 }
            };
        }
    });
    out
}

/// Per block of the blocks `x0..x1` × `y0..y1` (a strip along an edge): the value at its centre of
/// the plane fitted by weighted least squares to the smooth pixels under the same window as
/// [`masked_gauss_coarse`]'s mean (three clipped boxes of radius r). Exact where the strip holds
/// the whole window.
fn edge_planes(v: &Plane, m: &[bool], f: usize, (x0, x1, y0, y1): (usize, usize, usize, usize), r: usize) -> Vec<Option<f64>> {
    let (w, h) = (v.w, v.h);
    let (sw, sh) = (x1 - x0, y1 - y0);
    // Per block, over its smooth pixels: Σ1, Σx, Σy, Σx², Σxy, Σy², Σv, Σvx, Σvy, positions in
    // blocks from the strip's centre (f64: they are re-centred on each block below).
    let (ox, oy) = ((x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0);
    let mut sums = vec![[0f64; 9]; sw * sh];
    sums.par_chunks_mut(sw.max(1)).enumerate().for_each(|(ry, row)| {
        let cy = y0 + ry;
        for y in cy * f..((cy + 1) * f).min(h) {
            let py = (y as f64 + 0.5) / f as f64 - oy;
            for x in x0 * f..(x1 * f).min(w) {
                let i = y * w + x;
                if m[i] {
                    let (px, val) = ((x as f64 + 0.5) / f as f64 - ox, v.d[i] as f64);
                    let s = &mut row[x / f - x0];
                    for (k, t) in [1.0, px, py, px * px, px * py, py * py, val, val * px, val * py].into_iter().enumerate() {
                        s[k] += t;
                    }
                }
            }
        }
    });
    let blurred: Vec<Vec<f64>> = (0..9)
        .into_par_iter()
        .map(|k| {
            let mut p: Vec<f64> = sums.iter().map(|s| s[k]).collect();
            for _ in 0..3 {
                p = box_mean64(&p, sw, sh, r);
            }
            p
        })
        .collect();
    // A tiny ridge on the slopes keeps a support that is a thin strip from tilting wildly.
    let ridge = 1e-4 * 3.0 * (((2 * r + 1) * (2 * r + 1) - 1) as f64 / 12.0);
    (0..sw * sh)
        .into_par_iter()
        .map(|c| {
            let g = |k: usize| blurred[k][c];
            let s0 = g(0);
            if s0 <= 0.0 {
                return None;
            }
            // About the block's centre (bx, by): the plane a + b·(x − bx) + c·(y − by).
            let (bx, by) = ((x0 + c % sw) as f64 + 0.5 - ox, (y0 + c / sw) as f64 + 0.5 - oy);
            let (sx, sy) = (g(1) - bx * s0, g(2) - by * s0);
            let sxx = g(3) - 2.0 * bx * g(1) + bx * bx * s0 + ridge * s0;
            let sxy = g(4) - bx * g(2) - by * g(1) + bx * by * s0;
            let syy = g(5) - 2.0 * by * g(2) + by * by * s0 + ridge * s0;
            let (sv, svx, svy) = (g(6), g(7) - bx * g(6), g(8) - by * g(6));
            // a by Cramer's rule.
            let det3 = |m: [[f64; 3]; 3]| {
                m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
                    + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
            };
            let d = det3([[s0, sx, sy], [sx, sxx, sxy], [sy, sxy, syy]]);
            (d.abs() > 1e-12 * s0 * s0 * s0).then(|| det3([[sv, sx, sy], [svx, sxx, sxy], [svy, sxy, syy]]) / d)
        })
        .collect()
}

/// Box mean of radius r along rows, then down columns (windows clipped at the edges).
fn box_mean64(d: &[f64], w: usize, h: usize, r: usize) -> Vec<f64> {
    fn rows(d: &[f64], w: usize, r: usize) -> Vec<f64> {
        let mut out = vec![0f64; d.len()];
        out.par_chunks_mut(w).zip(d.par_chunks(w)).for_each(|(o, s)| {
            let mut acc: f64 = s[..(r + 1).min(w)].iter().sum();
            let mut n = (r + 1).min(w);
            for x in 0..w {
                o[x] = acc / n as f64;
                if x + r + 1 < w {
                    acc += s[x + r + 1];
                    n += 1;
                }
                if x >= r {
                    acc -= s[x - r];
                    n -= 1;
                }
            }
        });
        out
    }
    let t = |d: &[f64], w: usize, h: usize| -> Vec<f64> { (0..w * h).map(|i| d[(i % h) * w + i / h]).collect() };
    let a = rows(d, w, r);
    let b = rows(&t(&a, w, h), h, r);
    t(&b, h, w)
}

// ---------- one photo ----------

/// A photo ready for measuring: log linear luminance and where it is smooth, in sensor orientation.
pub struct Prep {
    w: usize,
    h: usize,
    logy: Plane,
    smooth: Vec<bool>,
}

fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// Measure an (unoriented) photo: log luminance and its smooth-area mask.
pub fn prep(img: &RgbImage) -> Prep {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let lut: Vec<f32> = (0..256).map(|v| srgb_to_lin(v as f32 / 255.0)).collect();
    let mut logy = Plane::new(w, h);
    let mut usable = vec![false; w * h];
    let px = img.as_raw().as_chunks::<3>().0;
    logy.d.par_chunks_mut(w.max(1)).zip(usable.par_chunks_mut(w.max(1))).zip(px.par_chunks(w.max(1))).for_each(|((l, u), row)| {
        for ((l, u), p) in l.iter_mut().zip(u.iter_mut()).zip(row) {
            let y = 0.2126 * lut[p[0] as usize] + 0.7152 * lut[p[1] as usize] + 0.0722 * lut[p[2] as usize];
            *l = (y + 1e-4).ln();
            *u = p.iter().all(|&c| c < 250) && y > 0.01;
        }
    });
    // Fine texture: share of pixels in a 33 px window with a gradient above 2 % per pixel.
    let busy = busy_of(&logy);
    let mut smooth: Vec<bool> = usable.par_iter().zip(&busy.d).map(|(u, b)| *u && *b < 0.15).collect();
    rescue_deep(img, &logy, &busy, &mut smooth);
    Prep { w, h, logy, smooth }
}

/// Fine texture: share of pixels in a 33 px window with a gradient above 2 % per pixel.
fn busy_of(l: &Plane) -> Plane {
    let (w, h) = (l.w, l.h);
    let s = l.box_blur(1);
    let mut busy = Plane::new(w, h);
    busy.d.par_chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| {
        if y == 0 || y + 1 >= h {
            row.fill(1.0);
            return;
        }
        for (x, v) in row.iter_mut().enumerate().take(w.saturating_sub(1)).skip(1) {
            let gx = (s.at(x + 1, y) - s.at(x - 1, y)) / 2.0;
            let gy = (s.at(x, y + 1) - s.at(x, y - 1)) / 2.0;
            *v = if gx * gx + gy * gy > 0.02 * 0.02 { 1.0 } else { 0.0 };
        }
        row[0] = 1.0;
        if w > 1 {
            row[w - 1] = 1.0;
        }
    });
    busy.box_blur(16)
}

/// A deep speck must not hide itself: its black core and hard edge make its own window look
/// busy and too dark. Where a compact hole at least 14 % darker than its surroundings sits (a
/// closing, max then min, fills holes up to 17 px across), smoothness is judged on the filled
/// image instead, if few of the window's pixels are holes (gravel, print stay busy). Only
/// 64 px tiles with a pixel that failed the texture test narrowly (busy < 0.7) and sits 8 %
/// below its local mean are worked on, each with enough margin to decide its pixels as the
/// whole photo would.
fn rescue_deep(img: &RgbImage, logy: &Plane, busy: &Plane, smooth: &mut [bool]) {
    const T: usize = 64;
    const M: usize = 2 * CLOSE_R + 16 + 2 + 4 + 8;
    let (w, h) = (logy.w, logy.h);
    let mean = logy.box_blur(CLOSE_R);
    let (tw, th) = (w.div_ceil(T), h.div_ceil(T));
    let tiles: Vec<(usize, usize)> = (0..tw * th)
        .into_par_iter()
        .filter_map(|t| {
            let (tx, ty) = (t % tw, t / tw);
            let hit = (ty * T..((ty + 1) * T).min(h)).any(|y| {
                (tx * T..((tx + 1) * T).min(w)).any(|x| {
                    let i = y * w + x;
                    !smooth[i] && busy.d[i] < 0.7 && logy.d[i] < mean.d[i] - 0.08
                })
            });
            hit.then_some((tx, ty))
        })
        .collect();
    let px = img.as_raw().as_chunks::<3>().0;
    // Regions to work: (interior x0, y0, x1, y1). Many tiles: bands of 512 rows across the
    // photo (a small tile's margin costs more than it saves; a band's planes stay small).
    let regions: Vec<(usize, usize, usize, usize)> = if tiles.len() * 100 > tw * th * 15 {
        (0..h.div_ceil(512)).map(|b| (0, b * 512, w, ((b + 1) * 512).min(h))).collect()
    } else {
        tiles.iter().map(|&(tx, ty)| (tx * T, ty * T, ((tx + 1) * T).min(w), ((ty + 1) * T).min(h))).collect()
    };
    if tiles.is_empty() {
        return;
    }
    let rescued: Vec<usize> = regions
        .par_iter()
        .flat_map_iter(|&(ix0, iy0, ix1, iy1)| {
            let (x0, y0) = (ix0.saturating_sub(M), iy0.saturating_sub(M));
            let (x1, y1) = ((ix1 + M).min(w), (iy1 + M).min(h));
            let (rw, rh) = (x1 - x0, y1 - y0);
            let mut sub = Plane::new(rw, rh);
            for y in 0..rh {
                sub.d[y * rw..(y + 1) * rw].copy_from_slice(&logy.d[(y0 + y) * w + x0..(y0 + y) * w + x1]);
            }
            let closed = sub.morph(CLOSE_R, true).morph(CLOSE_R, false);
            let deep = Plane { w: rw, h: rh, d: closed.d.iter().zip(&sub.d).map(|(c, l)| if c - l > 0.15 { 1.0 } else { 0.0 }).collect() };
            let mut out = vec![];
            if !deep.d.iter().any(|&d| d > 0.0) {
                return out.into_iter();
            }
            let near = deep.box_blur(CLOSE_R + 4);
            let holes = Plane { w: rw, h: rh, d: closed.d.iter().zip(&sub.d).map(|(c, l)| if c - l > 0.05 { 1.0 } else { 0.0 }).collect() }
                .box_blur(16);
            let busy_c = busy_of(&closed);
            // Window clipped where the photo ends, as the whole-photo computation is.
            for y in iy0..iy1 {
                for x in ix0..ix1 {
                    let (i, j) = (y * w + x, (y - y0) * rw + (x - x0));
                    if !smooth[i]
                        && near.d[j] > 0.0
                        && busy_c.d[j] < 0.15
                        && holes.d[j] < 0.34
                        // Not clipped (the pixel itself), not near black (its surroundings).
                        && px[i].iter().all(|&c| c < 250)
                        && closed.d[j] > (0.01f32 + 1e-4).ln()
                    {
                        out.push(i);
                    }
                }
            }
            out.into_iter()
        })
        .collect();
    for i in rescued {
        smooth[i] = true;
    }
}

impl Prep {
    /// Half size: 2×2 means; smooth where all four are.
    fn half(&self) -> Prep {
        let (w, h) = (self.w / 2, self.h / 2);
        let mut logy = Plane::new(w, h);
        let mut smooth = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                let i = [
                    (2 * y) * self.w + 2 * x,
                    (2 * y) * self.w + 2 * x + 1,
                    (2 * y + 1) * self.w + 2 * x,
                    (2 * y + 1) * self.w + 2 * x + 1,
                ];
                logy.d[y * w + x] = i.iter().map(|&j| self.logy.d[j]).sum::<f32>() / 4.0;
                smooth[y * w + x] = i.iter().all(|&j| self.smooth[j]);
            }
        }
        Prep { w, h, logy, smooth }
    }
    /// Log luminance minus its smooth-area background (0 where not smooth).
    fn residual(&self, sigma: f32) -> Vec<f32> {
        let bg = masked_gauss_coarse(&self.logy, &self.smooth, sigma, 4);
        (0..self.w * self.h).map(|i| if self.smooth[i] { (self.logy.d[i] - bg.d[i]).clamp(-0.4, 0.15) } else { 0.0 }).collect()
    }
}

/// Per photo: name, orientation, f-number, width, height.
type PhotoMeta = (String, u16, Option<f32>, usize, usize);
/// Pass 1 per photo: its meta, shot time, (maybe halved) prep, residual, narrow aperture?
type Pass1 = (PhotoMeta, Option<i64>, Prep, Vec<f32>, bool);

/// Where a day's time goes, printed when `SHOTSEER_DUST_TIMES` is set (summed over threads).
struct Times {
    on: bool,
    load: std::sync::atomic::AtomicU64,
    prep: std::sync::atomic::AtomicU64,
    residual: std::sync::atomic::AtomicU64,
    load2: std::sync::atomic::AtomicU64,
    fit: std::sync::atomic::AtomicU64,
    wall: std::time::Instant,
}

impl Times {
    fn start() -> Times {
        let z = || std::sync::atomic::AtomicU64::new(0);
        let on = std::env::var_os("SHOTSEER_DUST_TIMES").is_some();
        Times { on, load: z(), prep: z(), residual: z(), load2: z(), fit: z(), wall: std::time::Instant::now() }
    }
    fn time<T>(&self, slot: &std::sync::atomic::AtomicU64, f: impl FnOnce() -> T) -> T {
        if !self.on {
            return f();
        }
        let t = std::time::Instant::now();
        let r = f();
        slot.fetch_add(t.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        r
    }
    fn report(&self, what: &str) {
        if self.on {
            let g = |a: &std::sync::atomic::AtomicU64| a.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e6;
            eprintln!(
                "dust {what}: {:.2} s wall; cpu-s: decode {:.2}, prep {:.2}, residual {:.2}, decode again {:.2}, fits {:.2}",
                self.wall.elapsed().as_secs_f64(),
                g(&self.load),
                g(&self.prep),
                g(&self.residual),
                g(&self.load2),
                g(&self.fit)
            );
        }
    }
}

// ---------- the stack ----------

struct Stack {
    w: usize,
    h: usize,
    sum: Vec<f32>,
    sq: Vec<f32>,
    n: Vec<u16>,
}

impl Stack {
    fn new(w: usize, h: usize) -> Stack {
        Stack { w, h, sum: vec![0.0; w * h], sq: vec![0.0; w * h], n: vec![0; w * h] }
    }
    fn add(&mut self, p: &Prep, r: &[f32]) {
        if p.w != self.w || p.h != self.h {
            return;
        }
        for i in 0..r.len() {
            if p.smooth[i] {
                self.sum[i] += r[i];
                self.sq[i] += r[i] * r[i];
                self.n[i] = self.n[i].saturating_add(1);
            }
        }
    }
    /// Dark blobs: (x, y, scale) in this stack's pixels, darkest first.
    fn candidates(&self, min_n: u16) -> Vec<(f32, f32, f32)> {
        let (w, h) = (self.w, self.h);
        let valid: Vec<bool> = self.n.iter().map(|&n| n >= min_n).collect();
        let mut mean = Plane::new(w, h);
        let mut se = Plane::new(w, h);
        for i in 0..w * h {
            if valid[i] {
                let n = self.n[i] as f32;
                let m = self.sum[i] / n;
                mean.d[i] = m;
                se.d[i] = ((self.sq[i] / n - m * m).max(0.004 * 0.004) / n).sqrt();
            }
        }
        let mut out: Vec<(f32, f32, f32, f32)> = vec![];
        for s in [1.5f32, 3.0, 6.0, 12.0] {
            let (a, cov) = masked_gauss(&mean, &valid, s);
            // The surround: at the wider scales, the same edge-aware background as each photo's
            // (a gradient left in the stack would otherwise make its own band along the edges).
            let b = if s >= 3.0 { masked_gauss_coarse(&mean, &valid, 4.0 * s, 4) } else { masked_gauss(&mean, &valid, 4.0 * s).0 };
            let (e, _) = masked_gauss(&se, &valid, s);
            let q: Vec<f32> =
                (0..w * h).map(|i| if valid[i] && cov.d[i] > 0.5 { (a.d[i] - b.d[i]) / (e.d[i] + 1e-4) } else { 0.0 }).collect();
            // Robust spread of q over the stack.
            let mut v: Vec<f32> = q.iter().zip(&valid).filter(|(_, ok)| **ok).map(|(x, _)| x.abs()).step_by(7).collect();
            if v.len() < 100 {
                continue;
            }
            let k = v.len() / 2;
            let mad = *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1 * 1.4826;
            let thr = -8.0 * mad.max(0.05);
            for i in 0..w * h {
                let depth = a.d[i] - b.d[i];
                if q[i] < thr && depth < -0.004 {
                    out.push(((i % w) as f32, (i / w) as f32, s, q[i] / mad.max(0.05)));
                }
            }
        }
        out.sort_by(|a, b| a.3.total_cmp(&b.3));
        let mut keep: Vec<(f32, f32, f32)> = vec![];
        for (x, y, s, _) in out {
            if keep.iter().all(|k| (k.0 - x).powi(2) + (k.1 - y).powi(2) > (2.5 * s.max(k.2)).powi(2)) {
                keep.push((x, y, s));
            }
            if keep.len() >= 400 {
                break;
            }
        }
        keep
    }
}

// ---------- measuring one speck in one photo ----------

/// One speck as one photo shows it (half-size sensor pixels).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Fit {
    pub x: f32,
    pub y: f32,
    /// Radius where it takes half its depth, px.
    pub r: f32,
    pub hard: f32,
    /// Share of light taken at the centre.
    pub depth: f32,
    pub snr: f32,
}

/// The speck profile: 1 at the centre, ½ at ρ = 1 (Gaussian at hard 1, flatter disc above).
pub fn profile(rho: f32, hard: f32) -> f32 {
    (-std::f32::consts::LN_2 * rho.powf(2.0 * hard)).exp()
}

/// Fit a speck near (cx, cy) with radius hint `r0`, widening the window while the speck fills it.
/// None when the area isn't smooth enough to tell.
fn fit(p: &Prep, cx: f32, cy: f32, r0: f32, fine: bool) -> Option<Fit> {
    let mut r0 = r0;
    let mut f = fit_once(p, cx, cy, r0, fine)?;
    for _ in 0..4 {
        if f.r < 0.4 * (2.4 * r0).max(r0 + 5.0) || r0 > 40.0 {
            break;
        }
        r0 = f.r * 1.6;
        match fit_once(p, cx, cy, r0, fine) {
            Some(g) => f = g,
            None => break,
        }
    }
    Some(f)
}

/// Measure every candidate (x, y, radius hint) in one photo. Few candidates: only the regions the
/// fits can reach are prepared (exactly the same result, a fraction of the work); many: the
/// whole photo once.
fn fit_all(img: &RgbImage, hints: &[(f32, f32, f32)]) -> Vec<Option<Fit>> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let area: f32 = hints.iter().map(|&(_, _, r0)| (2.0 * (window(r0) + MARGIN)).powi(2)).sum();
    if area > 0.5 * (w * h) as f32 {
        let p = prep(img);
        let half = std::sync::OnceLock::new();
        return hints.par_iter().with_max_len(4).map(|&(x, y, r0)| fit_ms(&p, &half, x, y, r0, false)).collect();
    }
    hints.par_iter().with_max_len(4).map(|&(x, y, r0)| fit_region(img, x, y, r0)).collect()
}

/// Pixels the smooth mask looks around a pixel (33 px window, 3 px gradient), plus slack: a
/// region prepared with this margin round a fit's window measures exactly as the whole photo.
const MARGIN: f32 = 20.0;

/// The fit window for a radius hint (as `fit_once`).
fn window(r0: f32) -> f32 {
    (4.5 * r0).clamp(14.0, 160.0)
}

/// Prep of the region within `half` px of (cx, cy) (clipped to the photo, origin on even pixels
/// so its half size lines up with the photo's), and its origin.
fn region(img: &RgbImage, cx: f32, cy: f32, half: f32) -> (Prep, f32, f32) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let x0 = (((cx - half).floor().max(0.0) as u32) / 2) * 2;
    let y0 = (((cy - half).floor().max(0.0) as u32) / 2) * 2;
    let x1 = (cx + half).ceil().min(w) as u32;
    let y1 = (cy + half).ceil().min(h) as u32;
    let sub = image::imageops::crop_imm(img, x0, y0, x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1)).to_image();
    (prep(&sub), x0 as f32, y0 as f32)
}

/// [`fit_ms`] on regions of the photo: the hint's own window first; when the fit would widen
/// (a bigger speck than hinted), the widest window `fit` can reach.
fn fit_region(img: &RgbImage, cx: f32, cy: f32, r0: f32) -> Option<Fit> {
    let shift = |f: Fit, ox: f32, oy: f32| Fit { x: f.x + ox, y: f.y + oy, ..f };
    if r0 <= 24.0 {
        let (p, ox, oy) = region(img, cx, cy, window(r0) + MARGIN);
        let f = fit_once(&p, cx - ox, cy - oy, r0, false)?;
        let widen = !(f.r < 0.4 * (2.4 * r0).max(r0 + 5.0) || r0 > 40.0);
        if !widen {
            return Some(shift(f, ox, oy));
        }
        let (p, ox, oy) = region(img, cx, cy, 160.0 + MARGIN);
        let f = fit(&p, cx - ox, cy - oy, r0, false)?;
        if f.r <= 24.0 {
            return Some(shift(f, ox, oy));
        }
    }
    // Wide blob: at half size (as `fit_ms`).
    let (p, ox, oy) = region(img, cx, cy, 2.0 * (160.0 + MARGIN));
    let hp = p.half();
    let f = fit(&hp, (cx - ox) / 2.0, (cy - oy) / 2.0, r0 / 2.0, false)?;
    Some(Fit { x: f.x * 2.0 + ox, y: f.y * 2.0 + oy, r: f.r * 2.0, ..f })
}

/// [`fit`] that measures wide blobs (radius hint over 24 px) at half size, where they fit the window.
fn fit_ms(p: &Prep, half: &std::sync::OnceLock<Prep>, cx: f32, cy: f32, r0: f32, fine: bool) -> Option<Fit> {
    if r0 <= 24.0 {
        let f = fit(p, cx, cy, r0, fine)?;
        if f.r <= 24.0 {
            return Some(f);
        }
    }
    let h = half.get_or_init(|| p.half());
    let f = fit(h, cx / 2.0, cy / 2.0, r0 / 2.0, fine)?;
    Some(Fit { x: f.x * 2.0, y: f.y * 2.0, r: f.r * 2.0, ..f })
}

/// One fit with this window. `fine`: refine centre (sub-pixel), radius and hardness continuously
/// after the grid search (for removal, where a few % of profile error would leave a ring).
fn fit_once(p: &Prep, cx: f32, cy: f32, r0: f32, fine: bool) -> Option<Fit> {
    let win = (4.5 * r0).clamp(14.0, 160.0);
    let (x0, y0) = ((cx - win).floor() as isize, (cy - win).floor() as isize);
    let (x1, y1) = ((cx + win).ceil() as isize, (cy + win).ceil() as isize);
    // Near the frame's edge the window is clipped (the coverage checks below still apply).
    let (x0, y0, x1, y1) = (x0.max(0), y0.max(0), x1.min(p.w as isize - 1), y1.min(p.h as isize - 1));
    if cx < 0.0 || cy < 0.0 || cx >= p.w as f32 || cy >= p.h as f32 {
        return None;
    }
    let pts: Vec<(f32, f32, f32, bool)> = (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
        .map(|(x, y)| {
            let i = y as usize * p.w + x as usize;
            (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy, p.logy.d[i], p.smooth[i])
        })
        .collect();
    let ring_in = (2.4 * r0).max(r0 + 5.0).min(win * 0.7);
    // Quadratic background over the smooth part of the annulus.
    let ring: Vec<&(f32, f32, f32, bool)> = pts.iter().filter(|q| q.3 && (q.0 * q.0 + q.1 * q.1).sqrt() >= ring_in).collect();
    let total_ring = pts.iter().filter(|q| (q.0 * q.0 + q.1 * q.1).sqrt() >= ring_in).count();
    if ring.len() < 30 || ring.len() * 2 < total_ring {
        return None;
    }
    let basis = |x: f32, y: f32| {
        let (u, v) = (x / win, y / win);
        [1.0, u, v, u * u, v * v, u * v]
    };
    let mut ata = [[0f64; 6]; 6];
    let mut atb = [0f64; 6];
    for q in &ring {
        let b = basis(q.0, q.1);
        for i in 0..6 {
            atb[i] += (b[i] * q.2) as f64;
            for j in i..6 {
                ata[i][j] += (b[i] * b[j]) as f64;
            }
        }
    }
    // Symmetric: the lower half has the same sums (b[i]·b[j] = b[j]·b[i] exactly).
    for i in 1..6 {
        for j in 0..i {
            ata[i][j] = ata[j][i];
        }
    }
    let co = solve6(ata, atb)?;
    let bg = |x: f32, y: f32| basis(x, y).iter().zip(&co).map(|(b, c)| *b as f64 * c).sum::<f64>() as f32;
    let noise = (ring.iter().map(|q| (q.2 - bg(q.0, q.1)).powi(2)).sum::<f32>() / ring.len() as f32).sqrt().max(1e-3);
    let core: Vec<(f32, f32, f32)> =
        pts.iter().filter(|q| q.3 && (q.0 * q.0 + q.1 * q.1).sqrt() < ring_in).map(|q| (q.0, q.1, q.2 - bg(q.0, q.1))).collect();
    let core_all = pts.iter().filter(|q| (q.0 * q.0 + q.1 * q.1).sqrt() < ring_in).count();
    if (core.len() as f32) < 0.7 * core_all as f32 {
        return None;
    }
    // Recentre on the darkest smoothed point near the hint, then fit radius and hardness.
    let reach = (0.5 * r0).max(3.0);
    let mut best_c = (0f32, 0f32, f32::MAX);
    let sm = (r0 * 0.6).max(1.0);
    // `core` is in raster order: its rows (runs of one y), so each box mean visits only the rows
    // and the stretch of each row it covers, in the same order as a scan of all of `core` would
    // (the same sum), instead of the whole core for every point near the centre.
    let mut rows: Vec<(f32, usize, usize)> = vec![];
    for (i, q) in core.iter().enumerate() {
        match rows.last_mut() {
            Some(r) if r.0 == q.1 => r.2 = i + 1,
            _ => rows.push((q.1, i, i + 1)),
        }
    }
    for q in core.iter().filter(|q| (q.0 * q.0 + q.1 * q.1).sqrt() <= reach) {
        let (mut s, mut n) = (0f32, 0f32);
        for &(y, a, b) in &rows {
            if (y - q.1).abs() > sm {
                continue;
            }
            let row = &core[a..b];
            // x rises along a row: skip to where o.x − q.x ≥ −sm, stop past +sm.
            let from = row.partition_point(|o| o.0 - q.0 < -sm);
            for o in row[from..].iter().take_while(|o| o.0 - q.0 <= sm) {
                if (o.0 - q.0).abs() <= sm {
                    s += o.2;
                    n += 1.0;
                }
            }
        }
        if n > 0.0 && s / n < best_c.2 {
            best_c = (q.0, q.1, s / n);
        }
    }
    let (ox, oy) = (best_c.0, best_c.1);
    let mut best: Option<(f32, f32, f32, f32)> = None; // sse, r, hard, a
    let rmax = ring_in / 2.0;
    // One pass per radius for all three hardnesses: ρ^(2·hard) as powers of ρ², and the error
    // in closed form, Σ(q + a·P)² = Σq² + 2a·Σq·P + a²·ΣP².
    let d2: Vec<f32> = core.iter().map(|q| (q.0 - ox).powi(2) + (q.1 - oy).powi(2)).collect();
    let sq: f32 = core.iter().map(|q| q.2 * q.2).sum();
    let mut r = 0.8f32;
    while r <= rmax {
        let inv = 1.0 / (r * r);
        let (mut pe, mut pp) = ([0f32; 3], [0f32; 3]);
        for (q, d) in core.iter().zip(&d2) {
            let t = d * inv;
            if t > 30.0 {
                continue;
            }
            let t2 = t * t;
            let p = [(-std::f32::consts::LN_2 * t).exp(), (-std::f32::consts::LN_2 * t2).exp(), (-std::f32::consts::LN_2 * t2 * t2).exp()];
            for k in 0..3 {
                pe[k] += p[k] * q.2;
                pp[k] += p[k] * p[k];
            }
        }
        for (k, hard) in [1.0f32, 2.0, 4.0].into_iter().enumerate() {
            if pp[k] <= 0.0 {
                continue;
            }
            let a = (-pe[k] / pp[k]).max(0.0);
            let sse = sq + 2.0 * a * pe[k] + a * a * pp[k];
            if best.is_none_or(|b| sse < b.0) {
                best = Some((sse, r, hard, a));
            }
        }
        r *= 1.15;
    }
    let (sse0, mut r, mut hard, mut a) = best?;
    let (mut ox, mut oy) = (ox, oy);
    if fine {
        let eval = |ox: f32, oy: f32, r: f32, hard: f32| {
            let (mut pe, mut pp) = (0f32, 0f32);
            for q in &core {
                let pr = profile(((q.0 - ox).powi(2) + (q.1 - oy).powi(2)).sqrt() / r, hard);
                pe += pr * q.2;
                pp += pr * pr;
            }
            let a = if pp > 0.0 { (-pe / pp).max(0.0) } else { 0.0 };
            let sse: f32 =
                core.iter().map(|q| (q.2 + a * profile(((q.0 - ox).powi(2) + (q.1 - oy).powi(2)).sqrt() / r, hard)).powi(2)).sum();
            (sse, a)
        };
        let mut cur = [ox, oy, r, hard];
        let mut best_sse = sse0;
        let mut step = [0.5f32, 0.5, 0.08, 0.3];
        for _ in 0..60 {
            let mut improved = false;
            for k in 0..4 {
                for sign in [1.0f32, -1.0] {
                    let mut t = cur;
                    t[k] = if k == 2 { t[k] * (1.0 + sign * step[k]) } else { t[k] + sign * step[k] };
                    if t[2] < 0.5 || t[2] > rmax || t[3] < 0.6 || t[3] > 6.0 || t[0].hypot(t[1]) > reach + 1.0 {
                        continue;
                    }
                    let (e, _) = eval(t[0], t[1], t[2], t[3]);
                    if e < best_sse {
                        (best_sse, cur, improved) = (e, t, true);
                    }
                }
            }
            if !improved {
                step.iter_mut().for_each(|s| *s *= 0.5);
                if step[0] < 0.02 {
                    break;
                }
            }
        }
        [ox, oy, r, hard] = cur;
        a = eval(ox, oy, r, hard).1;
    }
    let pp: f32 = core.iter().map(|q| profile(((q.0 - ox).powi(2) + (q.1 - oy).powi(2)).sqrt() / r, hard).powi(2)).sum();
    // Neighbouring pixels' noise is correlated (demosaicing, JPEG): count 4 px as one sample.
    let snr = a * (pp / 4.0).sqrt() / noise;
    Some(Fit { x: cx + ox, y: cy + oy, r, hard, depth: 1.0 - (-a).exp(), snr })
}

fn solve6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for c in 0..6 {
        let p = (c..6).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in 0..6 {
            if r != c {
                let f = a[r][c] / a[c][c];
                for k in c..6 {
                    a[r][k] -= f * a[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    Some(std::array::from_fn(|i| b[i] / a[i][i]))
}

/// Seen in a photo: clear enough to count (and to take out later).
fn confirmed(f: &Fit) -> bool {
    f.snr >= 5.0 && f.depth >= 0.004
}

// ---------- a set of photos from one body ----------

/// What the analysis needs from one photo.
pub struct Shot {
    pub name: String,
    pub img: RgbImage,
    /// EXIF orientation of the photo (the image itself is unoriented).
    pub orientation: u16,
    pub fnumber: Option<f32>,
    /// Shot time (seconds): frames of one moment (a burst) count as one scene when voting.
    pub taken: Option<i64>,
}

/// A speck found on the sensor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Speck {
    /// Centre in sensor coordinates (unoriented frame), fractions of width and height.
    pub x: f32,
    pub y: f32,
    /// Half-depth radius, fraction of the long edge (median over the photos that show it).
    pub r: f32,
    /// Median share of light taken at the centre.
    pub depth: f32,
    /// Photos showing it / photos where its area was smooth enough to tell.
    pub seen: usize,
    pub measurable: usize,
    pub confidence: f32,
    /// How it changes with the aperture (from its hits), to predict it where it is too faint to fit.
    #[serde(default)]
    pub aperture: Option<Aperture>,
    /// Known from other days of this body (`body`), so confirmed on less evidence.
    #[serde(default)]
    pub seeded: bool,
    /// A hair: its centre line (sensor fractions); empty for a round speck.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub line: Vec<[f32; 2]>,
    /// Every photo that shows it.
    pub hits: Vec<Hit>,
}

/// A known speck (seeded from other days) looked for and not there: measurable in `measurable`
/// photos where it should have shown, seen in `seen`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Absent {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub seen: usize,
    pub measurable: usize,
}

/// One speck in one photo, in that photo's upright frame (fractions; radius of the long edge).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Hit {
    pub photo: String,
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub hard: f32,
    pub depth: f32,
    pub snr: f32,
    pub fnumber: Option<f32>,
}

/// Sensor fractions → the upright photo's fractions for an EXIF orientation (as `preview::orient`).
pub fn to_upright(x: f32, y: f32, orientation: u16) -> (f32, f32) {
    match orientation {
        2 => (1.0 - x, y),
        3 => (1.0 - x, 1.0 - y),
        4 => (x, 1.0 - y),
        5 => (y, x),
        6 => (1.0 - y, x),
        7 => (1.0 - y, 1.0 - x),
        8 => (y, 1.0 - x),
        _ => (x, y),
    }
}

/// Aperture that splits the two stacks: specks are small and deep above it, wide and faint below.
const NARROW_FROM: f32 = 5.0;

/// Find the dust in photos of one body. `load(i)` gives photo i (decoded on demand: each photo is
/// read twice, once for the stack and once to measure the candidates).
pub fn analyse<F: Fn(usize) -> Option<Shot> + Sync>(count: usize, load: F) -> Vec<Speck> {
    analyse_seeded(count, load, &[]).0
}

/// [`analyse`], with the specks the body is known to have from other days: they are looked for
/// even when the stack doesn't show them, confirmed on less evidence (2 photos, half of those
/// that could show them, any scene), and reported [`Absent`] when clearly not there.
pub fn analyse_seeded<F: Fn(usize) -> Option<Shot> + Sync>(count: usize, load: F, seeds: &[Speck]) -> (Vec<Speck>, Vec<Absent>) {
    // Pass 1: the stacks. A few photos at a time, so memory stays bounded.
    let mut narrow: Option<Stack> = None;
    let mut wide: Option<Stack> = None;
    let mut meta: Vec<Option<PhotoMeta>> = vec![None; count];
    let mut taken: Vec<Option<i64>> = vec![None; count];
    let idx: Vec<usize> = (0..count).collect();
    let t = Times::start();
    // A few photos at once (decoding is serial per photo; the planes are worked row-parallel),
    // and only their measurements are kept until stacked: the pixels go as soon as they're read.
    // `SHOTSEER_DUST_PAR` overrides how many (memory ∝ it: ~100 MB each at 33 MP).
    let par = std::env::var("SHOTSEER_DUST_PAR").ok().and_then(|v| v.parse().ok()).unwrap_or(4usize).clamp(1, 32);
    for chunk in idx.chunks(par) {
        let done: Vec<(usize, Option<Pass1>)> = chunk
            .par_iter()
            .map(|&i| {
                let r = t.time(&t.load, || load(i)).map(|s| {
                    let (w, h) = (s.img.width() as usize, s.img.height() as usize);
                    let p = t.time(&t.prep, || prep(&s.img));
                    let is_narrow = s.fnumber.unwrap_or(8.0) >= NARROW_FROM;
                    let m: PhotoMeta = (s.name, s.orientation, s.fnumber, w, h);
                    t.time(&t.residual, || {
                        if is_narrow {
                            let r = p.residual(16.0);
                            (m, s.taken, p, r, is_narrow)
                        } else {
                            let q = p.half();
                            drop(p);
                            let r = q.residual(24.0);
                            (m, s.taken, q, r, is_narrow)
                        }
                    })
                });
                (i, r)
            })
            .collect();
        for (i, r) in done {
            let Some((m, tk, p, r, is_narrow)) = r else { continue };
            taken[i] = tk;
            meta[i] = Some(m);
            let st = if is_narrow { &mut narrow } else { &mut wide };
            st.get_or_insert_with(|| Stack::new(p.w, p.h)).add(&p, &r);
        }
    }
    t.report("stack");
    // Candidates in half-size sensor pixels of the first photo's size.
    let Some(&(_, _, _, w0, h0)) = meta.iter().flatten().next().map(|m| (&m.0, m.1, m.2, m.3, m.4)).as_ref() else {
        return (vec![], vec![]);
    };
    let long = w0.max(h0) as f32;
    // Seeds first (index < n_seeds), then the stack's own candidates.
    let mut cands: Vec<(f32, f32, f32)> = seeds.iter().map(|s| (s.x * w0 as f32, s.y * h0 as f32, (s.r * long).max(1.0))).collect();
    let n_seeds = cands.len();
    for (st, k) in [(&narrow, 1.0f32), (&wide, 2.0)] {
        if let Some(st) = st {
            for (x, y, s) in st.candidates(3) {
                let c = ((x + 0.5) * k, (y + 0.5) * k, s * k);
                if cands.iter().all(|o| (o.0 - c.0).powi(2) + (o.1 - c.1).powi(2) > (2.0 * o.2.max(c.2)).powi(2)) {
                    cands.push(c);
                }
            }
        }
    }
    // Hairs (narrow stack only: wide apertures blur them into faint blobs). Blob candidates on a
    // hair are its pieces, not specks.
    let lines: Vec<line::LineCand> = narrow.as_ref().map(|st| st.lines(3)).unwrap_or_default();
    let mut c = 0;
    cands.retain(|&(x, y, _)| {
        c += 1;
        c <= n_seeds || lines.iter().all(|l| l.dist(x, y) > 6.0)
    });
    if cands.is_empty() && lines.is_empty() {
        return (vec![], vec![]);
    }
    // Pass 2: measure every candidate in every photo.
    let line_fits: std::sync::Mutex<Vec<(usize, Vec<Option<line::LineFit>>)>> = Default::default();
    // The same few photos at a time as pass 1; the fits within a photo run in parallel.
    let fits: Vec<Vec<Option<Fit>>> = idx
        .chunks(par)
        .flat_map(|chunk| {
            chunk
                .par_iter()
                .map(|&i| {
                    let Some(s) = meta[i].as_ref().and_then(|_| t.time(&t.load2, || load(i))) else { return vec![None; cands.len()] };
                    if s.img.width() as usize != w0 || s.img.height() as usize != h0 {
                        return vec![None; cands.len()];
                    }
                    t.time(&t.fit, || {
                        let hints: Vec<(f32, f32, f32)> = cands
                            .iter()
                            .enumerate()
                            .map(|(c, &(x, y, sc))| {
                                // A seed's size at this photo's aperture, when its model is known.
                                let r0 = match seeds.get(c).and_then(|k| k.aperture) {
                                    Some(m) => m.at(s.fnumber.unwrap_or(8.0)).0 * long,
                                    None => sc,
                                };
                                (x, y, r0.max(1.0))
                            })
                            .collect();
                        let lf: Vec<Option<line::LineFit>> = lines.iter().map(|l| fit_line_region(&s.img, l)).collect();
                        line_fits.lock().unwrap_or_else(|e| e.into_inner()).push((i, lf));
                        fit_all(&s.img, &hints)
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect();
    if t.on {
        eprintln!("dust: {} candidates ({} seeds), {} lines", cands.len(), n_seeds, lines.len());
    }
    t.report("measured");
    let mut out = vec![];
    let mut absent = vec![];
    for (c, _) in cands.iter().enumerate() {
        let seeded = c < n_seeds;
        let mut per: Vec<(usize, Fit)> = (0..count).filter_map(|i| fits[i][c].map(|f| (i, f))).collect();
        if let Some(m) = seeds.get(c).and_then(|k| k.aperture) {
            // A known speck only counts where its model says it is clear enough to see.
            per.retain(|(i, _)| m.at(meta[*i].as_ref().and_then(|x| x.2).unwrap_or(8.0)).1 >= 2.0 * aperture::MIN_DEPTH);
        }
        let hits: Vec<&(usize, Fit)> = per.iter().filter(|(_, f)| confirmed(f)).collect();
        if seeded && per.len() >= 3 && hits.len() * 4 < per.len() {
            let k = &seeds[c];
            absent.push(Absent { x: k.x, y: k.y, r: k.r, seen: hits.len(), measurable: per.len() });
            continue;
        }
        let need = if seeded { 2 } else { 3 };
        if hits.len() < need || hits.len() * 2 < per.len() {
            continue;
        }
        // At least 3 scenes (or 2 with 5 photos): frames shot within 5 s of each other (a burst of the same shirt or
        // arm) vote once. Dust stays put while the camera points elsewhere; a subject doesn't.
        let mut ts: Vec<i64> = hits.iter().filter_map(|(i, _)| taken[*i]).collect();
        ts.sort();
        let scenes = if ts.len() == hits.len() { 1 + ts.windows(2).filter(|w| w[1] - w[0] > 5).count() } else { hits.len() };
        if !seeded && scenes < 3 && (scenes < 2 || hits.len() < 5) {
            continue;
        }
        let med = |v: &mut Vec<f32>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v[v.len() / 2]
        };
        let x = med(&mut hits.iter().map(|h| h.1.x).collect()) / w0 as f32;
        let y = med(&mut hits.iter().map(|h| h.1.y).collect()) / h0 as f32;
        // A piece of a hair (above the stack's candidates on a hair were dropped; this is one
        // that sat just off its end and was measured onto it).
        if !seeded && lines.iter().any(|l| l.dist(x * w0 as f32, y * h0 as f32) <= 6.0) {
            continue;
        }
        // The same speck found twice (two scales or stacks): keep the first.
        if out.iter().any(|s: &Speck| ((s.x - x) * w0 as f32).hypot((s.y - y) * h0 as f32) < 3.0 + s.r * long) {
            continue;
        }
        let r = med(&mut hits.iter().map(|h| h.1.r).collect()) / long;
        // Hard against the frame's edge the background is harder to model (vignetting, the
        // camera's edge processing): there a speck needs more evidence (most photos that could
        // show it, from at least 4 scenes; seeds from other days count as evidence).
        let edge = (2.0 * r * long + 4.0).min(x * w0 as f32).min(y * h0 as f32);
        let edge = edge.min((1.0 - x) * w0 as f32).min((1.0 - y) * h0 as f32);
        let near_edge = edge < 2.0 * r * long + 4.0;
        if near_edge && !seeded && (hits.len() * 5 < per.len() * 4 || scenes < 4 || hits.len() < 5) {
            continue;
        }
        let depth = med(&mut hits.iter().map(|h| h.1.depth).collect());
        let model = Aperture::fit(
            &hits
                .iter()
                .map(|(i, f)| (meta[*i].as_ref().and_then(|m| m.2).unwrap_or(8.0), f.r / long, f.depth, f.hard))
                .collect::<Vec<_>>(),
        );
        let hits: Vec<Hit> = hits
            .iter()
            .filter_map(|(i, f)| {
                let (name, o, fnum, _, _) = meta[*i].clone()?;
                let (ux, uy) = to_upright(f.x / w0 as f32, f.y / h0 as f32, o);
                Some(Hit { photo: name, x: ux, y: uy, r: f.r / long, hard: f.hard, depth: f.depth, snr: f.snr, fnumber: fnum })
            })
            .collect();
        out.push(Speck {
            x,
            y,
            r,
            depth,
            seen: hits.len(),
            measurable: per.len(),
            confidence: hits.len() as f32 / per.len() as f32,
            aperture: model,
            seeded,
            line: vec![],
            hits,
        });
    }
    // Hairs: the same vote as specks, on the photos where the line could be measured.
    let line_fits = line_fits.into_inner().unwrap_or_else(|e| e.into_inner());
    for (li, l) in lines.iter().enumerate() {
        let per: Vec<(usize, &line::LineFit)> = line_fits.iter().filter_map(|(i, v)| v[li].as_ref().map(|f| (*i, f))).collect();
        let hits: Vec<&(usize, &line::LineFit)> = per.iter().filter(|(_, f)| line::confirmed(f)).collect();
        if hits.len() < 3 || hits.len() * 2 < per.len() {
            continue;
        }
        let mut ts: Vec<i64> = hits.iter().filter_map(|(i, _)| taken[*i]).collect();
        ts.sort();
        let scenes = if ts.len() == hits.len() { 1 + ts.windows(2).filter(|w| w[1] - w[0] > 5).count() } else { hits.len() };
        if scenes < 3 && (scenes < 2 || hits.len() < 5) {
            continue;
        }
        let med = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v[v.len() / 2]
        };
        let (cx, cy) = l.centre();
        let (x, y) = (cx / w0 as f32, cy / h0 as f32);
        let r = med(hits.iter().map(|h| h.1.r).collect()) / long;
        let depth = med(hits.iter().map(|h| h.1.depth()).collect());
        let model = Aperture::fit(
            &hits.iter().map(|(i, f)| (meta[*i].as_ref().and_then(|m| m.2).unwrap_or(8.0), f.r / long, f.depth(), 1.0)).collect::<Vec<_>>(),
        );
        let hit_list: Vec<Hit> = hits
            .iter()
            .filter_map(|(i, f)| {
                let (name, o, fnum, _, _) = meta[*i].clone()?;
                let (ux, uy) = to_upright(x, y, o);
                Some(Hit { photo: name, x: ux, y: uy, r: f.r / long, hard: 1.0, depth: f.depth(), snr: f.snr, fnumber: fnum })
            })
            .collect();
        out.push(Speck {
            x,
            y,
            r,
            depth,
            seen: hits.len(),
            measurable: per.len(),
            confidence: hits.len() as f32 / per.len() as f32,
            aperture: model,
            seeded: false,
            line: l.pts.iter().map(|p| [p.0 / w0 as f32, p.1 / h0 as f32]).collect(),
            hits: hit_list,
        });
    }
    out.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    (out, absent)
}

/// [`line::fit_line`] on the region of the photo the line can reach (as `fit_region`).
fn fit_line_region(img: &RgbImage, l: &line::LineCand) -> Option<line::LineFit> {
    let (x0, x1) = l.pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
    let (y0, y1) = l.pts.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    let half = ((x1 - x0).max(y1 - y0) / 2.0) + 5.0 * 4.8 + 1.0 + MARGIN;
    let (p, ox, oy) = region(img, (x0 + x1) / 2.0, (y0 + y1) / 2.0, half);
    let pts: Vec<(f32, f32)> = l.pts.iter().map(|q| (q.0 - ox, q.1 - oy)).collect();
    let f = line::fit_line(&p, &pts)?;
    Some(line::LineFit { dabs: f.dabs.iter().map(|d| (d.0 + ox, d.1 + oy)).collect(), ..f })
}

// ---------- files ----------

/// The camera body a photo came from: make, model and serial number when the camera writes one.
pub fn body_of(path: &Path) -> String {
    let m = read_meta(path).unwrap_or_default();
    let serial = (|| {
        let (mut r, t) = open_tiff(path)?;
        let ifd0 = t.ifd(&mut r, t.ifd0);
        let exif = t.ifd(&mut r, t.int(ifd0.iter().find(|e| e.tag == 0x8769)?));
        t.ascii(&mut r, exif.iter().find(|e| e.tag == 0xA431)?).filter(|s| !s.is_empty())
    })();
    [m.make, m.model, serial].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// Decode a photo for dust finding: half its full embedded JPEG (or a ~3600 px rendering), unoriented.
pub fn load(path: &Path) -> Option<Shot> {
    let meta = read_meta(path);
    let orientation = meta.as_ref().map(|m| m.orientation).unwrap_or(1);
    let fnumber = meta.as_ref().and_then(|m| m.aperture).map(|f| f as f32);
    let jpeg = match classify(path)? {
        Kind::Raw => crate::preview::embedded_jpeg(path),
        Kind::Jpeg => std::fs::read(path).ok(),
        _ => None,
    };
    let img =
        jpeg.and_then(|b| decode::half_jpeg(&b)).or_else(|| crate::preview::decode_unoriented(path, 3600, u32::MAX).map(|(i, _)| i))?;
    let taken = meta.and_then(|m| m.taken).map(|t| t.and_utc().timestamp());
    Some(Shot { name: path.file_name()?.to_string_lossy().into_owned(), img, orientation, fnumber, taken })
}

/// The dust of one body in one folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BodyDust {
    pub body: String,
    pub photos: usize,
    pub specks: Vec<Speck>,
    /// Specks known from other days that this day shows are gone.
    #[serde(default)]
    pub absent: Vec<Absent>,
}

/// The day's result as cached in `.shotseer/dust-v1/<day>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayDust {
    pub version: u32,
    pub day: String,
    /// name|size|mtime of every photo looked at: the cache is valid while this matches.
    pub key: String,
    pub bodies: Vec<BodyDust>,
}

/// Photos in a folder (not its subfolders), one file per shot (the RAW where there is one).
pub fn photos_in(dir: &Path) -> Vec<PathBuf> {
    let mut groups: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if matches!(classify(&p), Some(Kind::Raw | Kind::Jpeg)) {
            groups.entry(p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase()).or_default().push(p);
        }
    }
    groups.into_values().filter_map(|g| g.iter().find(|p| classify(p) == Some(Kind::Raw)).or(g.first()).cloned()).collect()
}

fn key_of(paths: &[PathBuf]) -> String {
    let parts: Vec<String> = paths
        .iter()
        .map(|p| {
            let md = std::fs::metadata(p).ok();
            let mt =
                md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
            format!("{}|{}|{}", p.file_name().unwrap_or_default().to_string_lossy(), md.map(|m| m.len()).unwrap_or(0), mt.unwrap_or(0))
        })
        .collect();
    blake3::hash(parts.join("\n").as_bytes()).to_hex().to_string()
}

/// Where a day's dust result is cached: `state` if given, else the library's `.shotseer/`
/// (None when the folder isn't in a library: nothing is written).
pub fn cache_path(day: &Path, state: Option<&Path>) -> Option<PathBuf> {
    let dir = match state {
        Some(s) => s.to_path_buf(),
        None => crate::library::root_of(day)?.join(crate::library::STATE_DIR),
    };
    let name = day.file_name()?.to_string_lossy().into_owned();
    Some(dir.join(format!("dust-v{VERSION}")).join(format!("{name}.json")))
}

/// Find (or read from the cache) the dust in one day folder, per body. `state` overrides where
/// the cache lives; `save` false writes nothing.
pub fn day(dir: &Path, state: Option<&Path>, save: bool) -> anyhow::Result<DayDust> {
    let paths = photos_in(dir);
    let key = key_of(&paths);
    let cache = cache_path(dir, state);
    if let Some(c) = &cache
        && let Some(d) = std::fs::read(c).ok().and_then(|b| serde_json::from_slice::<DayDust>(&b).ok())
        && d.version == VERSION
        && d.key == key
    {
        return Ok(d);
    }
    let mut by_body: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for p in &paths {
        by_body.entry(body_of(p)).or_default().push(p.clone());
    }
    let day_name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // The body's specks from the library's other analysed days seed this one (a day with few
    // smooth frames still finds the known specks). The cache stays keyed on the photos only:
    // a day is not re-analysed every time another day is.
    let state_dir = cache_path(dir, state).and_then(|c| Some(c.parent()?.parent()?.to_path_buf()));
    let bodies = by_body
        .into_iter()
        .map(|(body, ps)| {
            let seeds = state_dir.as_deref().map(|s| body::seeds(s, &body, &day_name)).unwrap_or_default();
            let (specks, absent) = if ps.len() >= 3 || (!seeds.is_empty() && ps.len() >= 2) {
                analyse_seeded(ps.len(), |i| load(&ps[i]), &seeds)
            } else {
                (vec![], vec![])
            };
            BodyDust { body, photos: ps.len(), specks, absent }
        })
        .collect();
    let d = DayDust { version: VERSION, day: day_name, key, bodies };
    if save && let Some(c) = cache {
        std::fs::create_dir_all(crate::util::parent(&c)?)?;
        let tmp = c.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&d)?)?;
        std::fs::rename(tmp, c)?;
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small deterministic noise.
    struct Rng(u64);
    impl Rng {
        fn f(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
        fn gauss(&mut self) -> f32 {
            (0..4).map(|_| self.f()).sum::<f32>() - 2.0
        }
    }

    const W: u32 = 900;
    const H: u32 = 600;
    /// (x, y, r px, depth): sharp-ish and soft specks, all in the smooth top half…
    const SKY: [(f32, f32, f32, f32); 5] = [
        (150.0, 100.0, 3.0, 0.25),
        (420.0, 160.0, 6.0, 0.08),
        (700.0, 90.0, 12.0, 0.04),
        (300.0, 230.0, 2.0, 0.15),
        (790.0, 150.0, 18.0, 0.03),
    ];
    /// …and one where the bottom half is always textured: it can't be seen there, so not reported.
    const TEXTURED: (f32, f32, f32, f32) = (450.0, 480.0, 5.0, 0.2);

    /// A photo: smooth sky gradient on top, busy texture below, a person-like dark blob that
    /// moves, specks multiplied in linear light (then sRGB encoded).
    fn photo(seed: u64, specks: &[(f32, f32, f32, f32)]) -> RgbImage {
        let mut rng = Rng(seed * 7919 + 1);
        let bx = 100.0 + (seed as f32 * 137.0) % 700.0;
        RgbImage::from_fn(W, H, |x, y| {
            let (fx, fy) = (x as f32, y as f32);
            let mut l = 0.35 + 0.25 * fx / W as f32 + 0.1 * fy / H as f32;
            if y > H / 2 {
                l = 0.15 + 0.12 * ((fx * 0.37).sin() * (fy * 0.29).cos()) + 0.08 * rng.f();
            }
            if (fx - bx).powi(2) / 900.0 + (fy - 250.0).powi(2) / 3600.0 < 1.0 {
                l *= 0.3; // someone walking through
            }
            for &(sx, sy, r, d) in specks {
                let rho = ((fx - sx).powi(2) + (fy - sy).powi(2)).sqrt() / r;
                l *= (-(-(1.0 - d).ln()) * profile(rho, 1.0)).exp();
            }
            let mut enc = |v: f32| {
                let v = (v * (1.0 + 0.01 * rng.gauss())).clamp(0.0, 1.0);
                ((if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8
            };
            image::Rgb([enc(l * 0.8), enc(l), enc(l * 1.25)])
        })
    }

    #[test]
    fn finds_specks_in_smooth_areas_only() {
        let specks: Vec<_> = SKY.iter().copied().chain([TEXTURED]).collect();
        let n = 12;
        let found = analyse(n, |i| {
            Some(Shot {
                name: format!("p{i}"),
                img: photo(i as u64, &specks),
                orientation: if i % 3 == 0 { 6 } else { 1 },
                fnumber: Some(11.0),
                taken: Some(i as i64 * 60),
            })
        });
        for s in &found {
            eprintln!(
                "speck {:.1},{:.1} r {:.1}px depth {:.3} seen {}/{}",
                s.x * W as f32,
                s.y * H as f32,
                s.r * W as f32,
                s.depth,
                s.seen,
                s.measurable
            );
        }
        // Recall: every sky speck, within 2 px.
        for &(x, y, r, d) in &SKY {
            let s = found
                .iter()
                .find(|s| (s.x * W as f32 - x).hypot(s.y * H as f32 - y) < 2.0)
                .unwrap_or_else(|| panic!("missed the speck at {x},{y}"));
            assert!((s.depth - d).abs() < d * 0.35 + 0.005, "depth {} vs {d}", s.depth);
            assert!((s.r * W as f32 - r).abs() < r * 0.4 + 1.0, "radius {} vs {r}", s.r * W as f32);
        }
        // Precision: nothing else (not the moving blob, not the textured speck).
        assert_eq!(found.len(), SKY.len(), "false positives");
        // Hits are in each photo's upright frame: portrait shots (6) carry rotated positions.
        let s = found.iter().find(|s| (s.x * W as f32 - 150.0).abs() < 2.0).unwrap();
        let h = s.hits.iter().find(|h| h.photo == "p0").unwrap();
        assert!((h.x - (1.0 - 100.0 / H as f32)).abs() < 0.01 && (h.y - 150.0 / W as f32).abs() < 0.01);
    }

    /// The darkest specks are the most visible: an opaque clump (black core, hard edge) and a
    /// deep one must be found like the faint ones (EVAL day A #14, #15, #11 were not).
    #[test]
    fn finds_opaque_and_deep_specks() {
        use super::synth::{Truth, scene};
        let specks = [
            Truth { x: 200.3, y: 110.6, r: 6.0, depth: 0.999, hard: 3.0 },
            Truth { x: 520.4, y: 150.2, r: 4.0, depth: 0.85, hard: 2.0 },
            Truth { x: 720.6, y: 90.3, r: 3.0, depth: 0.2, hard: 1.0 },
        ];
        let found = analyse(12, |i| {
            Some(Shot {
                name: format!("p{i}"),
                img: scene(W, H, i as u64 + 900, &specks, 0.55),
                orientation: if i % 3 == 0 { 6 } else { 1 },
                fnumber: Some(16.0),
                taken: Some(i as i64 * 60),
            })
        });
        for t in &specks {
            let s = found.iter().find(|s| (s.x * W as f32 - t.x).hypot(s.y * H as f32 - t.y) < 2.5);
            assert!(s.is_some_and(|s| s.depth > 0.5 * t.depth), "missed {t:?}: {found:?}");
        }
        assert_eq!(found.len(), specks.len());
    }

    /// A hair (EVAL day A #16, #17): found as one line, not as pieces, and taken out along its
    /// whole length without a trace.
    #[test]
    fn finds_and_removes_a_hair() {
        use super::synth::{Hair, residual, scene_with};
        let hair = Hair { x0: 380.0, y0: 120.0, x1: 430.0, y1: 160.0, r: 1.6, depth: 0.3 };
        let speck = super::synth::Truth { x: 720.6, y: 90.3, r: 3.0, depth: 0.2, hard: 1.0 };
        let found = analyse(12, |i| {
            Some(Shot {
                name: format!("p{i}"),
                img: scene_with(W, H, i as u64 + 1300, &[speck], &[hair], 0.55),
                orientation: 1,
                fnumber: Some(11.0),
                taken: Some(i as i64 * 60),
            })
        });
        let lines: Vec<&Speck> = found.iter().filter(|s| !s.line.is_empty()).collect();
        assert_eq!(lines.len(), 1, "{found:?}");
        assert_eq!(found.len(), 2, "the hair once, the speck once: {found:?}");
        // Removal on a new photo: along the hair, no residual left.
        let dusty = scene_with(W, H, 77, &[speck], &[hair], 0.55);
        let clean = scene_with(W, H, 77, &[], &[], 0.55);
        let shot = Shot { name: "n".into(), img: dusty.clone(), orientation: 1, fnumber: Some(11.0), taken: None };
        let spots = fix::spots_for(&shot, &found);
        let mut fixed = dusty.clone();
        remove::apply(&mut fixed, &spots, 1);
        let band = |img: &RgbImage| {
            let (mut e, mut n) = (0f32, 0f32);
            for y in 110..170u32 {
                for x in 370..440u32 {
                    if hair.dist(x as f32 + 0.5, y as f32 + 0.5) < 1.5 * hair.r {
                        e += img.get_pixel(x, y)[1] as f32 - clean.get_pixel(x, y)[1] as f32;
                        n += 1.0;
                    }
                }
            }
            e / n
        };
        let (b, a) = (band(&dusty), band(&fixed));
        eprintln!("hair core bias: before {b:.2}, after {a:.2}");
        assert!(b < -5.0 && a.abs() < 1.0, "{b} → {a}");
        let t = super::synth::Truth { x: 405.0, y: 140.0, r: 4.0, depth: 0.3, hard: 1.0 };
        assert!(residual(&clean, &fixed, &t).ring_bias < 1.0);
    }

    #[test]
    fn clean_sensor_reports_nothing() {
        let found = analyse(8, |i| {
            Some(Shot {
                name: format!("p{i}"),
                img: photo(i as u64 + 50, &[]),
                orientation: 1,
                fnumber: Some(8.0),
                taken: Some(i as i64 * 60),
            })
        });
        assert!(found.is_empty(), "{found:?}");
    }

    /// Gradient skies and vignetting fill whole frames, and vignetting darkens the same sensor
    /// pixels in every photo: the stack must show nothing along the frame's edges. (A background
    /// that was the plain mean of a window cut off by the edge left a dark band wherever the sky
    /// darkened towards it: 184 candidates along the edges here, and 120 of ~150 in the synthetic
    /// days of the other tests, each then fitted in every photo.)
    #[test]
    fn gradients_and_vignetting_leave_no_edge_candidates() {
        let (w, h) = (600usize, 400usize);
        let mut st: Option<Stack> = None;
        for i in 0..8u64 {
            let mut rng = Rng(i * 7919 + 3);
            // Brighter towards a different corner in each photo; the lens takes 30 % in the corners.
            let (gx, gy) = ([0.45, -0.3, 0.2, -0.45][i as usize % 4], [0.2, 0.25, -0.3, -0.1][i as usize % 4]);
            let img = RgbImage::from_fn(w as u32, h as u32, |x, y| {
                let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                let rr = ((u - 0.5).powi(2) + (v - 0.5).powi(2)) / 0.5;
                let l = (0.4 + gx * (u - 0.5) + gy * (v - 0.5)) * (1.0 - 0.3 * rr) * (1.0 + 0.01 * rng.gauss());
                let g = ((if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }) * 255.0).round() as u8;
                image::Rgb([g, g, g])
            });
            let p = prep(&img);
            let r = p.residual(16.0);
            st.get_or_insert_with(|| Stack::new(p.w, p.h)).add(&p, &r);
        }
        let st = st.expect("stacked");
        let edge: Vec<_> =
            st.candidates(3).into_iter().filter(|&(x, y, _)| x.min(y).min(w as f32 - 1.0 - x).min(h as f32 - 1.0 - y) < 32.0).collect();
        assert!(edge.is_empty(), "{} candidates along the edges: {edge:?}", edge.len());
    }

    #[test]
    fn upright_coordinates() {
        assert_eq!(to_upright(0.25, 0.1, 1), (0.25, 0.1));
        assert_eq!(to_upright(0.25, 0.1, 6), (0.9, 0.25));
        assert_eq!(to_upright(0.25, 0.1, 8), (0.1, 0.75));
        assert_eq!(to_upright(0.25, 0.1, 3), (0.75, 0.9));
        // Same as rotating the pixels with preview::orient.
        let img = RgbImage::from_fn(4, 2, |x, y| image::Rgb([x as u8, y as u8, 0]));
        let o = crate::preview::orient(img, 6);
        let (ux, uy) = to_upright(3.5 / 4.0, 0.5 / 2.0, 6);
        let p = o.get_pixel((ux * o.width() as f32) as u32, (uy * o.height() as f32) as u32);
        assert_eq!((p[0], p[1]), (3, 0));
    }
}
