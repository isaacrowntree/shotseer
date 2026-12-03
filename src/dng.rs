//! Develop a DNG's raw sensor data, for DNGs that carry no full preview (Adobe DNG
//! Converter's "preview: none/small", e.g. DNG 1.7 files with only a 256 px thumbnail).
//!
//! The file is read by LightCraft's `craft-raw` (containers, tiles, lossless JPEG and the other
//! codings, levels, crop, the colour and profile tags; its rules for damaged crops and areas: the
//! whole active area); this module is the rendering. It follows the DNG spec's colour pipeline with
//! the profile embedded in the file (usually Adobe Standard): black/white levels → demosaic → as-shot white balance →
//! ForwardMatrix to XYZ D50 → ProPhoto → HueSatMap → baseline exposure → LookTable →
//! tone curve → sRGB. Close to Lightroom's default rendering, not identical.

use crate::rawdev::sensor::Mosaic;
use image::RgbImage;
use rayon::prelude::*;
use std::path::Path;

// ---------- colour maths ----------

type M3 = [[f64; 3]; 3];

fn mul(a: &M3, b: &M3) -> M3 {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}
fn mulv(a: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i][0] * v[0] + a[i][1] * v[1] + a[i][2] * v[2])
}
fn inv(m: &M3) -> Option<M3> {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if det.abs() < 1e-12 {
        return None;
    }
    Some([
        [(e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det],
        [(f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det],
        [(d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det],
    ])
}
fn lerp(a: &M3, b: &M3, w: f64) -> M3 {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            o[i][j] = a[i][j] * w + b[i][j] * (1.0 - w);
        }
    }
    o
}

/// Colour temperature of an EXIF LightSource code (the DNG calibration illuminants).
fn illuminant_temp(code: f64) -> f64 {
    match code as u32 {
        1 | 4 | 9 => 5500.0, // daylight, flash, fine weather
        2 | 14 => 4200.0,    // fluorescent, cool white
        3 | 17 => 2856.0,    // tungsten, standard A
        10 | 21 => 6504.0,   // cloudy, D65
        11 | 22 => 7504.0,   // shade, D75
        12 => 6400.0,        // daylight fluorescent
        13 => 5000.0,        // day white fluorescent
        15 => 3450.0,        // white fluorescent
        16 => 2940.0,        // warm white
        18 => 4874.0,        // standard B
        19 => 6774.0,        // standard C
        20 => 5503.0,        // D55
        23 => 5003.0,        // D50
        24 => 3200.0,        // ISO studio tungsten
        _ => 5000.0,
    }
}

/// McCamy's approximation, good enough to weight two calibrations.
fn xy_to_temp(x: f64, y: f64) -> f64 {
    let n = (x - 0.3320) / (0.1858 - y);
    (449.0 * n.powi(3) + 3525.0 * n.powi(2) + 6823.3 * n + 5520.33).clamp(2000.0, 50000.0)
}

const XYZ_D50_TO_PROPHOTO: M3 = [[1.3459433, -0.2556075, -0.0511118], [-0.5445989, 1.5081673, 0.0205351], [0.0, 0.0, 1.2118128]];
const PROPHOTO_TO_SRGB: M3 =
    [[2.0341926, -0.7274198, -0.3067728], [-0.2288135, 1.2317471, -0.0029336], [-0.0085550, -0.1532912, 1.1618462]];

/// A HueSatMap / LookTable: (hue shift °, sat scale, val scale) on an HSV grid.
struct HsvTable {
    hues: usize,
    sats: usize,
    vals: usize,
    data: Vec<f32>,
    srgb_vals: bool,
}

impl HsvTable {
    fn from(t: &craft_raw::profile::HsvTable) -> HsvTable {
        HsvTable {
            hues: t.hue_divisions,
            sats: t.sat_divisions,
            vals: t.val_divisions,
            data: t.data.iter().flatten().copied().collect(),
            srgb_vals: t.srgb_value,
        }
    }
    #[inline]
    fn at(&self, h: usize, s: usize, v: usize) -> [f32; 3] {
        let i = ((v * self.hues + h) * self.sats + s) * 3;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
    /// Apply to linear RGB (dng_sdk RefBaselineHueSatMap).
    fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let [r, g, b] = rgb;
        let (h, s, v) = rgb_to_hsv(r, g, b);
        let vs = if self.srgb_vals { srgb_gamma(v.clamp(0.0, 1.0)) } else { v };
        let hf = h * self.hues as f32 / 6.0;
        let sf = s.clamp(0.0, 1.0) * (self.sats - 1) as f32;
        let vf = vs.clamp(0.0, 1.0) * (self.vals - 1) as f32;
        let (h0, s0, v0) =
            (hf.floor() as isize, (sf.floor() as usize).min(self.sats - 2), (vf.floor() as usize).min(self.vals.saturating_sub(2)));
        let (fh, fs, fv) = (hf - h0 as f32, sf - s0 as f32, if self.vals > 1 { vf - v0 as f32 } else { 0.0 });
        let hh = |k: isize| (k.rem_euclid(self.hues as isize)) as usize;
        let (ha, hb) = (hh(h0), hh(h0 + 1));
        let mut acc = [0f32; 3];
        for (dv, wv) in [(0usize, 1.0 - fv), (1, fv)] {
            if wv == 0.0 || v0 + dv >= self.vals {
                continue;
            }
            for (hi, wh) in [(ha, 1.0 - fh), (hb, fh)] {
                for (ds, ws) in [(0usize, 1.0 - fs), (1, fs)] {
                    let w = wv * wh * ws;
                    if w == 0.0 {
                        continue;
                    }
                    let e = self.at(hi, s0 + ds, v0 + dv);
                    acc[0] += e[0] * w;
                    acc[1] += e[1] * w;
                    acc[2] += e[2] * w;
                }
            }
        }
        let h2 = (h + acc[0] * 6.0 / 360.0).rem_euclid(6.0);
        let s2 = (s * acc[1]).clamp(0.0, 1.0);
        let v2 = v * acc[2];
        hsv_to_rgb(h2, s2, v2)
    }
}

/// h in [0, 6), s, v = max (DNG convention).
fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let v = r.max(g).max(b);
    let gap = v - r.min(g).min(b);
    if v <= 0.0 || gap <= 0.0 {
        return (0.0, 0.0, v);
    }
    let s = gap / v;
    let mut h = if r == v {
        (g - b) / gap
    } else if g == v {
        2.0 + (b - r) / gap
    } else {
        4.0 + (r - g) / gap
    };
    if h < 0.0 {
        h += 6.0;
    }
    (h, s, v)
}
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    if s <= 0.0 {
        return [v, v, v];
    }
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 % 6 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}
fn srgb_gamma(v: f32) -> f32 {
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Output curve on sRGB values (0, 8, 16 … 248, 255), fitted so a DNG with no ProfileToneCurve
/// matches Adobe's own default rendering (the thumbnail DNG Converter writes): mean error
/// 3.7/255 over 48 photos, vs 21 without it.
const ADOBE_DEFAULT_CURVE: [u8; 33] = [
    0, 2, 7, 12, 21, 32, 46, 60, 74, 88, 102, 117, 132, 146, 159, 171, 182, 193, 202, 209, 216, 222, 228, 232, 236, 239, 242, 245, 248,
    251, 252, 252, 254,
];

fn default_curve(v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0) * 255.0;
    let i = ((x / 8.0) as usize).min(31);
    let (x0, x1) = (i as f32 * 8.0, if i == 31 { 255.0 } else { (i + 1) as f32 * 8.0 });
    let (y0, y1) = (ADOBE_DEFAULT_CURVE[i] as f32, ADOBE_DEFAULT_CURVE[i + 1] as f32);
    (y0 + (y1 - y0) * ((x - x0) / (x1 - x0)).clamp(0.0, 1.0)) / 255.0
}

// ---------- the raw data ----------

/// The mosaic as the develop reads it: black and 1/(white − black) per CFA position.
struct Raw {
    m: Mosaic,
    scale: [[f32; 2]; 2],
}

impl Raw {
    fn new(m: Mosaic) -> Raw {
        let scale = m.black.map(|r| r.map(|b| 1.0 / (m.white - b).max(1.0)));
        Raw { m, scale }
    }
}

impl Raw {
    #[inline]
    fn at(&self, x: usize, y: usize) -> f32 {
        let m = &self.m;
        let v = m.data[(m.oy + y) * m.stride + m.ox + x] as f32;
        ((v - m.black[y & 1][x & 1]) * self.scale[y & 1][x & 1]).max(0.0)
    }
    /// Camera RGB of output pixel (x, y): `block` = 1 → bilinear demosaic at full size;
    /// 2, 4, 8… → the average of a block×block patch (no interpolation, cheap and clean).
    #[inline]
    fn pixel(&self, x: usize, y: usize, block: usize) -> [f32; 3] {
        let mut acc = [0f32; 3];
        let mut n = [0f32; 3];
        if block >= 2 {
            for yy in y * block..(y * block + block).min(self.m.h) {
                for xx in x * block..(x * block + block).min(self.m.w) {
                    let c = self.m.cfa[yy & 1][xx & 1] as usize;
                    acc[c] += self.at(xx, yy);
                    n[c] += 1.0;
                }
            }
            return [0, 1, 2].map(|c| if n[c] > 0.0 { acc[c] / n[c] } else { 0.0 });
        }
        let own = self.m.cfa[y & 1][x & 1] as usize;
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                if (dx == 0 && dy == 0) || xx < 0 || yy < 0 || xx >= self.m.w as i32 || yy >= self.m.h as i32 {
                    continue;
                }
                let (xx, yy) = (xx as usize, yy as usize);
                let c = self.m.cfa[yy & 1][xx & 1] as usize;
                // Greens come from the 4 direct neighbours only.
                if c == own || (c == 1 && dx != 0 && dy != 0) {
                    continue;
                }
                acc[c] += self.at(xx, yy);
                n[c] += 1.0;
            }
        }
        let mut p = [0, 1, 2].map(|c| if n[c] > 0.0 { acc[c] / n[c] } else { 0.0 });
        p[own] = self.at(x, y);
        p
    }
}

/// Develop a DNG to sRGB, at most `max` px on the long edge (not yet oriented).
pub fn develop(path: &Path, max: u32) -> Option<RgbImage> {
    let max = max.max(1);
    let bytes = std::fs::read(path).ok()?;
    let r = craft_raw::decode(&bytes).map_err(|e| tracing::debug!("{}: DNG not read: {e}", path.display())).ok()?;
    if r.format != craft_raw::RawFormat::Dng {
        return None;
    }
    let c = r.color.clone();
    let raw = Raw::new(crate::rawdev::sensor::mosaic(r).filter(|m| !m.rgb)?);

    // White balance and camera → XYZ D50.
    let neutral = c.as_shot_neutral.filter(|n| n.iter().all(|v| v.is_finite() && *v > 0.0)).unwrap_or([1.0; 3]);
    let [cm1, cm2] = c.color_matrix;
    let [fm1, fm2] = c.forward_matrix;
    // An unknown illuminant (0) is read as D65, the spec's default.
    let [t1, t2] = c.illuminant.map(|i| illuminant_temp(if i == 0 { 21.0 } else { i as f64 }));
    let weight = |temp: f64| -> f64 {
        if cm2.is_none() || (t1 - t2).abs() < 1.0 {
            return 1.0;
        }
        let (lo, hi, lo_is_1) = if t1 < t2 { (t1, t2, true) } else { (t2, t1, false) };
        let w_lo = ((1.0 / temp - 1.0 / hi) / (1.0 / lo - 1.0 / hi)).clamp(0.0, 1.0);
        if lo_is_1 { w_lo } else { 1.0 - w_lo }
    };
    // Find the white point's temperature (iterate: matrix depends on it).
    let mut temp = 5000.0;
    for _ in 0..8 {
        let w = weight(temp);
        let cm = match (cm1, cm2) {
            (Some(a), Some(b)) => lerp(&a, &b, w),
            (Some(a), None) => a,
            _ => break,
        };
        let Some(xyz) = inv(&cm).map(|m| mulv(&m, neutral)) else { break };
        let s = xyz[0] + xyz[1] + xyz[2];
        if s <= 0.0 {
            break;
        }
        temp = xy_to_temp(xyz[0] / s, xyz[1] / s);
    }
    let w = weight(temp);
    let wb_inv = [[1.0 / neutral[0], 0.0, 0.0], [0.0, 1.0 / neutral[1], 0.0], [0.0, 0.0, 1.0 / neutral[2]]];
    let cam_to_xyz = match (fm1, fm2) {
        (Some(a), Some(b)) => mul(&lerp(&a, &b, w), &wb_inv),
        (Some(a), None) => mul(&a, &wb_inv),
        _ => {
            // No ForwardMatrix: invert the ColorMatrix and adapt the white to D50 (Bradford).
            let cm = match (cm1, cm2) {
                (Some(a), Some(b)) => lerp(&a, &b, w),
                (Some(a), None) => a,
                _ => return None,
            };
            let m = inv(&cm)?;
            let white = mulv(&m, neutral);
            let d50 = [0.9642, 1.0, 0.8249];
            let brad: M3 = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
            let (ws, ds) = (mulv(&brad, white), mulv(&brad, d50));
            let scale = [[ds[0] / ws[0], 0.0, 0.0], [0.0, ds[1] / ws[1], 0.0], [0.0, 0.0, ds[2] / ws[2]]];
            let adapt = mul(&inv(&brad)?, &mul(&scale, &brad));
            // Normalise so the white maps to Y = 1.
            let m = mul(&adapt, &m);
            let y = mulv(&m, neutral)[1];
            let k = if y > 0.0 { 1.0 / y } else { 1.0 };
            m.map(|r| r.map(|v| v * k))
        }
    };
    let to_pp = mul(&XYZ_D50_TO_PROPHOTO, &cam_to_xyz);
    let to_pp: [[f32; 3]; 3] = to_pp.map(|r| r.map(|v| v as f32));

    let hue_sat = match &c.profile.hue_sat_map {
        // Two maps (one per illuminant) → blend like the matrices.
        [Some(a), Some(b)] if a.data.len() == b.data.len() => {
            let mut t = HsvTable::from(a);
            let bd = HsvTable::from(b).data;
            t.data.iter_mut().zip(&bd).for_each(|(x, y)| *x = *x * w as f32 + y * (1.0 - w as f32));
            Some(t)
        }
        [Some(a), _] | [None, Some(a)] => Some(HsvTable::from(a)),
        [None, None] => None,
    };
    let look = c.profile.look_table.as_ref().map(HsvTable::from);
    let gain = 2f32.powf(c.baseline_exposure as f32);
    // ProfileToneCurve: (x, y) pairs, checked by craft-raw (finite, in 0..=1, increasing).
    let pts: Vec<(f32, f32)> = c.profile.tone_curve.as_ref().map(|t| t.points.iter().map(|p| (p[0], p[1])).collect()).unwrap_or_default();
    let tone_lut: Vec<f32> = (0..=4096)
        .map(|i| {
            let x = i as f32 / 4096.0;
            if pts.len() >= 2 {
                let k = pts.partition_point(|p| p.0 < x).clamp(1, pts.len() - 1);
                let (a, b) = (pts[k - 1], pts[k]);
                a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0)
            } else {
                x
            }
        })
        .collect();
    let tone = |v: f32| {
        let f = v.clamp(0.0, 1.0) * 4096.0;
        let i = (f as usize).min(4095);
        tone_lut[i] + (tone_lut[i + 1] - tone_lut[i]) * (f - i as f32)
    };
    let has_curve = pts.len() >= 2;
    let enc: Vec<u8> = (0..=4096)
        .map(|i| {
            let g = srgb_gamma(i as f32 / 4096.0);
            ((if has_curve { g } else { default_curve(g) }) * 255.0).round() as u8
        })
        .collect();

    // Full-size demosaic only when the caller wants (nearly) full size; otherwise
    // average the largest power-of-two blocks that still give at least `max` px.
    let long = raw.m.w.max(raw.m.h);
    let block = if (max as usize) * 2 > long + 2 {
        1
    } else {
        let mut b = 2usize;
        while b < 1 << 16 && long / (b * 2) >= max as usize {
            b *= 2;
        }
        b
    };
    let (w0, h0) = (raw.m.w / block.max(1), raw.m.h / block.max(1));
    if w0 == 0 || h0 == 0 {
        return None;
    }
    let to_srgb: [[f32; 3]; 3] = PROPHOTO_TO_SRGB.map(|r| r.map(|v| v as f32));
    let mut out = RgbImage::new(w0 as u32, h0 as u32);
    out.par_chunks_mut(w0 * 3).enumerate().for_each(|(y, orow)| {
        for (x, o) in orow.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let c = raw.pixel(x, y, block);
            let m = |r: &[f32; 3], v: &[f32; 3]| r[0] * v[0] + r[1] * v[1] + r[2] * v[2];
            let mut p = [m(&to_pp[0], &c), m(&to_pp[1], &c), m(&to_pp[2], &c)].map(|v| v.max(0.0));
            if let Some(t) = &hue_sat {
                p = t.apply(p);
            }
            p = p.map(|v| v * gain);
            if let Some(t) = &look {
                p = t.apply(p);
            }
            // Tone curve on the max channel, scaling the others (keeps hue, like ACR's RGB tone).
            let mx = p[0].max(p[1]).max(p[2]);
            if mx > 0.0 {
                let k = tone(mx) / mx;
                p = p.map(|v| v * k);
            }
            let s = [m(&to_srgb[0], &p), m(&to_srgb[1], &p), m(&to_srgb[2], &p)];
            for i in 0..3 {
                o[i] = enc[(s[i].clamp(0.0, 1.0) * 4096.0) as usize];
            }
        }
    });
    Some(crate::preview::fit(out, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hsv_round_trip() {
        for c in [[0.2f32, 0.5, 0.9], [0.9, 0.1, 0.1], [0.3, 0.3, 0.3], [0.0, 0.7, 0.2]] {
            let (h, s, v) = rgb_to_hsv(c[0], c[1], c[2]);
            let back = hsv_to_rgb(h, s, v);
            for i in 0..3 {
                assert!((back[i] - c[i]).abs() < 1e-5, "{c:?} -> {back:?}");
            }
        }
    }
    #[test]
    fn default_curve_is_monotonic_and_anchored() {
        assert_eq!(default_curve(0.0), 0.0);
        assert!(default_curve(1.0) > 0.99);
        let mut last = -1.0;
        for i in 0..=255 {
            let v = default_curve(i as f32 / 255.0);
            assert!(v >= last);
            last = v;
        }
    }
}
