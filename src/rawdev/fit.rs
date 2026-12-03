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
    /// Where the fitted curve ends and its shoulder starts (scene-linear, after the matrix): the
    /// camera starts clipping above it. Coloured lights above it keep their colour ([`Model::apply`]).
    /// 0: no shoulder handling.
    pub knee: f32,
    /// The camera's white point in the same units (where half its values clip; the knee when the
    /// frame has none): coloured lights whiten above it.
    pub white: f32,
}

/// The raw's own clipping: a pixel whose smallest white-balanced channel reaches this (of the
/// sensor's white, 1) starts going back to the per-channel rendering's white, fully at
/// [`RAW_CLIPPED`] (clipped in every channel: no colour left to keep).
const RAW_CLIPPING: f32 = 0.5;
const RAW_CLIPPED: f32 = 1.0;
/// A coloured light whitens as its middle raw channel goes from this (of the sensor's white) to
/// clipping.
const CORE_FROM: f32 = 0.25;
/// A coloured light the raw holds whitens only this many stops past the camera's white point, over
/// [`WHITEN_STOPS`] (where the raw itself clips, it whitens with that: `trail_weight`).
const WHITEN_FROM: f32 = 2.0;
const WHITEN_STOPS: f32 = 3.0;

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

    /// Display sRGB (0…1) of one scene-linear pixel (as the sensor gave it: [`Model::apply_raw`]).
    #[inline]
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        self.apply_raw(p, raw_range(p))
    }

    /// [`Model::apply`] with the raw's smallest and middle channels given (`raw`, of the
    /// white-balanced sensor's white, before any vignetting gain: where the sensor clipped): below
    /// the knee the fitted per-channel mapping (curve + cube); above it [`Model::trail`], which keeps
    /// the raw's colour where the camera clipped a coloured light
    /// to white; back to the per-channel white where the raw itself clipped in every channel.
    #[inline]
    pub fn apply_raw(&self, p: [f32; 3], raw: [f32; 2]) -> [f32; 3] {
        let x = mul(&self.m, p);
        let d = x.map(|v| self.curve(v));
        self.finish(x, d, raw)
    }

    /// The cube's residual on the curve's values `d`, then the shoulder's colour (see `apply_raw`).
    #[inline]
    fn finish(&self, x: [f32; 3], d: [f32; 3], raw: [f32; 2]) -> [f32; 3] {
        let d = self.cubed(d);
        let w = self.trail_weight(x, raw[0]);
        if w <= 0.0 {
            return d;
        }
        let t = self.trail(x, raw[1]);
        [0, 1, 2].map(|c| d[c] + (t[c] - d[c]) * w)
    }

    /// The cube's residual added to the curve's values.
    #[inline]
    fn cubed(&self, d: [f32; 3]) -> [f32; 3] {
        if self.cube.is_empty() {
            return d;
        }
        let r = self.residual(d);
        [0, 1, 2].map(|c| (d[c] + r[c]).clamp(0.0, 1.0))
    }

    /// How much of [`Model::trail`] a pixel takes: all of it above the knee (where the two meet
    /// exactly), none below; going back to the per-channel white where the raw clipped in every
    /// channel (`floor`: its smallest channel, of the white-balanced sensor's white).
    #[inline]
    fn trail_weight(&self, x: [f32; 3], floor: f32) -> f32 {
        let mx = x[0].max(x[1]).max(x[2]);
        if self.knee <= 0.0 || mx.is_nan() || mx <= self.knee {
            return 0.0;
        }
        let t = ((floor - RAW_CLIPPING) / (RAW_CLIPPED - RAW_CLIPPING)).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// The shoulder keeping colour: the pixel is rendered as the fitted mapping renders it exposed
    /// down to the knee (its brightest channel at the knee: the camera's own rendering of that colour,
    /// unclipped), then brightened in linear light so its brightest channel follows the curve. So
    /// above the knee hue and saturation stay those at the knee (equal there to the per-channel
    /// mapping: no seam), a light grows brighter towards its core, and nothing leaves sRGB. It whitens,
    /// by mixing towards the grey of its brightest channel (which keeps the hue), as the raw's middle
    /// channel (`mid`) nears the sensor's clipping (from [`CORE_FROM`] to clipping: one channel
    /// clipped still leaves a colour, two leave none, so the core of a light reads as its brightest
    /// part, white), and well past the camera's white point ([`WHITEN_FROM`], over [`WHITEN_STOPS`]).
    fn trail(&self, x: [f32; 3], mid: f32) -> [f32; 3] {
        let mx = x[0].max(x[1]).max(x[2]);
        let s = self.knee / mx;
        let at_knee = self.cubed(x.map(|v| self.curve(v * s))).map(srgb_to_linear);
        let gain = srgb_to_linear(self.curve(mx)) / srgb_to_linear(self.curve(self.knee)).max(1e-6);
        let lin = at_knee.map(|v| v * gain);
        let top = lin[0].max(lin[1]).max(lin[2]);
        let smooth = |t: f32| {
            let t = t.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let mut w = smooth((mid.max(1e-6) / CORE_FROM).log2() / -CORE_FROM.log2());
        if self.white > 0.0 && mx > self.white {
            w = w.max(smooth(((mx / self.white).log2() - WHITEN_FROM) / WHITEN_STOPS));
        }
        lin.map(|v| linear_to_srgb((v + (top - v) * w).clamp(0.0, 1.0)))
    }

    /// [`Model::apply_raw`] over many pixels (`raw`: each one's [`raw_range`]), in place: the same arithmetic in the same order (so the
    /// same results to the bit), staged so the matrix, the division and the square root run as
    /// vector loops and only the table reads are per pixel.
    pub fn apply_many(&self, px: &mut [[f32; 3]], raw: &[[f32; 2]]) {
        const CHUNK: usize = 256;
        let m = &self.m;
        let k = (LUT - 1) as f32;
        let mut x = [[0f32; CHUNK]; 3];
        let mut f = [[0f32; CHUNK]; 3];
        for (ps, pk) in px.chunks_mut(CHUNK).zip(raw.chunks(CHUNK)) {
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
                *p = self.finish([x[0][j], x[1][j], x[2][j]], d, pk[j]);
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

    /// The HDR rendition's brightness over the SDR one (ADR 0029) for a pixel whose brightest channel
    /// after the matrix is `mx`: 1 up to the knee (where the camera starts clipping, the two renditions
    /// are the same), above it what the shoulder squeezed under white given back as light above white.
    /// From the knee, display stops follow scene stops: the curve's own slope at the knee, easing to one
    /// display stop per scene stop over [`HDR_EASE`] stops, then a soft limit at [`HDR_STOPS`] above SDR
    /// white (`tanh` in log space). Its colour is the shoulder's (hue at the knee, whitening as the
    /// sensor clips), so one gain per pixel carries it.
    pub fn hdr_gain(&self, mx: f32) -> f32 {
        if self.knee <= 0.0 || mx.is_nan() || mx <= self.knee {
            return 1.0;
        }
        let sdr = srgb_to_linear(self.curve(mx)).max(1e-6);
        (self.hdr_linear(mx) / sdr).max(1.0)
    }

    /// The HDR rendition's linear display value (SDR white = 1) at brightest channel `mx` ≥ the knee.
    fn hdr_linear(&self, mx: f32) -> f32 {
        let lk = srgb_to_linear(self.curve(self.knee)).max(1e-4);
        // The curve's slope at the knee in display stops per scene stop, over the last eighth of a stop.
        let below = srgb_to_linear(self.curve(self.knee * 2f32.powf(-0.125))).max(1e-6);
        let slope = ((lk / below).log2() / 0.125).clamp(0.2, 1.0);
        let u = (mx / self.knee).log2();
        let stops = u - (1.0 - slope) * HDR_EASE * (1.0 - (-u / HDR_EASE).exp());
        let room = (HDR_STOPS - lk.log2()).max(0.1);
        lk * 2f32.powf(room * (stops / room).tanh())
    }

    /// [`Model::hdr_gain`] over the brightest channel's range as a table (`gain_lut`), for the develop's rows.
    pub fn hdr_table(&self) -> HdrTable {
        let top = self.white.max(self.knee) * 2f32.powf(HDR_TABLE_STOPS);
        let lo = self.knee.max(1e-6);
        let n = HDR_TABLE;
        let gain = (0..n)
            .map(|i| {
                let mx = lo * (top / lo).powf(i as f32 / (n - 1) as f32);
                self.hdr_gain(mx)
            })
            .collect();
        HdrTable { lo, top, gain }
    }
}

/// How far above SDR white the HDR rendition's highlights may go (stops), approached softly.
pub const HDR_STOPS: f32 = 2.5;
/// Over how many scene stops above the knee the HDR curve eases from the camera's slope to one.
const HDR_EASE: f32 = 0.5;
/// The table's reach above the camera's white point (stops; brighter pixels take its last entry).
const HDR_TABLE_STOPS: f32 = 6.0;
const HDR_TABLE: usize = 1024;

/// [`Model::hdr_gain`] tabulated in log steps from the knee (`lo`) to `top`.
pub struct HdrTable {
    lo: f32,
    top: f32,
    gain: Vec<f32>,
}

impl HdrTable {
    #[inline]
    pub fn gain(&self, mx: f32) -> f32 {
        if mx.is_nan() || mx <= self.lo {
            return 1.0;
        }
        let n = (self.gain.len() - 1) as f32;
        let f = ((mx / self.lo).ln() / (self.top / self.lo).ln() * n).clamp(0.0, n);
        let i = (f as usize).min(self.gain.len() - 2);
        self.gain[i] + (self.gain[i + 1] - self.gain[i]) * (f - i as f32)
    }
}

use rayon::prelude::*;

const CORNERS: [[usize; 3]; 8] = [[0, 0, 0], [0, 0, 1], [0, 1, 0], [0, 1, 1], [1, 0, 0], [1, 0, 1], [1, 1, 0], [1, 1, 1]];

impl Model {
    /// The model as bytes for the per-photo cache (`rawdev`): little-endian floats behind a tag.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = b"SRDM2\0".to_vec();
        let mut put = |v: f32| b.extend_from_slice(&v.to_le_bytes());
        self.m.iter().flatten().for_each(|&v| put(v));
        put(self.xmax);
        put(self.fit_de);
        put(self.fit_de00);
        put(self.knee);
        put(self.white);
        put(self.lut.len() as f32);
        self.lut.iter().for_each(|&v| put(v));
        put(self.cube.len() as f32);
        self.cube.iter().flatten().for_each(|&v| put(v));
        b
    }

    /// [`Model::to_bytes`] read back; None for anything else (another version, a damaged file).
    pub fn from_bytes(b: &[u8]) -> Option<Model> {
        let body = b.strip_prefix(b"SRDM2\0")?;
        let f: Vec<f32> = body.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        let mut it = f.into_iter();
        let mut next = || it.next();
        let mut m = [[0f32; 3]; 3];
        for v in m.iter_mut().flatten() {
            *v = next()?;
        }
        let (xmax, fit_de, fit_de00, knee, white) = (next()?, next()?, next()?, next()?, next()?);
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
        (all && xmax > 0.0 && knee.is_finite() && knee >= 0.0 && white.is_finite() && white >= 0.0 && next().is_none()).then_some(Model {
            m,
            xmax,
            lut,
            cube,
            fit_de,
            fit_de00,
            knee,
            white,
        })
    }
}

struct Sample {
    rgb: [f32; 3],
    jpg: [f32; 3],
    w: f32,
}

fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// The smallest and the middle channel of a raw pixel (what's left of its colour as channels clip).
pub fn raw_range(p: [f32; 3]) -> [f32; 2] {
    let (lo, hi) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
    [lo, p[0] + p[1] + p[2] - lo - hi]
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
    // Per sample in parallel, summed in order (the same sums as one pass). The camera match itself
    // (curve and cube): the shoulder's kept colour departs from the camera's clip on purpose.
    let des: Vec<(f32, f32)> = samples
        .par_iter()
        .map(|s| {
            let (a, b) = (lab(model.cubed(model.base(s.rgb))), lab(s.jpg));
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
    Some(Model {
        m: *m,
        xmax,
        lut,
        cube: vec![],
        fit_de: 0.0,
        fit_de00: 0.0,
        knee: 2f32.powf(ul),
        white: 2f32.powf(join.map_or(ul, |j| j.0)),
    })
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

    /// The HDR gain: 1 up to the knee, then rising with the light and never falling, eased into the
    /// headroom (`HDR_STOPS` above SDR white at most); the table says what the function does.
    #[test]
    fn the_hdr_gain_rises_past_the_knee_and_stays_in_its_room() {
        let m = Model {
            m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            xmax: 4.0,
            lut: (0..LUT)
                .map(|i| {
                    let x = 4.0 * (i as f32 / (LUT - 1) as f32).powi(2);
                    srgb((x * 1.6 / (1.0 + x * 0.6)).min(1.0))
                })
                .collect(),
            cube: vec![],
            fit_de: 0.0,
            fit_de00: 0.0,
            knee: 0.6,
            white: 1.0,
        };
        assert_eq!(m.hdr_gain(0.3), 1.0);
        assert_eq!(m.hdr_gain(0.6), 1.0);
        assert_eq!(m.hdr_gain(f32::NAN), 1.0);
        assert_eq!(Model { knee: 0.0, ..m.clone() }.hdr_gain(5.0), 1.0, "no knee, no HDR");
        let table = m.hdr_table();
        let mut last = 1.0;
        for i in 0..400 {
            let mx = 0.6 * 2f32.powf(i as f32 / 40.0);
            let g = m.hdr_gain(mx);
            assert!(g >= last - 1e-4, "monotone at {mx}: {g} after {last}");
            let sdr = srgb_to_linear(m.curve(mx)).max(1e-6);
            assert!(g * sdr <= HDR_STOPS.exp2() * 1.001, "within the room at {mx}: {}", g * sdr);
            // The table spans the knee to white·2^HDR_TABLE_STOPS (past a clipped sensor), then holds.
            if mx <= m.white * HDR_TABLE_STOPS.exp2() {
                assert!((table.gain(mx) - g).abs() / g < 0.02, "the table at {mx}: {} vs {g}", table.gain(mx));
            } else {
                assert!(table.gain(mx) <= g + 1e-4, "past the table it holds its top");
            }
            last = g;
        }
        assert!(last > 3.0, "eight stops past the knee use most of the room: {last}");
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
        // Every pixel, not only the fitted centre: the camera match itself (above its knee `apply`
        // keeps colour the camera clipped, on purpose).
        let mut worst = 0f32;
        for i in (0..lin.len()).step_by(3) {
            let got = m.cubed(m.base([lin[i], lin[i + 1], lin[i + 2]]));
            if jpg[i..i + 3].iter().all(|&v| v < 0.98 && v > 0.05) {
                worst = worst.max(delta_e76(lab(got), lab([jpg[i], jpg[i + 1], jpg[i + 2]])));
            }
        }
        assert!(worst < 4.0, "worst ΔE {worst}");
    }

    /// A camera that clips at a scene value of 1 (its curve reaches white there), fitted.
    fn clipping_camera() -> Model {
        let (w, h) = (160, 120);
        let tone = |x: f32| srgb((x * 1.6 / (1.0 + x * 0.6)).min(1.0));
        let mut lin = vec![0f32; w * h * 3];
        let mut jpg = vec![0f32; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let e = 2f32.powf(x as f32 / w as f32 * 7.0 - 5.0);
                let hue = y as f32 / h as f32 * std::f32::consts::TAU;
                let p = [1.0 + 0.6 * hue.cos(), 1.0 + 0.6 * (hue + 2.1).cos(), 1.0 + 0.6 * (hue + 4.2).cos()].map(|v| v * e * 0.4);
                let i = (y * w + x) * 3;
                lin[i..i + 3].copy_from_slice(&p);
                for c in 0..3 {
                    jpg[i + c] = tone(p[c]);
                }
            }
        }
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let m = fit(&lin, &jpg, w, h, identity).unwrap();
        assert!(m.knee > 0.0 && m.knee < 1.5, "knee {}", m.knee);
        m
    }

    /// Hue (degrees) and value of a display colour (HSV).
    fn hue_value(p: [f32; 3]) -> (f32, f32) {
        let (mx, mn) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        let d = mx - mn;
        let h = if d <= 0.0 {
            0.0
        } else if mx == p[0] {
            60.0 * ((p[1] - p[2]) / d).rem_euclid(6.0)
        } else if mx == p[1] {
            60.0 * ((p[2] - p[0]) / d + 2.0)
        } else {
            60.0 * ((p[0] - p[1]) / d + 4.0)
        };
        (h, mx)
    }

    /// A saturated purple light the camera clipped to white, unclipped in the raw, keeps its hue (as
    /// the fitted mapping renders it at the knee) all the way up, grows brighter towards its core, and
    /// stays clearly purple stops above the knee, where the per-channel shoulder bleached it.
    #[test]
    fn a_clipped_coloured_light_keeps_its_colour() {
        let m = clipping_camera();
        let purple = [0.55f32, 0.08, 0.8];
        let at = |stops: f32| {
            let p = purple.map(|v| v * m.knee * 2f32.powf(stops) / 0.8);
            m.apply_raw(p, [0.02, 0.1]).map(srgb_to_linear)
        };
        let want = hue_value(at(0.0)).0;
        let (mut last, mut old_sat) = (0f32, 1f32);
        for k in 0..=48 {
            // From two stops under the knee to six over it; the raw's green far from clipping.
            let stops = k as f32 / 48.0 * 8.0 - 2.0;
            let lin = at(stops);
            let y = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
            assert!(y + 1e-5 >= last, "brighter towards the core: {y} after {last} at {stops:+.2} stops");
            last = y;
            let (h, v) = hue_value(lin);
            let sat = 1.0 - lin[0].min(lin[1]).min(lin[2]) / v;
            if (0.0..=3.0).contains(&stops) {
                let dh = (h - want + 180.0).rem_euclid(360.0) - 180.0;
                assert!(dh.abs() < 5.0, "hue {h} vs {want} at {stops:+.2} stops ({lin:?})");
                assert!(sat > 0.6, "stays purple, not white, at {stops:+.2} stops: {lin:?}");
            }
            if stops == 3.0 {
                // The per-channel shoulder had all but bleached it there.
                let p = purple.map(|v| v * m.knee * 8.0 / 0.8);
                let old = m.cubed(m.base(p)).map(srgb_to_linear);
                old_sat = 1.0 - old[0].min(old[1]).min(old[2]) / old[0].max(old[1]).max(old[2]);
                assert!(sat > old_sat + 0.3, "{sat} vs the old {old_sat}");
            }
        }
        assert!(old_sat < 0.5);
    }

    /// Where the raw itself clipped (every channel at the sensor's white), white stays neutral.
    #[test]
    fn a_light_the_raw_clipped_stays_white() {
        let m = clipping_camera();
        for p in [[1.0f32, 1.0, 1.0], [1.0, 0.99, 1.0]] {
            let got = m.apply_raw(p.map(|v| v * 3.0), [1.0, 1.0]);
            assert!(got.iter().all(|&v| v > 0.95) && got[0].max(got[1]).max(got[2]) - got[0].min(got[1]).min(got[2]) < 0.02, "{got:?}");
        }
    }

    /// Below the knee (skin, mid-tones, shadows) nothing changes: the per-channel mapping exactly.
    #[test]
    fn below_the_knee_nothing_changes() {
        let m = clipping_camera();
        for i in 0..2000 {
            let a = (i as f32 * 0.618_034).fract();
            let b = (i as f32 * 0.414_213).fract();
            let p = [0.2 + 0.6 * a, 0.2 + 0.5 * b, 0.15 + 0.4 * a * b].map(|v| v * m.knee * 0.9);
            let x = mul(&m.m, p);
            if x.iter().any(|&v| v > m.knee) {
                continue;
            }
            let old = m.cubed(m.base(p));
            let de = delta_e76(lab(m.apply(p)), lab(old));
            assert!(de < 0.5, "{p:?}: ΔE {de}");
            assert_eq!(m.apply(p), old);
        }
    }

    #[test]
    fn a_model_round_trips_through_bytes() {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let (w, h) = (64, 48);
        let lin: Vec<f32> = (0..w * h * 3).map(|i| ((i % 97) as f32 / 97.0).powi(2) + 0.001).collect();
        let jpg: Vec<f32> = lin.iter().map(|&v| srgb(v * 0.8)).collect();
        let m = fit(&lin, &jpg, w, h, identity).unwrap();
        let back = Model::from_bytes(&m.to_bytes()).unwrap();
        assert_eq!(
            (back.m, back.xmax, &back.lut, &back.cube, back.fit_de, back.knee, back.white),
            (m.m, m.xmax, &m.lut, &m.cube, m.fit_de, m.knee, m.white)
        );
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
