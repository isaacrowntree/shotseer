//! Sensor dust: specks found by stacking many photos from one camera body (ADR 0005).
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
//! 3. The residual is the log luminance minus a background blurred over smooth pixels only
//!    (normalised convolution, so a bright edge beside the sky can't fake a dark ring).
//! 4. Residuals are averaged per pixel over the photos where that pixel was smooth (two stacks:
//!    narrow apertures, f/5 and up, at half size; wide ones at quarter size, where specks are
//!    big and faint). Dark blobs in the stack that stand out from its noise are candidates.
//! 5. Every candidate is measured again in each photo where its area is smooth: a profile fit
//!    over a quadratic background gives depth, radius, edge hardness and a signal-to-noise
//!    ratio. A candidate is dust when it is confirmed in at least 3 photos and in at least half
//!    of the photos that could show it; people, birds and waves move, dust doesn't.
//!
//! Results are cached per day in the library's `.siftshot/dust-v1/` (versioned, rebuilt freely).

use crate::media::{Kind, classify, open_tiff, read_meta};
use image::RgbImage;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Bumped whenever detection changes: older caches are ignored and rebuilt (ADR 0001).
pub const VERSION: u32 = 1;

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
    fn transpose(&self) -> Plane {
        let mut o = Plane::new(self.h, self.w);
        const B: usize = 64;
        for by in (0..self.h).step_by(B) {
            for bx in (0..self.w).step_by(B) {
                for y in by..(by + B).min(self.h) {
                    for x in bx..(bx + B).min(self.w) {
                        o.d[x * self.h + y] = self.d[y * self.w + x];
                    }
                }
            }
        }
        o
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
    fn box_blur(&self, r: usize) -> Plane {
        let mut a = self.clone();
        a.box_rows(r);
        let mut t = a.transpose();
        t.box_rows(r);
        t.transpose()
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
    for (i, p) in img.as_raw().as_chunks::<3>().0.iter().enumerate() {
        let y = 0.2126 * lut[p[0] as usize] + 0.7152 * lut[p[1] as usize] + 0.0722 * lut[p[2] as usize];
        logy.d[i] = (y + 1e-4).ln();
        usable[i] = p.iter().all(|&c| c < 250) && y > 0.01;
    }
    // Fine texture: share of pixels in a 33 px window with a gradient above 2 % per pixel.
    let s = logy.box_blur(1);
    let mut busy = Plane::new(w, h);
    busy.d.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        if y == 0 || y + 1 >= h {
            row.fill(1.0);
            return;
        }
        for (x, v) in row.iter_mut().enumerate().take(w - 1).skip(1) {
            let gx = (s.at(x + 1, y) - s.at(x - 1, y)) / 2.0;
            let gy = (s.at(x, y + 1) - s.at(x, y - 1)) / 2.0;
            *v = if gx * gx + gy * gy > 0.02 * 0.02 { 1.0 } else { 0.0 };
        }
        row[0] = 1.0;
        row[w - 1] = 1.0;
    });
    let busy = busy.box_blur(16);
    let smooth = (0..w * h).map(|i| usable[i] && busy.d[i] < 0.15).collect();
    Prep { w, h, logy, smooth }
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
        let (bg, _) = masked_gauss(&self.logy, &self.smooth, sigma);
        (0..self.w * self.h).map(|i| if self.smooth[i] { (self.logy.d[i] - bg.d[i]).clamp(-0.4, 0.15) } else { 0.0 }).collect()
    }
}

/// Per photo: name, orientation, f-number, width, height.
type PhotoMeta = (String, u16, Option<f32>, usize, usize);
/// Pass 1 per photo: the shot, its (maybe halved) prep, residual, narrow aperture?
type Pass1 = (Shot, Prep, Vec<f32>, bool);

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
            let (b, _) = masked_gauss(&mean, &valid, 4.0 * s);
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
fn fit(p: &Prep, cx: f32, cy: f32, r0: f32) -> Option<Fit> {
    let mut r0 = r0;
    let mut f = fit_once(p, cx, cy, r0)?;
    for _ in 0..4 {
        if f.r < 0.4 * (2.4 * r0).max(r0 + 5.0) || r0 > 40.0 {
            break;
        }
        r0 = f.r * 1.6;
        match fit_once(p, cx, cy, r0) {
            Some(g) => f = g,
            None => break,
        }
    }
    Some(f)
}

fn fit_once(p: &Prep, cx: f32, cy: f32, r0: f32) -> Option<Fit> {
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
            for j in 0..6 {
                ata[i][j] += (b[i] * b[j]) as f64;
            }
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
    for q in core.iter().filter(|q| (q.0 * q.0 + q.1 * q.1).sqrt() <= reach) {
        let (mut s, mut n) = (0f32, 0f32);
        for o in core.iter().filter(|o| (o.0 - q.0).abs() <= sm && (o.1 - q.1).abs() <= sm) {
            s += o.2;
            n += 1.0;
        }
        if n > 0.0 && s / n < best_c.2 {
            best_c = (q.0, q.1, s / n);
        }
    }
    let (ox, oy) = (best_c.0, best_c.1);
    let mut best: Option<(f32, f32, f32, f32)> = None; // sse, r, hard, a
    let rmax = ring_in / 2.0;
    let mut r = 0.8f32;
    while r <= rmax {
        for hard in [1.0f32, 2.0, 4.0] {
            let (mut pe, mut pp) = (0f32, 0f32);
            for q in &core {
                let pr = profile(((q.0 - ox).powi(2) + (q.1 - oy).powi(2)).sqrt() / r, hard);
                pe += pr * q.2;
                pp += pr * pr;
            }
            if pp <= 0.0 {
                continue;
            }
            let a = (-pe / pp).max(0.0);
            let sse: f32 =
                core.iter().map(|q| (q.2 + a * profile(((q.0 - ox).powi(2) + (q.1 - oy).powi(2)).sqrt() / r, hard)).powi(2)).sum();
            if best.is_none_or(|b| sse < b.0) {
                best = Some((sse, r, hard, a));
            }
        }
        r *= 1.15;
    }
    let (_, r, hard, a) = best?;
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
    /// Every photo that shows it.
    pub hits: Vec<Hit>,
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
    // Pass 1: the stacks. A few photos at a time, so memory stays bounded.
    let mut narrow: Option<Stack> = None;
    let mut wide: Option<Stack> = None;
    let mut meta: Vec<Option<PhotoMeta>> = vec![None; count];
    let mut taken: Vec<Option<i64>> = vec![None; count];
    let idx: Vec<usize> = (0..count).collect();
    for chunk in idx.chunks(8) {
        let done: Vec<(usize, Option<Pass1>)> = chunk
            .par_iter()
            .map(|&i| {
                let r = load(i).map(|s| {
                    let p = prep(&s.img);
                    let is_narrow = s.fnumber.unwrap_or(8.0) >= NARROW_FROM;
                    let (p2, r) = if is_narrow {
                        let r = p.residual(16.0);
                        (p, r)
                    } else {
                        let q = p.half();
                        let r = q.residual(24.0);
                        (q, r)
                    };
                    (s, p2, r, is_narrow)
                });
                (i, r)
            })
            .collect();
        for (i, r) in done {
            let Some((s, p, r, is_narrow)) = r else { continue };
            let (w, h) = (s.img.width() as usize, s.img.height() as usize);
            taken[i] = s.taken;
            meta[i] = Some((s.name, s.orientation, s.fnumber, w, h));
            let st = if is_narrow { &mut narrow } else { &mut wide };
            st.get_or_insert_with(|| Stack::new(p.w, p.h)).add(&p, &r);
        }
    }
    // Candidates in half-size sensor pixels of the first photo's size.
    let Some(&(_, _, _, w0, h0)) = meta.iter().flatten().next().map(|m| (&m.0, m.1, m.2, m.3, m.4)).as_ref() else { return vec![] };
    let mut cands: Vec<(f32, f32, f32)> = vec![];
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
    if cands.is_empty() {
        return vec![];
    }
    // Pass 2: measure every candidate in every photo.
    let fits: Vec<Vec<Option<Fit>>> = (0..count)
        .into_par_iter()
        .with_max_len(1)
        .map(|i| {
            let Some(s) = meta[i].as_ref().and_then(|_| load(i)) else { return vec![None; cands.len()] };
            if s.img.width() as usize != w0 || s.img.height() as usize != h0 {
                return vec![None; cands.len()];
            }
            let p = prep(&s.img);
            cands.iter().map(|&(x, y, sc)| fit(&p, x, y, sc.max(1.0))).collect()
        })
        .collect();
    let long = w0.max(h0) as f32;
    let mut out = vec![];
    for (c, _) in cands.iter().enumerate() {
        let per: Vec<(usize, Fit)> = (0..count).filter_map(|i| fits[i][c].map(|f| (i, f))).collect();
        let hits: Vec<&(usize, Fit)> = per.iter().filter(|(_, f)| confirmed(f)).collect();
        if hits.len() < 3 || hits.len() * 2 < per.len() {
            continue;
        }
        // At least 3 scenes (or 2 with 5 photos): frames shot within 5 s of each other (a burst of the same shirt or
        // arm) vote once. Dust stays put while the camera points elsewhere; a subject doesn't.
        let mut ts: Vec<i64> = hits.iter().filter_map(|(i, _)| taken[*i]).collect();
        ts.sort();
        let scenes = if ts.len() == hits.len() { 1 + ts.windows(2).filter(|w| w[1] - w[0] > 5).count() } else { hits.len() };
        if scenes < 3 && (scenes < 2 || hits.len() < 5) {
            continue;
        }
        let med = |v: &mut Vec<f32>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v[v.len() / 2]
        };
        let x = med(&mut hits.iter().map(|h| h.1.x).collect()) / w0 as f32;
        let y = med(&mut hits.iter().map(|h| h.1.y).collect()) / h0 as f32;
        // The same speck found twice (two scales or stacks): keep the first.
        if out.iter().any(|s: &Speck| ((s.x - x) * w0 as f32).hypot((s.y - y) * h0 as f32) < 3.0 + s.r * long) {
            continue;
        }
        let r = med(&mut hits.iter().map(|h| h.1.r).collect()) / long;
        // Hard against the frame's edge the background can't be modelled (vignetting, the
        // camera's edge processing): not judged.
        let margin = (2.0 * r * long + 4.0) / w0.min(h0) as f32;
        if x * w0 as f32 <= margin * h0.min(w0) as f32
            || y * h0 as f32 <= margin * h0.min(w0) as f32
            || (1.0 - x) * w0 as f32 <= margin * h0.min(w0) as f32
            || (1.0 - y) * h0 as f32 <= margin * h0.min(w0) as f32
        {
            continue;
        }
        let depth = med(&mut hits.iter().map(|h| h.1.depth).collect());
        let hits: Vec<Hit> = hits
            .iter()
            .map(|(i, f)| {
                let (name, o, fnum, _, _) = meta[*i].clone().unwrap();
                let (ux, uy) = to_upright(f.x / w0 as f32, f.y / h0 as f32, o);
                Hit { photo: name, x: ux, y: uy, r: f.r / long, hard: f.hard, depth: f.depth, snr: f.snr, fnumber: fnum }
            })
            .collect();
        out.push(Speck { x, y, r, depth, seen: hits.len(), measurable: per.len(), confidence: hits.len() as f32 / per.len() as f32, hits });
    }
    out.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    out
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
    let img = jpeg
        .and_then(|b| {
            let (w, h) = crate::preview::jpeg_size(&b)?;
            crate::preview::decode_jpeg(&b, w.max(h).div_ceil(2))
        })
        .or_else(|| crate::preview::decode_unoriented(path, 3600, u32::MAX).map(|(i, _)| i))?;
    let taken = meta.and_then(|m| m.taken).map(|t| t.and_utc().timestamp());
    Some(Shot { name: path.file_name()?.to_string_lossy().into_owned(), img, orientation, fnumber, taken })
}

/// The dust of one body in one folder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BodyDust {
    pub body: String,
    pub photos: usize,
    pub specks: Vec<Speck>,
}

/// The day's result as cached in `.siftshot/dust-v1/<day>.json`.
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

/// Where a day's dust result is cached: `state` if given, else the library's `.siftshot/`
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
    let bodies = by_body
        .into_iter()
        .map(|(body, ps)| {
            let specks = if ps.len() >= 3 { analyse(ps.len(), |i| load(&ps[i])) } else { vec![] };
            BodyDust { body, photos: ps.len(), specks }
        })
        .collect();
    let d = DayDust { version: VERSION, day: dir.file_name().unwrap_or_default().to_string_lossy().into_owned(), key, bodies };
    if save && let Some(c) = cache {
        std::fs::create_dir_all(c.parent().unwrap())?;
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
