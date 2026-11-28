//! The one lens model every source is converted into, and the lookup table both renderers use.
//!
//! A lens is described radially around its optical centre, with the radius normalised so 1 is the
//! frame corner farthest from that centre (the half-diagonal when the centre is the middle, which
//! is what Sony's and lensfun's vignetting data assume and what the DNG spec defines):
//!
//! * distortion + lateral CA: for a point at radius `R` of the *corrected* picture, the source
//!   (as recorded) is at `centre + offset · m_c(R)` for each colour `c` (red and blue differ from
//!   green by the lateral chromatic aberration);
//! * vignetting: the recorded light at source radius `R_s` is multiplied by `gain(R_s)` (≥ 1 in
//!   the corners), in linear light.
//!
//! [`Correction`] folds the model, the auto-fill zoom (no empty corners after barrel correction) and
//! vignetting into [`KNOTS`] entries of (m_r, m_g, m_b, gain) over the output radius 0…1. The export
//! renderer (`super::correct`) and the WebGL preview (`app/frontend/src/lib/glens.ts`) interpolate
//! that same table linearly, so they agree by construction.

/// Entries in the lookup table (a uniform array in the WebGL shader: keep in step with glens.ts).
pub const KNOTS: usize = 64;

/// A curve sampled at increasing radii, linear in between, held flat outside (as darktable does).
#[derive(Debug, Clone, PartialEq)]
pub struct Curve<const N: usize> {
    pub knots: Vec<(f64, [f64; N])>,
}

impl<const N: usize> Curve<N> {
    pub fn at(&self, r: f64) -> [f64; N] {
        let k = &self.knots;
        if k.is_empty() {
            return [1.0; N];
        }
        if r <= k[0].0 {
            return k[0].1;
        }
        let i = k.partition_point(|p| p.0 < r);
        if i >= k.len() {
            return k[k.len() - 1].1;
        }
        let (a, b) = (&k[i - 1], &k[i]);
        let t = ((r - a.0) / (b.0 - a.0).max(1e-12)).clamp(0.0, 1.0);
        std::array::from_fn(|c| a.1[c] + (b.1[c] - a.1[c]) * t)
    }

    /// Sample `f` at `n` radii evenly over 0…`max` (polynomial models → a curve).
    pub fn sample(n: usize, max: f64, f: impl Fn(f64) -> [f64; N]) -> Self {
        Curve { knots: (0..n).map(|i| i as f64 / (n - 1) as f64 * max).map(|r| (r, f(r))).collect() }
    }
}

/// A lens profile for one photo (its focal length, aperture): what to undo.
#[derive(Debug, Clone, PartialEq)]
pub struct Radial {
    /// Optical centre as fractions of the sensor frame (x, y), usually (0.5, 0.5).
    pub center: [f64; 2],
    /// Source radius multiplier per colour (r, g, b) at a corrected radius. None: no distortion
    /// or CA correction.
    pub dist: Option<Curve<3>>,
    /// Gain at a source radius. None: no vignetting correction.
    pub vig: Option<Curve<1>>,
}

impl Radial {
    pub fn is_identity(&self) -> bool {
        self.dist.is_none() && self.vig.is_none()
    }
    fn m(&self, r: f64) -> [f64; 3] {
        self.dist.as_ref().map(|d| d.at(r)).unwrap_or([1.0; 3])
    }
}

/// A profile laid out on a particular frame shape: what the renderers apply.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
#[serde(rename = "LensCorrection")]
pub struct Correction {
    /// (m_r, m_g, m_b, gain) at output radius i / (KNOTS − 1).
    pub lut: Vec<[f32; 4]>,
    /// Optical centre as fractions of the upright frame (x, y).
    pub center: [f32; 2],
    /// The auto-fill zoom folded into `lut` (1 = none; > 1 crops in after barrel correction).
    pub scale: f32,
}

/// Distance from `c` to the farthest corner of a w × h frame: radius 1.
pub fn norm(w: f64, h: f64, c: [f64; 2]) -> f64 {
    let (x, y) = (c[0] * w, c[1] * h);
    x.max(w - x).hypot(y.max(h - y))
}

impl Correction {
    /// Lay `p` out on an upright frame of `aspect` (w / h) whose sensor orientation is `orientation`.
    pub fn new(p: &Radial, aspect: f64, orientation: u16) -> Correction {
        let (cx, cy) = crate::dust::to_upright(p.center[0] as f32, p.center[1] as f32, orientation);
        let center = [cx as f64, cy as f64];
        let (w, h) = (aspect.max(1e-3), 1.0);
        let n = norm(w, h, center);
        // Auto-fill: the smallest zoom at which every border point of the output samples inside
        // the source (barrel correction pulls the edges in; pincushion lets us use more).
        let fits = |k: f64| {
            let steps = 32;
            (0..=steps).all(|i| {
                let t = i as f64 / steps as f64;
                [(t * w, 0.0), (t * w, h), (0.0, t * h), (w, t * h)].iter().all(|&(x, y)| {
                    let (ox, oy) = (x - center[0] * w, y - center[1] * h);
                    let r = ox.hypot(oy) / n;
                    p.m(r / k).iter().all(|&m| {
                        let (sx, sy) = (center[0] * w + ox * m / k, center[1] * h + oy * m / k);
                        (-1e-4..=w + 1e-4).contains(&sx) && (-1e-4..=h + 1e-4).contains(&sy)
                    })
                })
            })
        };
        let scale = if p.dist.is_none() || fits(1.0) && !fits(0.999) {
            1.0
        } else {
            let (mut lo, mut hi) = (0.8, 1.6);
            if !fits(hi) {
                1.0 // a model this wild is damaged data: no zoom rather than a guess
            } else {
                for _ in 0..24 {
                    let mid = (lo + hi) / 2.0;
                    if fits(mid) { hi = mid } else { lo = mid }
                }
                hi
            }
        };
        let lut = (0..KNOTS)
            .map(|i| {
                let r = i as f64 / (KNOTS - 1) as f64;
                let m = p.m(r / scale).map(|m| m / scale);
                let g = p.vig.as_ref().map(|v| v.at(r * m[1])[0]).unwrap_or(1.0);
                [m[0] as f32, m[1] as f32, m[2] as f32, g as f32]
            })
            .collect();
        Correction { lut, center: [center[0] as f32, center[1] as f32], scale: scale as f32 }
    }

    /// (m_r, m_g, m_b, gain) at output radius `r` (0…1): the table lookup both renderers do.
    #[inline]
    pub fn at(&self, r: f32) -> [f32; 4] {
        let t = r.clamp(0.0, 1.0) * (KNOTS - 1) as f32;
        let i = (t as usize).min(KNOTS - 2);
        let f = t - i as f32;
        let (a, b) = (self.lut[i], self.lut[i + 1]);
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * f)
    }

    /// Where an output point (fractions of the upright frame) is read from in the source (green).
    pub fn to_source(&self, u: f64, v: f64, aspect: f64) -> (f64, f64) {
        let (w, h) = (aspect, 1.0);
        let c = [self.center[0] as f64, self.center[1] as f64];
        let n = norm(w, h, c);
        let (ox, oy) = (u * w - c[0] * w, v * h - c[1] * h);
        let m = self.at((ox.hypot(oy) / n) as f32)[1] as f64;
        ((c[0] * w + ox * m) / w, (c[1] * h + oy * m) / h)
    }

    /// Where a source point (fractions of the upright frame: a dust speck) lands in the corrected
    /// picture: the inverse of [`Self::to_source`], by fixed-point iteration on the radius.
    pub fn to_output(&self, u: f64, v: f64, aspect: f64) -> (f64, f64) {
        let (w, h) = (aspect, 1.0);
        let c = [self.center[0] as f64, self.center[1] as f64];
        let n = norm(w, h, c);
        let (sx, sy) = (u * w - c[0] * w, v * h - c[1] * h);
        let rs = sx.hypot(sy) / n;
        if rs < 1e-9 {
            return (u, v);
        }
        // Solve r · m(r) = rs (m is close to 1 and smooth, so this converges in a few steps).
        let mut r = rs;
        for _ in 0..50 {
            let m = self.at(r as f32)[1] as f64;
            let next = rs / m.max(1e-6);
            if (next - r).abs() < 1e-10 {
                r = next;
                break;
            }
            r = next;
        }
        let k = r / rs;
        ((c[0] * w + sx * k) / w, (c[1] * h + sy * k) / h)
    }

    /// A sensor-frame point (fractions before EXIF orientation, as dust is stored) in the corrected,
    /// upright picture.
    pub fn sensor_to_output(&self, x: f32, y: f32, orientation: u16, aspect: f64) -> (f64, f64) {
        let (u, v) = crate::dust::to_upright(x, y, orientation);
        self.to_output(u as f64, v as f64, aspect)
    }
}

// ---------- the sources, each converted into a Radial ----------

/// Sony's in-file correction (ARW raw SubIFD tags 0x7032 / 0x7035 / 0x7037), decoded as darktable
/// does (`src/iop/lens.cc`, `_init_coeffs_md_v2`): `nc` knots at radius (i + 0.5) / (nc − 1) of the
/// half-diagonal; distortion `d · 2⁻¹⁴ + 1`, CA `c · 2⁻²¹ + 1` on top of it for red / blue,
/// vignetting divisor `2^(0.5 − 2^(v · 2⁻¹³ − 1))`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SonyParams {
    pub distortion: Vec<i16>,
    pub ca_r: Vec<i16>,
    pub ca_b: Vec<i16>,
    pub vignetting: Vec<i16>,
}

impl SonyParams {
    /// Read the three tags as stored: each starts with its count (CA: twice the knots).
    pub fn from_tags(dist: &[i16], ca: &[i16], vig: &[i16]) -> Option<SonyParams> {
        let nc = *dist.first()? as usize;
        if !(2..=16).contains(&nc) || dist.len() < nc + 1 {
            return None;
        }
        let ca_ok = ca.first().is_some_and(|&n| n as usize == 2 * nc) && ca.len() > 2 * nc;
        let vig_ok = vig.first().is_some_and(|&n| n as usize == nc) && vig.len() > nc;
        Some(SonyParams {
            distortion: dist[1..=nc].to_vec(),
            ca_r: if ca_ok { ca[1..=nc].to_vec() } else { vec![] },
            ca_b: if ca_ok { ca[nc + 1..=2 * nc].to_vec() } else { vec![] },
            vignetting: if vig_ok { vig[1..=nc].to_vec() } else { vec![] },
        })
    }

    /// The model, with only the parts asked for.
    pub fn radial(&self, parts: Parts) -> Radial {
        let Parts { distortion: dist, vignetting: vig, ca } = parts;
        let nc = self.distortion.len();
        let knot = |i: usize| (i as f64 + 0.5) / (nc - 1) as f64;
        let has_ca = ca && self.ca_r.len() == nc;
        let d = (dist || has_ca).then(|| Curve {
            knots: (0..nc)
                .map(|i| {
                    let g = if dist { self.distortion[i] as f64 * 2f64.powi(-14) + 1.0 } else { 1.0 };
                    let (r, b) = if has_ca {
                        (self.ca_r[i] as f64 * 2f64.powi(-21) + 1.0, self.ca_b[i] as f64 * 2f64.powi(-21) + 1.0)
                    } else {
                        (1.0, 1.0)
                    };
                    (knot(i), [g * r, g, g * b])
                })
                .collect(),
        });
        let v = (vig && self.vignetting.len() == nc).then(|| Curve {
            knots: (0..nc)
                .map(|i| {
                    let div = 2f64.powf(0.5 - 2f64.powf(self.vignetting[i] as f64 * 2f64.powi(-13) - 1.0));
                    (knot(i), [1.0 / div.max(1e-4)])
                })
                .collect(),
        });
        Radial { center: [0.5, 0.5], dist: d, vig: v }
    }
}

/// DNG opcodes (DNG spec 1.4+, chapter 7): WarpRectilinear (id 1) and FixVignetteRadial (id 3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DngOpcodes {
    /// Per plane (1 = all colours, 3 = R, G, B): kr0…kr3 (tangential terms are not applied).
    pub warp: Vec<[f64; 4]>,
    pub warp_center: [f64; 2],
    /// k0…k4 of gain = 1 + k0 r² + k1 r⁴ + … + k4 r¹⁰.
    pub vignette: Option<[f64; 5]>,
    pub vignette_center: [f64; 2],
}

impl DngOpcodes {
    pub fn has_warp(&self) -> bool {
        !self.warp.is_empty()
    }

    pub fn radial(&self, parts: Parts) -> Radial {
        let Parts { distortion: dist, vignetting: vig, ca } = parts;
        let poly = |k: &[f64; 4], r: f64| {
            let r2 = r * r;
            k[0] + r2 * (k[1] + r2 * (k[2] + r2 * k[3]))
        };
        let warp = &self.warp;
        let d = ((dist || ca) && !warp.is_empty()).then(|| {
            Curve::sample(256, 1.6, |r| {
                let g = if warp.len() >= 3 { &warp[1] } else { &warp[0] };
                let mg = if dist { poly(g, r) } else { 1.0 };
                if ca && warp.len() >= 3 {
                    // Red and blue relative to green, applied on top of the chosen distortion.
                    let gm = poly(g, r).max(1e-9);
                    [mg * poly(&warp[0], r) / gm, mg, mg * poly(&warp[2], r) / gm]
                } else {
                    [mg; 3]
                }
            })
        });
        let v = self.vignette.filter(|_| vig).map(|k| {
            Curve::sample(256, 1.6, |r| {
                let r2 = r * r;
                [1.0 + r2 * (k[0] + r2 * (k[1] + r2 * (k[2] + r2 * (k[3] + r2 * k[4]))))]
            })
        });
        let center = if d.is_some() { self.warp_center } else { self.vignette_center };
        Radial { center, dist: d, vig: v }
    }
}

/// Parse a DNG OpcodeList (always big-endian) for the two lens opcodes. Others are ignored.
pub fn parse_opcodes(b: &[u8], into: &mut DngOpcodes) {
    let u32_at = |o: usize| b.get(o..o + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let f64_at = |o: usize| b.get(o..o + 8).and_then(|s| s.try_into().ok()).map(f64::from_be_bytes).filter(|v| v.is_finite());
    let Some(count) = u32_at(0) else { return };
    let mut at = 4usize;
    for _ in 0..count.min(256) {
        let (Some(id), Some(len)) = (u32_at(at), u32_at(at + 12)) else { return };
        let p = at + 16;
        let len = len as usize;
        if p + len > b.len() {
            return;
        }
        match id {
            1 => {
                let planes = u32_at(p).unwrap_or(0) as usize;
                if (planes == 1 || planes == 3) && len >= 4 + planes * 48 + 16 {
                    let mut warp = vec![];
                    for i in 0..planes {
                        let o = p + 4 + i * 48;
                        let k: Option<Vec<f64>> = (0..4).map(|j| f64_at(o + j * 8)).collect();
                        match k {
                            Some(k) => warp.push([k[0], k[1], k[2], k[3]]),
                            None => return,
                        }
                    }
                    let c = p + 4 + planes * 48;
                    if let (Some(cx), Some(cy)) = (f64_at(c), f64_at(c + 8)) {
                        into.warp = warp;
                        into.warp_center = [cx.clamp(0.0, 1.0), cy.clamp(0.0, 1.0)];
                    }
                }
            }
            3 if len >= 56 => {
                let k: Option<Vec<f64>> = (0..7).map(|j| f64_at(p + j * 8)).collect();
                if let Some(k) = k {
                    into.vignette = Some([k[0], k[1], k[2], k[3], k[4]]);
                    into.vignette_center = [k[5].clamp(0.0, 1.0), k[6].clamp(0.0, 1.0)];
                }
            }
            _ => {}
        }
        at = p + len;
    }
}

/// Which parts of a lens correction to use (or a source has): distortion, vignetting, lateral CA.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Parts {
    pub distortion: bool,
    pub vignetting: bool,
    pub ca: bool,
}

impl Parts {
    pub const ALL: Parts = Parts { distortion: true, vignetting: true, ca: true };
    pub const NONE: Parts = Parts { distortion: false, vignetting: false, ca: false };

    pub fn any(self) -> bool {
        self.distortion || self.vignetting || self.ca
    }

    /// The parts of `self` that `have` doesn't cover.
    pub fn without(self, have: Parts) -> Parts {
        Parts { distortion: self.distortion && !have.distortion, vignetting: self.vignetting && !have.vignetting, ca: self.ca && !have.ca }
    }
}
