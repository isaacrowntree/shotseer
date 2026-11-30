//! The camera match (ADR 0023): the raw develop's scene-linear RGB mapped onto the camera's own
//! rendering of the same frame (the JPEG it embedded in the raw), so the owner's approved edits,
//! tuned on that JPEG, look the same on the raw base: skin tones as shot, the same tone curve.
//!
//! Model: `display_c = T((M · rgb)_c)`, a 3×3 matrix (white balance and the camera's colour
//! rendering, held near the prior) and one monotone tone curve `T` shared by the three channels
//! (the camera's base curve), fitted per photo on a small copy of both pictures by alternating:
//! `T` from binned, isotonic regression in log exposure; `M` by weighted least squares on `T⁻¹`
//! of the JPEG. Clipped JPEG values only say where the curve reaches white; edges count less (the
//! JPEG's sharpening and the resampling differ there), and only the centre counts (the camera
//! corrected vignetting in its JPEG, the raw base hasn't been yet).

/// The fitted mapping from scene-linear RGB to display sRGB (0…1).
#[derive(Debug, Clone)]
pub struct Model {
    pub m: [[f32; 3]; 3],
    /// The curve's domain is 0…`xmax`, sampled at `x = xmax · t²`.
    pub xmax: f32,
    pub lut: Vec<f32>,
    /// What the matrix and curve leave over, by colour: a coarse cube over display RGB of the camera's
    /// picture minus the model's, each node the shrunk mean of the frame's own pixels around it (the
    /// camera's rendering of saturated colours, which a matrix and one curve can't hold). Empty: none.
    pub cube: Vec<[f32; 3]>,
    /// Weighted mean ΔE (CIE 1976, and CIEDE2000) between the model and the camera's picture on the
    /// fit samples (unclipped, not black).
    pub fit_de: f32,
    pub fit_de00: f32,
}

const LUT: usize = 16384;
/// Nodes per side of [`Model::cube`].
const CUBE: usize = 9;
/// A cube node moves by the mean of the pixels around it, shrunk by this much weight (sparse nodes stay put).
const SHRINK: f32 = 40.0;
/// A pixel with any channel of the camera's picture at or above this is clipped there: left out of
/// the fit (the raw's highlights above it roll off smoothly instead of copying the clip).
const CLIP: f32 = 250.0 / 255.0;
/// A pixel whose camera picture is darker than this everywhere is noise: left out of the fit.
const BLACK: f32 = 3.0 / 255.0;

impl Model {
    #[inline]
    pub fn curve(&self, x: f32) -> f32 {
        if x <= 0.0 {
            return self.lut[0];
        }
        let f = (x / self.xmax).sqrt() * (LUT - 1) as f32;
        if f >= (LUT - 1) as f32 {
            return self.lut[LUT - 1];
        }
        let i = f as usize;
        self.lut[i] + (self.lut[i + 1] - self.lut[i]) * (f - i as f32)
    }

    /// Display sRGB (0…1) of one scene-linear pixel.
    #[inline]
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let d = self.base(p);
        if self.cube.is_empty() {
            return d;
        }
        let r = self.residual(d);
        [0, 1, 2].map(|c| (d[c] + r[c]).clamp(0.0, 1.0))
    }

    /// [`Model::apply`] over many pixels, in place: the same arithmetic in the same order (so the
    /// same results to the bit), staged so the matrix, the division and the square root run as
    /// vector loops and only the table reads are per pixel.
    pub fn apply_many(&self, px: &mut [[f32; 3]]) {
        const CHUNK: usize = 256;
        let m = &self.m;
        let k = (LUT - 1) as f32;
        let mut x = [[0f32; CHUNK]; 3];
        let mut f = [[0f32; CHUNK]; 3];
        for ps in px.chunks_mut(CHUNK) {
            let n = ps.len();
            for c in 0..3 {
                let (xc, fc) = (&mut x[c][..n], &mut f[c][..n]);
                for (xv, p) in xc.iter_mut().zip(ps.iter()) {
                    *xv = m[c][0] * p[0] + m[c][1] * p[1] + m[c][2] * p[2];
                }
                for (fv, xv) in fc.iter_mut().zip(xc.iter()) {
                    *fv = (*xv / self.xmax).sqrt() * k;
                }
            }
            for (j, p) in ps.iter_mut().enumerate() {
                let d = [0, 1, 2].map(|c| {
                    let (xv, fv) = (x[c][j], f[c][j]);
                    if xv <= 0.0 {
                        self.lut[0]
                    } else if fv >= k {
                        self.lut[LUT - 1]
                    } else {
                        let i = fv as usize;
                        self.lut[i] + (self.lut[i + 1] - self.lut[i]) * (fv - i as f32)
                    }
                });
                *p = if self.cube.is_empty() {
                    d
                } else {
                    let r = self.residual(d);
                    [0, 1, 2].map(|c| (d[c] + r[c]).clamp(0.0, 1.0))
                };
            }
        }
    }

    /// The matrix and the curve alone.
    #[inline]
    fn base(&self, p: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        [0, 1, 2].map(|c| self.curve(m[c][0] * p[0] + m[c][1] * p[1] + m[c][2] * p[2]))
    }

    /// The cube's correction at display colour `d` (trilinear).
    #[inline]
    fn residual(&self, d: [f32; 3]) -> [f32; 3] {
        let s = (CUBE - 1) as f32;
        let f = d.map(|v| (v.clamp(0.0, 1.0) * s).min(s - 1e-4));
        let i = f.map(|v| v as usize);
        let t = [f[0] - i[0] as f32, f[1] - i[1] as f32, f[2] - i[2] as f32];
        let mut out = [0f32; 3];
        for corner in &CORNERS {
            let w = (if corner[0] == 1 { t[0] } else { 1.0 - t[0] })
                * (if corner[1] == 1 { t[1] } else { 1.0 - t[1] })
                * (if corner[2] == 1 { t[2] } else { 1.0 - t[2] });
            let n = &self.cube[((i[0] + corner[0]) * CUBE + i[1] + corner[1]) * CUBE + i[2] + corner[2]];
            for c in 0..3 {
                out[c] += w * n[c];
            }
        }
        out
    }

    /// The scene-linear value whose display value is `y` (the curve's inverse, on its table).
    fn inverse(&self, y: f32) -> f32 {
        let i = self.lut.partition_point(|&v| v < y).clamp(1, LUT - 1);
        let (a, b) = (self.lut[i - 1], self.lut[i]);
        let t = (i - 1) as f32 + if b > a { ((y - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
        let t = t / (LUT - 1) as f32;
        self.xmax * t * t
    }
}

use rayon::prelude::*;

const CORNERS: [[usize; 3]; 8] = [[0, 0, 0], [0, 0, 1], [0, 1, 0], [0, 1, 1], [1, 0, 0], [1, 0, 1], [1, 1, 0], [1, 1, 1]];

impl Model {
    /// The model as bytes for the per-photo cache (`rawdev`): little-endian floats behind a tag.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = b"SRDM1\0".to_vec();
        let mut put = |v: f32| b.extend_from_slice(&v.to_le_bytes());
        self.m.iter().flatten().for_each(|&v| put(v));
        put(self.xmax);
        put(self.fit_de);
        put(self.fit_de00);
        put(self.lut.len() as f32);
        self.lut.iter().for_each(|&v| put(v));
        put(self.cube.len() as f32);
        self.cube.iter().flatten().for_each(|&v| put(v));
        b
    }

    /// [`Model::to_bytes`] read back; None for anything else (another version, a damaged file).
    pub fn from_bytes(b: &[u8]) -> Option<Model> {
        let body = b.strip_prefix(b"SRDM1\0")?;
        let f: Vec<f32> = body.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        let mut it = f.into_iter();
        let mut next = || it.next();
        let mut m = [[0f32; 3]; 3];
        for v in m.iter_mut().flatten() {
            *v = next()?;
        }
        let (xmax, fit_de, fit_de00) = (next()?, next()?, next()?);
        let n = next()? as usize;
        if n != LUT {
            return None;
        }
        let lut: Vec<f32> = (0..n).map(|_| next()).collect::<Option<_>>()?;
        let k = next()? as usize;
        if k != 0 && k != CUBE * CUBE * CUBE {
            return None;
        }
        let cube: Vec<[f32; 3]> = (0..k).map(|_| Some([next()?, next()?, next()?])).collect::<Option<_>>()?;
        let all = m.iter().flatten().chain(&lut).chain(cube.iter().flatten()).all(|v| v.is_finite());
        (all && xmax > 0.0 && next().is_none()).then_some(Model { m, xmax, lut, cube, fit_de, fit_de00 })
    }
}

struct Sample {
    rgb: [f32; 3],
    jpg: [f32; 3],
    w: f32,
}

fn mul(m: &[[f32; 3]; 3], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|c| m[c][0] * p[0] + m[c][1] * p[1] + m[c][2] * p[2])
}

/// Fit the model on two pictures of the same frame and size: `lin` scene-linear RGB and `jpg` the
/// camera's display sRGB (0…1), `w`×`h` each, RGB interleaved. `prior` is where the matrix starts
/// and is held towards. None when too little of the frame is usable.
pub fn fit(lin: &[f32], jpg: &[f32], w: usize, h: usize, prior: [[f32; 3]; 3]) -> Option<Model> {
    if lin.len() != w * h * 3 || jpg.len() != lin.len() || w < 16 || h < 16 {
        return None;
    }
    let luma = |p: &[f32]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let (cx, cy, half_diag) = (w as f32 / 2.0, h as f32 / 2.0, ((w * w + h * h) as f32).sqrt() / 2.0);
    let mut samples = Vec::with_capacity(w * h / 2);
    // Pixels the camera clipped somewhere: never fitted, only where the curve reaches white.
    let mut clipped = vec![];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let r = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy)) / half_diag;
            if r > 0.85 {
                continue;
            }
            let i = (y * w + x) * 3;
            let rgb = [lin[i], lin[i + 1], lin[i + 2]];
            if rgb.iter().any(|v| !v.is_finite()) {
                continue;
            }
            let at = |dx: isize, dy: isize| luma(&jpg[(((y as isize + dy) as usize) * w + (x as isize + dx) as usize) * 3..][..3]);
            let g = (at(1, 0) - at(-1, 0)).abs() + (at(0, 1) - at(0, -1)).abs();
            let wt = 1.0 / (1.0 + (g / 0.03).powi(2));
            let j = [jpg[i], jpg[i + 1], jpg[i + 2]];
            if j.iter().all(|&v| v < BLACK) {
                continue;
            }
            let smp = Sample { rgb: rgb.map(|v| v.max(0.0)), jpg: j, w: wt };
            if j.iter().any(|&v| v >= CLIP) {
                clipped.push(smp);
            } else {
                samples.push(smp);
            }
        }
    }
    if samples.len() < 500 {
        return None;
    }
    let mut m = prior;
    let mut model = fit_curve(&samples, &clipped, &m)?;
    for _ in 0..5 {
        m = fit_matrix(&samples, &model, &m, &prior);
        // Hold the scale: the green row sums to 1 (the curve absorbs exposure).
        let s = m[1][0] + m[1][1] + m[1][2];
        if !(s.is_finite() && s > 1e-6) {
            return None;
        }
        m = m.map(|r| r.map(|v| v / s));
        model = fit_curve(&samples, &clipped, &m)?;
    }
    model.cube = fit_cube(&samples, &model);
    // How close the fit came, in CIE 1976 ΔE on the unclipped samples.
    // Per sample in parallel, summed in order (the same sums as one pass).
    let des: Vec<(f32, f32)> = samples
        .par_iter()
        .map(|s| {
            let (a, b) = (lab(model.apply(s.rgb)), lab(s.jpg));
            (delta_e76(a, b), delta_e2000(a, b))
        })
        .collect();
    let (mut sum, mut sum00, mut wsum) = (0f64, 0f64, 0f64);
    for (s, (d76, d00)) in samples.iter().zip(des) {
        sum += (d76 * s.w) as f64;
        sum00 += (d00 * s.w) as f64;
        wsum += s.w as f64;
    }
    model.fit_de = if wsum > 0.0 { (sum / wsum) as f32 } else { f32::MAX };
    model.fit_de00 = if wsum > 0.0 { (sum00 / wsum) as f32 } else { f32::MAX };
    Some(model)
}

/// The tone curve for a fixed matrix: per log-exposure bin, the weighted mean display value, made
/// monotone (pool adjacent violators), then drawn through those points. Bins stop where the camera
/// starts clipping (above that, the unclipped pixels left are a biased few); from there a shoulder
/// reaches near-white where half the camera's values clip and eases on towards white without
/// reaching it, so what the camera clipped keeps the raw's gradation.
fn fit_curve(samples: &[Sample], clipped: &[Sample], m: &[[f32; 3]; 3]) -> Option<Model> {
    const BINS: usize = 120;
    const STOPS: f32 = 16.0;
    let mut top = 0f32;
    // (x, y, w, clipped channel, from an unclipped pixel)
    let mut xs: Vec<(f32, f32, f32, bool, bool)> = Vec::with_capacity((samples.len() + clipped.len()) * 3);
    for (set, fit) in [(samples, true), (clipped, false)] {
        let vs: Vec<[f32; 3]> = set.par_iter().map(|s| mul(m, s.rgb)).collect();
        for (s, v) in set.iter().zip(vs) {
            for c in 0..3 {
                let x = v[c];
                if x > 0.0 && x.is_finite() {
                    top = top.max(x);
                    xs.push((x, s.jpg[c], s.w, s.jpg[c] >= CLIP, fit));
                }
            }
        }
    }
    if top <= 0.0 {
        return None;
    }
    let (u_hi, u_lo) = (top.log2() + 0.01, top.log2() - STOPS);
    let bin = |lx: f32| (((lx - u_lo) / (u_hi - u_lo)) * BINS as f32).clamp(0.0, (BINS - 1) as f32) as usize;
    let mut acc = vec![(0f64, 0f64, 0f64); BINS]; // Σw·log2x, Σw·y, Σw (fitted pixels)
    let mut clip = vec![(0f64, 0f64); BINS]; // Σw clipped channels, Σw all channels
    // The logarithms in parallel; the sums in order.
    let logs: Vec<f32> = xs.par_iter().map(|e| e.0.log2()).collect();
    for (&(x, y, w, is_clipped, fit), &lx) in xs.iter().zip(&logs) {
        debug_assert_eq!(lx.to_bits(), x.log2().to_bits());
        let k = bin(lx);
        clip[k].1 += w as f64;
        if is_clipped {
            clip[k].0 += w as f64;
        }
        if fit {
            let b = &mut acc[k];
            b.0 += (w * lx) as f64;
            b.1 += (w * y) as f64;
            b.2 += w as f64;
        }
    }
    let frac = |k: usize| if clip[k].1 > 0.0 { clip[k].0 / clip[k].1 } else { 0.0 };
    // The first bin where the camera clips more than a fifth of the values: knots stop below it.
    let first_clip = (0..BINS).find(|&k| clip[k].1 > 0.0 && frac(k) > 0.2).unwrap_or(BINS);
    // Where half clip (the camera's white point), if it does in this frame.
    let half_clip =
        (first_clip..BINS).find(|&k| clip[k].1 > 0.0 && frac(k) >= 0.5).map(|k| u_lo + (k as f32 + 0.5) / BINS as f32 * (u_hi - u_lo));
    let total: f64 = acc.iter().map(|b| b.2).sum();
    let mut pts: Vec<(f64, f64, f64)> =
        acc[..first_clip].iter().filter(|b| b.2 > total * 2e-5).map(|b| (b.0 / b.2, b.1 / b.2, b.2)).collect();
    if pts.len() < 8 {
        return None;
    }
    // Pool adjacent violators: a non-decreasing curve.
    let mut blocks: Vec<(f64, f64, f64, usize)> = vec![]; // (Σw·u, Σw·y, Σw, n)
    for &(u, y, w) in &pts {
        blocks.push((u * w, y * w, w, 1));
        while blocks.len() > 1 {
            let n = blocks.len();
            let (a, b) = (blocks[n - 2], blocks[n - 1]);
            if a.1 / a.2 <= b.1 / b.2 {
                break;
            }
            blocks.pop();
            blocks[n - 2] = (a.0 + b.0, a.1 + b.1, a.2 + b.2, a.3 + b.3);
        }
    }
    pts = blocks.iter().map(|b| (b.0 / b.2, b.1 / b.2, b.2)).collect();
    // Knots in (log2 x, y). The top bins are thin (few pixels): the shoulder starts from a knot
    // with real support.
    let mut knots: Vec<(f32, f32)> = pts.iter().map(|p| (p.0 as f32, p.1 as f32)).collect();
    while knots.len() > 8 && pts[knots.len() - 1].2 < total * 2e-4 {
        knots.pop();
    }
    let n = knots.len();
    if n < 3 {
        return None;
    }
    let slope = ((knots[n - 1].1 - knots[n - 3].1) / (knots[n - 1].0 - knots[n - 3].0).max(1e-3)).max(0.02);
    let (ul, yl) = knots[n - 1];
    // The shoulder: from the last knot (value and slope kept) by a monotone cubic to near-white
    // (`YC`) at the camera's white point, then an exponential tail towards white whose slope there
    // matches. Without a white point in the frame, the tail starts at the last knot.
    const YC: f32 = 0.975;
    let tail_rate = (0.025f32 / 0.004).ln() / 1.5; // near-white to 0.996 over 1.5 stops
    let join = half_clip.filter(|&uc| uc > ul + 0.1 && yl < YC - 0.01).map(|uc| {
        let secant = (YC - yl) / (uc - ul);
        // Monotone Hermite: end slopes within 3× the secant.
        (uc, slope.min(3.0 * secant), ((1.0 - YC) * tail_rate).min(3.0 * secant))
    });
    let xmax = 2f32.powf(join.map_or(ul, |j| j.0)) * 64.0;
    let (u0, y0) = knots[0];
    let curve = |x: f32| -> f32 {
        if x <= 0.0 {
            return 0.0;
        }
        let u = x.log2();
        if u <= u0 {
            return y0 * x / 2f32.powf(u0); // straight to black
        }
        let k = knots.partition_point(|p| p.0 < u);
        if k < knots.len() {
            let (a, b) = (knots[k - 1], knots[k]);
            return a.1 + (b.1 - a.1) * ((u - a.0) / (b.0 - a.0).max(1e-6));
        }
        match join {
            Some((uc, s0, s1)) if u < uc => {
                let hgt = uc - ul;
                let t = (u - ul) / hgt;
                let (t2, t3) = (t * t, t * t * t);
                (2.0 * t3 - 3.0 * t2 + 1.0) * yl + (t3 - 2.0 * t2 + t) * hgt * s0 + (-2.0 * t3 + 3.0 * t2) * YC + (t3 - t2) * hgt * s1
            }
            Some((uc, _, s1)) => 1.0 - (1.0 - YC) * (-(s1 / (1.0 - YC)) * (u - uc)).exp(),
            None => {
                let room = (1.0 - yl).max(1e-3);
                1.0 - room * (-(slope / room) * (u - ul)).exp()
            }
        }
    };
    let lut: Vec<f32> = (0..LUT)
        .into_par_iter()
        .map(|i| {
            let t = i as f32 / (LUT - 1) as f32;
            curve(xmax * t * t).clamp(0.0, 1.0)
        })
        .collect();
    Some(Model { m: *m, xmax, lut, cube: vec![], fit_de: 0.0, fit_de00: 0.0 })
}

/// The cube of what the matrix and curve leave over (see [`Model::cube`]).
fn fit_cube(samples: &[Sample], model: &Model) -> Vec<[f32; 3]> {
    let s = (CUBE - 1) as f32;
    let mut acc = vec![([0f32; 3], 0f32); CUBE * CUBE * CUBE];
    let bases: Vec<[f32; 3]> = samples.par_iter().map(|smp| model.base(smp.rgb)).collect();
    for (smp, d) in samples.iter().zip(bases) {
        let r = [0, 1, 2].map(|c| smp.jpg[c] - d[c]);
        let f = d.map(|v| (v.clamp(0.0, 1.0) * s).min(s - 1e-4));
        let i = f.map(|v| v as usize);
        let t = [f[0] - i[0] as f32, f[1] - i[1] as f32, f[2] - i[2] as f32];
        for corner in &CORNERS {
            let w = smp.w
                * (if corner[0] == 1 { t[0] } else { 1.0 - t[0] })
                * (if corner[1] == 1 { t[1] } else { 1.0 - t[1] })
                * (if corner[2] == 1 { t[2] } else { 1.0 - t[2] });
            let n = &mut acc[((i[0] + corner[0]) * CUBE + i[1] + corner[1]) * CUBE + i[2] + corner[2]];
            for c in 0..3 {
                n.0[c] += w * r[c];
            }
            n.1 += w;
        }
    }
    acc.iter().map(|(sum, w)| sum.map(|v| v / (w + SHRINK))).collect()
}

/// The matrix for a fixed curve: each row by weighted least squares on the scene-linear values the
/// curve gives the JPEG (relative error, so shadows count), held towards `prior`.
fn fit_matrix(samples: &[Sample], model: &Model, m: &[[f32; 3]; 3], prior: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = *m;
    // The curve's inverse of every sample's JPEG values (a search of the table each), in parallel.
    let inv: Vec<[f32; 3]> =
        samples.par_iter().map(|s| s.jpg.map(|y| if (0.03..0.96).contains(&y) { model.inverse(y) } else { 0.0 })).collect();
    for c in 0..3 {
        let mut a = [[0f64; 3]; 3];
        let mut b = [0f64; 3];
        let mut wsum = 0f64;
        for (s, inv) in samples.iter().zip(&inv) {
            let y = s.jpg[c];
            if !(0.03..0.96).contains(&y) {
                continue;
            }
            let t = inv[c] as f64;
            let rel = 1.0 / (t + 1e-4 * model.xmax as f64).powi(2);
            let w = s.w as f64 * rel;
            let r = s.rgb.map(|v| v as f64);
            for i in 0..3 {
                for j in 0..3 {
                    a[i][j] += w * r[i] * r[j];
                }
                b[i] += w * r[i] * t;
            }
            wsum += w;
        }
        if wsum <= 0.0 {
            continue;
        }
        // Ridge towards the prior, scaled to the data.
        let lam = 1e-3 * (a[0][0] + a[1][1] + a[2][2]) / 3.0;
        for i in 0..3 {
            a[i][i] += lam;
            b[i] += lam * prior[c][i] as f64;
        }
        if let Some(row) = solve3(a, b)
            && row.iter().all(|v| v.is_finite())
        {
            out[c] = row.map(|v| v as f32);
        }
    }
    out
}

fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&a);
    if d.abs() < 1e-30 {
        return None;
    }
    let mut x = [0f64; 3];
    for (i, xi) in x.iter_mut().enumerate() {
        let mut m = a;
        for r in 0..3 {
            m[r][i] = b[r];
        }
        *xi = det(&m) / d;
    }
    Some(x)
}

// ---------- colour difference (also used by the measurements in examples/rawdev.rs) ----------

fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// CIE L*a*b* (D65) of a display sRGB colour (0…1).
pub fn lab(p: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = p.map(|v| srgb_to_lin(v.clamp(0.0, 1.0)));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

pub fn delta_e76(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// CIEDE2000.
pub fn delta_e2000(l1: [f32; 3], l2: [f32; 3]) -> f32 {
    let (l1, a1, b1) = (l1[0] as f64, l1[1] as f64, l1[2] as f64);
    let (l2, a2, b2) = (l2[0] as f64, l2[1] as f64, l2[2] as f64);
    let c1 = a1.hypot(b1);
    let c2 = a2.hypot(b2);
    let cm = (c1 + c2) / 2.0;
    let g = 0.5 * (1.0 - (cm.powi(7) / (cm.powi(7) + 25f64.powi(7))).sqrt());
    let (a1p, a2p) = (a1 * (1.0 + g), a2 * (1.0 + g));
    let (c1p, c2p) = (a1p.hypot(b1), a2p.hypot(b2));
    let hp = |b: f64, a: f64| {
        let h = b.atan2(a).to_degrees();
        if h < 0.0 { h + 360.0 } else { h }
    };
    let (h1p, h2p) = (hp(b1, a1p), hp(b2, a2p));
    let dl = l2 - l1;
    let dc = c2p - c1p;
    let mut dh = h2p - h1p;
    if c1p * c2p != 0.0 {
        if dh > 180.0 {
            dh -= 360.0;
        } else if dh < -180.0 {
            dh += 360.0;
        }
    } else {
        dh = 0.0;
    }
    let dhh = 2.0 * (c1p * c2p).sqrt() * (dh.to_radians() / 2.0).sin();
    let lm = (l1 + l2) / 2.0;
    let cmp = (c1p + c2p) / 2.0;
    let hm = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (hm - 30.0).to_radians().cos() + 0.24 * (2.0 * hm).to_radians().cos() + 0.32 * (3.0 * hm + 6.0).to_radians().cos()
        - 0.20 * (4.0 * hm - 63.0).to_radians().cos();
    let sl = 1.0 + 0.015 * (lm - 50.0).powi(2) / (20.0 + (lm - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cmp;
    let sh = 1.0 + 0.015 * cmp * t;
    let dtheta = 30.0 * (-((hm - 275.0) / 25.0).powi(2)).exp();
    let rc = 2.0 * (cmp.powi(7) / (cmp.powi(7) + 25f64.powi(7))).sqrt();
    let rt = -(2.0 * dtheta.to_radians()).sin() * rc;
    (((dl / sl).powi(2) + (dc / sc).powi(2) + (dhh / sh).powi(2) + rt * (dc / sc) * (dhh / sh)).sqrt()) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srgb(v: f32) -> f32 {
        if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    }

    /// A camera that renders with a known matrix and an S-shaped curve is recovered: the fit's
    /// pictures match within a fraction of a ΔE, clipped highlights included.
    #[test]
    fn a_known_rendering_is_recovered() {
        let (w, h) = (160, 120);
        let cam = [[1.25f32, -0.2, -0.05], [-0.1, 1.2, -0.1], [0.0, -0.25, 1.25]];
        let tone = |x: f32| srgb((x * 1.6 / (1.0 + x * 0.6)).min(1.0));
        let mut lin = vec![0f32; w * h * 3];
        let mut jpg = vec![0f32; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                // Smooth gradients over every hue and five stops of exposure.
                let e = 2f32.powf(x as f32 / w as f32 * 6.0 - 5.0);
                let hue = y as f32 / h as f32 * std::f32::consts::TAU;
                let p = [1.0 + 0.6 * hue.cos(), 1.0 + 0.6 * (hue + 2.1).cos(), 1.0 + 0.6 * (hue + 4.2).cos()].map(|v| v * e);
                let i = (y * w + x) * 3;
                lin[i..i + 3].copy_from_slice(&p);
                let r = mul(&cam, p);
                for c in 0..3 {
                    jpg[i + c] = tone(r[c].max(0.0));
                }
            }
        }
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let m = fit(&lin, &jpg, w, h, identity).unwrap();
        assert!(m.fit_de < 1.0, "fit ΔE {}", m.fit_de);
        // Every pixel, not only the fitted centre.
        let mut worst = 0f32;
        for i in (0..lin.len()).step_by(3) {
            let got = m.apply([lin[i], lin[i + 1], lin[i + 2]]);
            if jpg[i..i + 3].iter().all(|&v| v < 0.98 && v > 0.05) {
                worst = worst.max(delta_e76(lab(got), lab([jpg[i], jpg[i + 1], jpg[i + 2]])));
            }
        }
        assert!(worst < 4.0, "worst ΔE {worst}");
    }

    #[test]
    fn a_model_round_trips_through_bytes() {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let (w, h) = (64, 48);
        let lin: Vec<f32> = (0..w * h * 3).map(|i| ((i % 97) as f32 / 97.0).powi(2) + 0.001).collect();
        let jpg: Vec<f32> = lin.iter().map(|&v| srgb(v * 0.8)).collect();
        let m = fit(&lin, &jpg, w, h, identity).unwrap();
        let back = Model::from_bytes(&m.to_bytes()).unwrap();
        assert_eq!((back.m, back.xmax, &back.lut, &back.cube, back.fit_de), (m.m, m.xmax, &m.lut, &m.cube, m.fit_de));
        assert!(Model::from_bytes(&m.to_bytes()[..100]).is_none());
    }

    #[test]
    fn delta_e2000_matches_sharmas_reference_pairs() {
        // Sharma, Wu, Dalal (2005), pairs 1 and 17.
        let d = delta_e2000([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485]);
        assert!((d - 2.0425).abs() < 1e-3, "{d}");
        let d = delta_e2000([50.0, 2.5, 0.0], [73.0, 25.0, -18.0]);
        assert!((d - 27.1492).abs() < 1e-3, "{d}");
    }
}
