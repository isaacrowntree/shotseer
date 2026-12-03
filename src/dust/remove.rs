//! Taking dust out of a photo: a speck is a multiplication of linear light by
//! `T(ρ) = exp(−a·P(ρ))` (`P` = [`super::profile`], `a = −ln(1 − depth)`), so dividing by `T`
//! gives back exactly what was behind it, texture included, wherever the light got through.
//! Where too little did (an opaque speck, a hair: `T` < ½ in the core), the core is healed
//! instead: a source patch nearby, matched in colour and gradient over a ring around the
//! speck and feathered in.
//!
//! The same maths runs in the WebGL preview (`src/develop/gpu/shaders/spots.wgsl`):
//! keep the two identical (`tests::reference_pixels` pins values the TS check also asserts).
//! Spots are stored in sensor coordinates (unoriented, like Lightroom's `crs:RetouchAreas`) and
//! placed on the upright image being rendered with the photo's EXIF orientation.

use image::RgbImage;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// One dust spot to take out, in sensor coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Spot {
    /// Centre, fractions of the sensor's width and height (unoriented frame).
    pub x: f32,
    pub y: f32,
    /// Radius where it takes half its depth, fraction of the long edge.
    pub r: f32,
    /// Edge hardness of the profile: 1 Gaussian, higher a flatter disc.
    pub hard: f32,
    /// Share of light taken at the centre (0…0.98).
    pub depth: f32,
    /// Heal the core from a nearby patch (opaque specks, hairs), or divide only.
    pub heal: Option<Heal>,
    /// Placed by "Remove dust" (replaced when it runs again), not by hand.
    pub auto: bool,
}

impl Default for Spot {
    fn default() -> Spot {
        Spot { x: 0.5, y: 0.5, r: 0.005, hard: 1.0, depth: 0.0, heal: None, auto: false }
    }
}

/// The healed core: where the source patch is and how it is matched to the target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Heal {
    /// Source offset from the centre, fractions of the long edge (sensor axes).
    pub dx: f32,
    pub dy: f32,
    /// Healed out to `reach` radii, feathered to 1.5 × `reach`.
    pub reach: f32,
    /// Per channel (R, G, B) log gain from source to target at the centre…
    pub gain: [f32; 3],
    /// …and its slope per radius along the sensor's x and y (a sky gradient).
    pub grad: [f32; 2],
    /// The source was dragged there by hand (a hand spot's): it stays put when the spot moves,
    /// instead of being chosen again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub fixed: bool,
}

/// Most spots an edit keeps (the preview uploads them as a texture).
pub const MAX_SPOTS: usize = 256;

impl Spot {
    /// A spot placed by hand at sensor fractions (`x`, `y`) with radius `r` (of the long edge): it
    /// divides nothing (depth 0) and heals its whole disc from a source ([`find_source`]), so it
    /// takes out whatever is there, a speck "Remove dust" missed or anything else small.
    pub fn hand(x: f32, y: f32, r: f32) -> Spot {
        Spot { x, y, r, hard: 1.0, depth: 0.0, heal: None, auto: false }
    }

    /// Every value in range; `None` for a spot that isn't a spot (NaN position or radius).
    pub fn sanitize(&self) -> Option<Spot> {
        let f = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        if !(self.x.is_finite() && self.y.is_finite() && self.r.is_finite() && self.r > 0.0) {
            return None;
        }
        let heal = self.heal.and_then(|h| {
            let h = Heal {
                dx: f(h.dx, -0.5, 0.5, 0.0),
                dy: f(h.dy, -0.5, 0.5, 0.0),
                reach: f(h.reach, 0.0, 4.0, 0.0),
                gain: h.gain.map(|g| f(g, -2.0, 2.0, 0.0)),
                grad: h.grad.map(|g| f(g, -2.0, 2.0, 0.0)),
                fixed: h.fixed,
            };
            (h.reach > 0.0 && (h.dx != 0.0 || h.dy != 0.0)).then_some(h)
        });
        Some(Spot {
            x: self.x.clamp(0.0, 1.0),
            y: self.y.clamp(0.0, 1.0),
            r: self.r.clamp(1e-4, 0.1),
            hard: f(self.hard, 0.5, 6.0, 1.0),
            depth: f(self.depth, 0.0, 0.98, 0.0),
            heal,
            auto: self.auto,
        })
    }
}

/// A vector on the sensor → the same vector on the upright photo (the linear part of `to_upright`).
pub fn vec_upright(vx: f32, vy: f32, orientation: u16) -> (f32, f32) {
    match orientation {
        2 => (-vx, vy),
        3 => (-vx, -vy),
        4 => (vx, -vy),
        5 => (vy, vx),
        6 => (-vy, vx),
        7 => (-vy, -vx),
        8 => (vy, -vx),
        _ => (vx, vy),
    }
}

/// A spot placed on a `w`×`h` upright image: pixel units, pixel centres at `i + 0.5`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
    /// Log darkening at the centre, `−ln(1 − depth)`.
    pub a: f32,
    pub hard: f32,
    /// Division stops where it changes less than 0.1 % (radii).
    pub rc: f32,
    /// Heal reach (radii; 0 = none), source offset (px), log gains, slope per radius (upright axes).
    pub reach: f32,
    pub off: [f32; 2],
    pub gain: [f32; 3],
    pub grad: [f32; 2],
}

/// Radii within which `a·P(ρ)` is at least 1e-3.
pub fn cutoff(a: f32, hard: f32) -> f32 {
    let t = (1000.0 * a).ln();
    if t <= 0.0 { 0.0 } else { (t / std::f32::consts::LN_2).powf(1.0 / (2.0 * hard)) }
}

pub fn place(s: &Spot, w: usize, h: usize, orientation: u16) -> Placed {
    let (ux, uy) = super::to_upright(s.x, s.y, orientation);
    let long = w.max(h) as f32;
    let r = (s.r * long).max(0.25);
    let a = -(1.0 - s.depth).ln();
    let (mut reach, mut off, mut gain, mut grad) = (0.0, [0.0; 2], [0.0; 3], [0.0; 2]);
    if let Some(hl) = s.heal {
        let (ox, oy) = vec_upright(hl.dx * long, hl.dy * long, orientation);
        let (gx, gy) = vec_upright(hl.grad[0], hl.grad[1], orientation);
        (reach, off, gain, grad) = (hl.reach, [ox, oy], hl.gain, [gx, gy]);
    }
    Placed { cx: ux * w as f32, cy: uy * h as f32, r, a, hard: s.hard, rc: cutoff(a, s.hard), reach, off, gain, grad }
}

impl Placed {
    /// Radii this spot touches.
    fn extent(&self) -> f32 {
        self.rc.max(1.5 * self.reach)
    }
}

pub fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
pub fn lin_to_srgb(v: f32) -> f32 {
    let v = v.max(0.0);
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// A fixed per-pixel offset in −½…½ (integer hash), for dithered rounding.
fn dither(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65536.0 - 0.5
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Bilinear sample of the 8-bit sRGB values at pixel-centre coordinates (as a GPU's LINEAR filter
/// on an RGBA8 texture with clamp-to-edge), then to linear light.
fn sample_lin(img: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let px = |xx: i32, yy: i32| img.get_pixel(xx.clamp(0, w - 1) as u32, yy.clamp(0, h - 1) as u32).0;
    let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
    std::array::from_fn(|i| {
        let top = a[i] as f32 + (b[i] as f32 - a[i] as f32) * fx;
        let bot = c[i] as f32 + (d[i] as f32 - c[i] as f32) * fx;
        srgb_to_lin((top + (bot - top) * fy) / 255.0)
    })
}

/// The corrected linear colour at pixel-centre position (`px`, `py`), given the original colour
/// there (`lin`) and a sampler of the original image for heal sources. This is the per-pixel
/// formula the shader repeats.
pub fn correct(lin: [f32; 3], px: f32, py: f32, spots: &[Placed], src: impl Fn(f32, f32) -> [f32; 3]) -> [f32; 3] {
    let mut f = 1.0f32;
    for s in spots {
        let rho = (px - s.cx).hypot(py - s.cy) / s.r;
        if rho < s.rc {
            f *= (s.a * super::profile(rho, s.hard)).exp();
        }
    }
    let mut o = lin.map(|v| v * f);
    for s in spots.iter().filter(|s| s.reach > 0.0) {
        let (dx, dy) = (px - s.cx, py - s.cy);
        let rho = dx.hypot(dy) / s.r;
        if rho >= 1.5 * s.reach {
            continue;
        }
        let m = 1.0 - smoothstep(s.reach, 1.5 * s.reach, rho);
        let from = src(px + s.off[0], py + s.off[1]);
        let slope = (s.grad[0] * dx + s.grad[1] * dy) / s.r;
        for c in 0..3 {
            let healed = from[c] * (s.gain[c] + slope).exp();
            o[c] += (healed - o[c]) * m;
        }
    }
    o
}

/// Take the spots out of an upright image (in place), for a photo with EXIF `orientation`.
pub fn apply(img: &mut RgbImage, spots: &[Spot], orientation: u16) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if spots.is_empty() || w == 0 || h == 0 {
        return;
    }
    let placed: Vec<Placed> = spots.iter().filter_map(Spot::sanitize).map(|s| place(&s, w, h, orientation)).collect();
    // Each spot's box of pixels; rows are worked in parallel, reading the original only.
    let boxes: Vec<(usize, usize, usize, usize)> = placed
        .iter()
        .map(|s| {
            let e = s.extent() * s.r + 1.0;
            let lo = |c: f32, n: usize| ((c - e).floor().max(0.0) as usize).min(n);
            let hi = |c: f32, n: usize| ((c + e).ceil().max(0.0) as usize).min(n);
            (lo(s.cx, w), lo(s.cy, h), hi(s.cx, w), hi(s.cy, h))
        })
        .collect();
    let lut: Vec<f32> = (0..256).map(|v| srgb_to_lin(v as f32 / 255.0)).collect();
    let src = &*img;
    let rows: Vec<(usize, usize, Vec<u8>)> = (0..h)
        .into_par_iter()
        .filter_map(|y| {
            let here: Vec<usize> = (0..placed.len()).filter(|&i| boxes[i].1 <= y && y < boxes[i].3).collect();
            if here.is_empty() {
                return None;
            }
            let x0 = here.iter().map(|&i| boxes[i].0).min()?;
            let x1 = here.iter().map(|&i| boxes[i].2).max()?;
            let near: Vec<Placed> = here.iter().map(|&i| placed[i]).collect();
            let mut out = Vec::with_capacity((x1 - x0) * 3);
            for x in x0..x1 {
                let p = src.get_pixel(x as u32, y as u32).0;
                let o = correct(p.map(|v| lut[v as usize]), x as f32 + 0.5, y as f32 + 0.5, &near, |sx, sy| sample_lin(src, sx, sy));
                // Rounding back to 8 bits with a little dither: without it the gain, which
                // changes with the radius, rounds whole rings of pixels the same way (contours
                // a fifth of a level deep, visible in "Visualize spots").
                let d = dither(x as u32, y as u32);
                out.extend(o.map(|v| (lin_to_srgb(v).clamp(0.0, 1.0) * 255.0 + d).round().clamp(0.0, 255.0) as u8));
            }
            Some((y, x0, out))
        })
        .collect();
    let stride = w * 3;
    let raw: &mut [u8] = img;
    for (y, x0, out) in rows {
        raw[y * stride + x0 * 3..y * stride + x0 * 3 + out.len()].copy_from_slice(&out);
    }
}

// ---------- choosing a heal source ----------

/// Specks taking at least this share of the light at the centre are healed in their core: there
/// division would amplify the noise more than 2× (and an opaque one has nothing left to divide).
pub const HEAL_FROM: f32 = 0.5;
/// Log-luminance spread round a speck above which its surround counts as texture.
const TEXTURED: f32 = 0.05;
/// Nothing left to divide: healed even in texture.
const OPAQUE: f32 = 0.97;

/// Radii healed for a speck of log depth `a`: out to where it takes half the light, at least one
/// radius, with a little margin.
pub fn heal_reach(a: f32, hard: f32) -> f32 {
    let t = a / std::f32::consts::LN_2;
    let r = if t > 1.0 { t.log2().max(0.0).powf(1.0 / (2.0 * hard)) } else { 0.0 };
    r.max(1.0) * 1.15
}

/// [`solve3`] for the rest of the dust module.
pub(super) fn solve3_pub(m: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    solve3(m, b)
}

/// 3×3 linear solve (Cramer); `None` when singular.
fn solve3(m: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(m);
    if d.abs() < 1e-12 {
        return None;
    }
    Some(std::array::from_fn(|c| {
        let mut mc = m;
        for r in 0..3 {
            mc[r][c] = b[r];
        }
        det(mc) / d
    }))
}

/// A hand spot heals out to this many radii, feathered to 1.5 × that: the disc drawn on screen
/// (radius `r`) is where the feather ends.
pub const HAND_REACH: f32 = 2.0 / 3.0;

/// A spot's surround on an unoriented image, to match heal sources against.
struct Target<'a> {
    img: &'a RgbImage,
    w: usize,
    h: usize,
    p: Placed,
    rout: f32,
    /// The ring round the speck (radii from the centre along x and y, log colour with the speck's
    /// own darkening divided out) and the core's pixel offsets.
    ring: Vec<(f32, f32, [f32; 3])>,
    core: Vec<(i64, i64)>,
    cxi: i64,
    cyi: i64,
    lut: Vec<f32>,
    others: Vec<Placed>,
}

impl<'a> Target<'a> {
    /// The surround of spot `s` healed out to `reach` radii (the ring starts where the feather ends).
    fn new(img: &'a RgbImage, s: &Spot, others: &[Spot], reach: f32) -> Target<'a> {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let p = place(s, w, h, 1);
        let rin = 1.5 * reach * p.r;
        let rout = rin + (0.6 * rin).max(3.0);
        let others: Vec<Placed> = others.iter().filter(|o| **o != *s).filter_map(Spot::sanitize).map(|o| place(&o, w, h, 1)).collect();
        let lut: Vec<f32> = (0..256).map(|v| srgb_to_lin(v as f32 / 255.0).max(1e-4).ln()).collect();
        let (cxi, cyi) = (p.cx.floor() as i64, p.cy.floor() as i64);
        let mut t = Target { img, w, h, p, rout, ring: vec![], core: vec![], cxi, cyi, lut, others };
        let ro = rout.ceil() as i64;
        for dy in -ro..=ro {
            for dx in -ro..=ro {
                let (x, y) = (cxi + dx, cyi + dy);
                let (fx, fy) = (x as f32 + 0.5 - p.cx, y as f32 + 0.5 - p.cy);
                let d = fx.hypot(fy);
                if d < rin {
                    t.core.push((dx, dy));
                } else if d < rout
                    && let Some(v) = t.at(x, y)
                    && !t.near_other(x as f32 + 0.5, y as f32 + 0.5)
                {
                    let lift = p.a * super::profile(d / p.r, p.hard);
                    t.ring.push((fx / p.r, fy / p.r, v.map(|c| c + lift)));
                }
            }
        }
        t
    }

    fn at(&self, x: i64, y: i64) -> Option<[f32; 3]> {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return None;
        }
        Some(self.img.get_pixel(x as u32, y as u32).0.map(|v| self.lut[v as usize]))
    }

    fn near_other(&self, x: f32, y: f32) -> bool {
        self.others.iter().any(|o| (x - o.cx).hypot(y - o.cy) < o.r * o.rc.max(1.5) + 1.0)
    }

    /// The source pixel for ring sample `q` at offset (`ox`, `oy`).
    fn src(&self, q: &(f32, f32, [f32; 3]), ox: i64, oy: i64) -> Option<[f32; 3]> {
        let p = &self.p;
        self.at(
            self.cxi + ox + (q.0 * p.r + p.cx - self.cxi as f32 - 0.5).round() as i64,
            self.cyi + oy + (q.1 * p.r + p.cy - self.cyi as f32 - 0.5).round() as i64,
        )
    }

    /// Plane fit of the log ratio target / source over the ring (mean of the channels) for a source
    /// at (`ox`, `oy`) px: the fit's residual and coefficients (offset, slope along x and y per
    /// radius). None when too little of the ring has a source inside the frame.
    fn fit(&self, ox: i64, oy: i64) -> Option<(f32, [f64; 3])> {
        let (mut ata, mut atb, mut n) = ([[0f64; 3]; 3], [0f64; 3], 0usize);
        let mut diffs = Vec::with_capacity(self.ring.len());
        for q in &self.ring {
            let Some(sv) = self.src(q, ox, oy) else { continue };
            let d = [q.2[0] - sv[0], q.2[1] - sv[1], q.2[2] - sv[2]];
            let b = [1.0, q.0 as f64, q.1 as f64];
            let y = lum(&d) as f64;
            for r in 0..3 {
                atb[r] += b[r] * y;
                for c in 0..3 {
                    ata[r][c] += b[r] * b[c];
                }
            }
            diffs.push((q.0, q.1, d));
            n += 1;
        }
        if n < self.ring.len() * 3 / 4 || n == 0 {
            return None;
        }
        let co = solve3(ata, atb)?;
        let sse = diffs.iter().map(|(u, v, d)| (lum(d) as f64 - co[0] - co[1] * *u as f64 - co[2] * *v as f64).powi(2) as f32).sum::<f32>()
            / n as f32;
        Some((sse, co))
    }

    /// The heal from a source at (`ox`, `oy`) px with plane fit `co`: per channel, the mean log ratio
    /// once the shared gradient is taken out.
    fn heal(&self, ox: i64, oy: i64, co: [f64; 3], reach: f32, fixed: bool) -> Heal {
        let mut gain = [0f32; 3];
        let mut n = 0f32;
        for q in &self.ring {
            let Some(sv) = self.src(q, ox, oy) else { continue };
            let slope = co[1] as f32 * q.0 + co[2] as f32 * q.1;
            for c in 0..3 {
                gain[c] += q.2[c] - sv[c] - slope;
            }
            n += 1.0;
        }
        let long = self.w.max(self.h) as f32;
        Heal {
            dx: ox as f32 / long,
            dy: oy as f32 / long,
            reach,
            gain: gain.map(|g| g / n.max(1.0)),
            grad: [co[1] as f32, co[2] as f32],
            fixed,
        }
    }

    /// Is a source disc at (`sx`, `sy`) px inside the frame and clear of the other spots?
    fn clear(&self, sx: f32, sy: f32) -> bool {
        let rout = self.rout;
        if sx - rout < 0.0 || sy - rout < 0.0 || sx + rout >= self.w as f32 || sy + rout >= self.h as f32 {
            return false;
        }
        !((0..16).any(|j| {
            let t = j as f32 * std::f32::consts::TAU / 16.0;
            self.near_other(sx + rout * t.cos(), sy + rout * t.sin())
        }) || self.near_other(sx, sy))
    }

    /// The candidate sources: 24 directions at three distances, nearest first.
    fn candidates(&self) -> impl Iterator<Item = (f32, i64, i64)> + '_ {
        [2.2f32, 3.0, 4.2].into_iter().flat_map(move |k| {
            (0..24).map(move |i| {
                let ang = i as f32 * std::f32::consts::TAU / 24.0 + k;
                (k, (k * self.rout * ang.cos()).round() as i64, (k * self.rout * ang.sin()).round() as i64)
            })
        })
    }
}

fn lum(v: &[f32; 3]) -> f32 {
    (v[0] + v[1] + v[2]) / 3.0
}

fn spread(v: &[f32]) -> f32 {
    let m = v.iter().sum::<f32>() / v.len().max(1) as f32;
    (v.iter().map(|x| (x - m).powi(2)).sum::<f32>() / v.len().max(1) as f32).sqrt()
}

/// Of the candidate patches round the spot (inside the frame, clear of the other spots), the one
/// whose ring matches the target's ring best once a smooth gain (per channel, plus a shared
/// gradient) is taken out, and whose texture is as busy as the target's surround.
fn best_source(t: &Target, reach: f32) -> Option<Heal> {
    let target_tex = spread(&t.ring.iter().map(|q| lum(&q.2)).collect::<Vec<_>>());
    let mut best: Option<(f32, i64, i64, [f64; 3])> = None;
    for (k, ox, oy) in t.candidates() {
        if !t.clear(t.p.cx + ox as f32, t.p.cy + oy as f32) {
            continue;
        }
        let Some((sse, co)) = t.fit(ox, oy) else { continue };
        let src_core: Vec<f32> = t.core.iter().filter_map(|&(dx, dy)| t.at(t.cxi + ox + dx, t.cyi + oy + dy)).map(|v| lum(&v)).collect();
        let score = sse + (spread(&src_core) - target_tex).powi(2) + 1e-6 * k;
        if best.is_none_or(|b| score < b.0) {
            best = Some((score, ox, oy, co));
        }
    }
    let (_, ox, oy, co) = best?;
    Some(t.heal(ox, oy, co, reach, false))
}

/// Find where to heal spot `s` from (`None`: divide only), on an unoriented image: of a few dozen
/// patches around it (not overlapping it or `others`), the one whose ring around the speck
/// matches the target's ring best once a smooth gain (per channel, plus a shared gradient) is
/// taken out, and whose texture is as busy as the target's. That gain is what makes a source
/// from further up a sky gradient blend in.
pub fn find_heal(img: &RgbImage, s: &Spot, others: &[Spot]) -> Option<Heal> {
    let p = place(s, img.width() as usize, img.height() as usize, 1);
    let reach = heal_reach(p.a, p.hard);
    let t = Target::new(img, s, others, reach);
    if t.ring.len() < 12 {
        return None;
    }
    // In texture, dividing keeps the photo's own detail (its noise is lost in the texture), and
    // any patch would be different detail: heal only what is fully opaque there.
    let target_tex = spread(&t.ring.iter().map(|q| lum(&q.2)).collect::<Vec<_>>());
    if target_tex > TEXTURED && s.depth < OPAQUE {
        return None;
    }
    best_source(&t, reach)
}

/// Where a hand spot heals from, on an unoriented image: the nearby patch of clean texture that
/// matches its surround best (as [`find_heal`] chooses, in texture too: whatever is under a hand
/// spot goes), colour matched to the surround. When no patch can be matched (a spot at the edge,
/// or on a tiny image), the nearest patch inside the frame, unmatched.
pub fn find_source(img: &RgbImage, s: &Spot, others: &[Spot]) -> Heal {
    let t = Target::new(img, s, others, HAND_REACH);
    if t.ring.len() >= 12
        && let Some(h) = best_source(&t, HAND_REACH)
    {
        return h;
    }
    let (ox, oy) = t
        .candidates()
        .map(|(_, ox, oy)| (ox, oy))
        .find(|&(ox, oy)| t.clear(t.p.cx + ox as f32, t.p.cy + oy as f32))
        // Nothing clear: towards the frame's centre, out of the disc.
        .unwrap_or_else(|| {
            let d = (2.2 * t.rout).max(2.0);
            let (vx, vy) = (t.w as f32 / 2.0 - t.p.cx, t.h as f32 / 2.0 - t.p.cy);
            let n = vx.hypot(vy).max(1e-3);
            if n < 1e-2 { (d.round() as i64, 0) } else { ((vx / n * d).round() as i64, (vy / n * d).round() as i64) }
        });
    let co = t.fit(ox, oy).map(|f| f.1).unwrap_or([0.0; 3]);
    t.heal(ox, oy, co, HAND_REACH, false)
}

/// A hand spot's heal from a source chosen by hand, `dx`, `dy` from the spot's centre (fractions
/// of the long edge, sensor axes): colour matched to the spot's surround where the ring allows,
/// and kept there when the spot moves (`fixed`).
pub fn heal_from(img: &RgbImage, s: &Spot, others: &[Spot], dx: f32, dy: f32) -> Heal {
    let t = Target::new(img, s, others, HAND_REACH);
    let long = t.w.max(t.h) as f32;
    let (ox, oy) = ((dx * long).round() as i64, (dy * long).round() as i64);
    // A source on the spot itself would heal it from itself: at least a pixel off.
    let (ox, oy) = if ox == 0 && oy == 0 { (1, 0) } else { (ox, oy) };
    let co = if t.ring.len() >= 12 { t.fit(ox, oy).map(|f| f.1).unwrap_or([0.0; 3]) } else { [0.0; 3] };
    t.heal(ox, oy, co, HAND_REACH, true)
}

#[cfg(test)]
mod tests {
    use super::super::synth::{Truth, residual, scene};
    use super::*;

    fn spot(t: &Truth, w: u32, h: u32) -> Spot {
        Spot { x: t.x / w as f32, y: t.y / h as f32, r: t.r / w.max(h) as f32, hard: t.hard, depth: t.depth, heal: None, auto: false }
    }

    const W: u32 = 640;
    const H: u32 = 420;
    /// Sky (top 55 %): small deep, wide faint, a hard-edged disc; and one in the texture below.
    const SPECKS: [Truth; 6] = [
        Truth { x: 90.3, y: 60.6, r: 3.0, depth: 0.25, hard: 1.0 },
        Truth { x: 230.0, y: 90.2, r: 8.0, depth: 0.08, hard: 1.0 },
        Truth { x: 420.7, y: 110.0, r: 18.0, depth: 0.04, hard: 1.0 },
        Truth { x: 560.2, y: 60.0, r: 5.0, depth: 0.35, hard: 2.0 },
        Truth { x: 330.5, y: 180.5, r: 26.0, depth: 0.03, hard: 1.0 },
        Truth { x: 300.0, y: 330.0, r: 6.0, depth: 0.3, hard: 1.0 },
    ];

    #[test]
    fn dividing_the_true_profile_leaves_no_core_ring_or_halo() {
        let clean = scene(W, H, 3, &[], 0.55);
        let dusty = scene(W, H, 3, &SPECKS, 0.55);
        let mut fixed = dusty.clone();
        apply(&mut fixed, &SPECKS.iter().map(|t| spot(t, W, H)).collect::<Vec<_>>(), 1);
        for t in &SPECKS {
            let (b, a) = (residual(&clean, &dusty, t), residual(&clean, &fixed, t));
            eprintln!("r {:>4} depth {:.2}: before {b:.2?}\n                    after  {a:.2?}", t.r, t.depth);
            assert!(b.core_rms > 2.0);
            assert!(a.core_bias.abs() < 0.3 && a.ring_bias < 0.3 && a.core_rms < 1.0 && a.ring_rms < 0.8, "{t:?}: {a:?}");
        }
        // Nothing outside the spots moves.
        let far = (0..W).filter(|&x| SPECKS.iter().all(|t| (x as f32 - t.x).abs() > 4.0 * t.r)).count();
        assert!(far > 0);
        for (x, y, p) in fixed.enumerate_pixels() {
            if SPECKS.iter().all(|t| (x as f32 - t.x).hypot(y as f32 - t.y) > 4.0 * t.r) {
                assert_eq!(p, dusty.get_pixel(x, y));
            }
        }
    }

    #[test]
    fn sensor_spots_land_on_rotated_photos() {
        let clean = scene(W, H, 4, &[], 0.55);
        let dusty = scene(W, H, 4, &SPECKS, 0.55);
        let spots: Vec<Spot> = SPECKS.iter().map(|t| spot(t, W, H)).collect();
        for o in [3u16, 6, 8, 5] {
            let mut up = crate::preview::orient(dusty.clone(), o);
            apply(&mut up, &spots, o);
            let clean_up = crate::preview::orient(clean.clone(), o);
            let (uw, uh) = (up.width() as f32, up.height() as f32);
            for t in &SPECKS {
                let (ux, uy) = super::super::to_upright(t.x / W as f32, t.y / H as f32, o);
                let tu = Truth { x: ux * uw, y: uy * uh, ..*t };
                let a = residual(&clean_up, &up, &tu);
                assert!(a.core_bias.abs() < 0.3 && a.ring_bias < 0.3, "orientation {o} {t:?}: {a:?}");
            }
        }
    }

    #[test]
    fn opaque_specks_are_healed_from_a_matched_patch() {
        let opaque = [
            Truth { x: 200.0, y: 100.0, r: 6.0, depth: 0.95, hard: 2.0 },
            Truth { x: 470.0, y: 160.0, r: 4.0, depth: 0.7, hard: 1.0 },
            Truth { x: 380.0, y: 320.0, r: 5.0, depth: 0.9, hard: 2.0 },
        ];
        let clean = scene(W, H, 5, &[], 0.55);
        let dusty = scene(W, H, 5, &opaque, 0.55);
        let mut spots: Vec<Spot> = opaque.iter().map(|t| spot(t, W, H)).collect();
        let all = spots.clone();
        for (i, s) in spots.iter_mut().enumerate() {
            s.heal = find_heal(&dusty, s, &all);
            // Sky: healed; texture: divided (keeps the photo's own detail).
            assert_eq!(s.heal.is_some(), i < 2);
        }
        let mut fixed = dusty.clone();
        apply(&mut fixed, &spots, 1);
        let mut divided = dusty.clone();
        apply(&mut divided, &all, 1);
        for (i, t) in opaque.iter().enumerate() {
            let (b, d, a) = (residual(&clean, &dusty, t), residual(&clean, &divided, t), residual(&clean, &fixed, t));
            eprintln!("{t:?}\n  before {b:.2?}\n  divide {d:.2?}\n  healed {a:.2?}");
            if i < 2 {
                // Sky: no visible core, ring or halo, noise like the sky's own (~1.3 levels).
                assert!(a.core_bias.abs() < 1.0 && a.ring_bias < 0.6 && a.core_rms < 1.5, "{a:?}");
                // Where almost nothing got through, dividing amplifies the noise: healing wins.
                // (At 70 % division with an exact profile is as good; healing is there for the
                // profile error a real fit has, which division multiplies by 1/T.)
                if t.depth > 0.9 {
                    assert!(a.core_rms < d.core_rms, "healing beats dividing an opaque speck");
                }
            } else {
                // Texture, 90 % deep: divided, the texture comes back.
                assert!(a.core_bias.abs() < 0.5 && a.core_rms < 2.0 && a.ring_bias < 0.5 && b.core_rms > 50.0, "{a:?}");
            }
        }
    }

    /// Values the TypeScript placement check (`app/frontend/scripts/gldust-check.mjs`) asserts too.
    #[test]
    fn reference_placement() {
        let s = Spot {
            x: 0.25,
            y: 0.1,
            r: 0.01,
            hard: 2.0,
            depth: 0.6,
            heal: Some(Heal { dx: 0.02, dy: -0.01, reach: 1.3, gain: [0.1, -0.05, 0.02], grad: [0.03, -0.04], fixed: false }),
            auto: true,
        };
        let p = place(&s, 400, 300, 6);
        let want = Placed {
            cx: 360.0,
            cy: 75.0,
            r: 4.0,
            a: 0.916_290_7,
            hard: 2.0,
            rc: cutoff(0.916_290_7, 2.0),
            reach: 1.3,
            off: [4.0, 8.0],
            gain: [0.1, -0.05, 0.02],
            grad: [0.04, 0.03],
        };
        assert!((p.cx - want.cx).abs() < 1e-3 && (p.cy - want.cy).abs() < 1e-3 && (p.r - want.r).abs() < 1e-4, "{p:?}");
        assert!((p.a - want.a).abs() < 1e-5 && (p.rc - 1.771_108).abs() < 1e-4, "{p:?}");
        assert!((p.off[0] - 4.0).abs() < 1e-4 && (p.off[1] - 8.0).abs() < 1e-4 && p.grad == want.grad, "{p:?}");
        // One corrected pixel in the heal's feather (half divided, half healed), from fixed inputs.
        let o = correct([0.2, 0.3, 0.4], 366.5, 75.0, &[p], |_, _| [0.5, 0.5, 0.5]);
        assert!((o[0] - 0.395_580).abs() < 1e-5 && (o[1] - 0.404_876).abs() < 1e-5 && (o[2] - 0.473_643).abs() < 1e-5, "{o:?}");
    }
}

#[cfg(test)]
mod ts {
    /// The preview's placement (`lib/gpu/spots.ts`) matches this file's: runs the node check when node is
    /// on PATH (it is wherever the frontend builds), else says so.
    #[test]
    fn typescript_placement_matches() {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("app/frontend/scripts/gldust-check.mjs");
        match std::process::Command::new("node").arg(&script).output() {
            Ok(o) => assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)),
            Err(_) => eprintln!("node not found: lib/gpu/spots.ts placement not checked"),
        }
    }
}
