//! Develop a DNG's raw sensor data, for DNGs that carry no full preview (Adobe DNG
//! Converter's "preview: none/small", e.g. DNG 1.7 files with only a 256 px thumbnail).
//!
//! Follows the DNG spec's colour pipeline with the profile embedded in the file
//! (usually Adobe Standard): black/white levels → demosaic → as-shot white balance →
//! ForwardMatrix to XYZ D50 → ProPhoto → HueSatMap → baseline exposure → LookTable →
//! tone curve → sRGB. Close to Lightroom's default rendering, not identical.

use crate::media::{Entry, Tiff, open_tiff};
use image::RgbImage;
use rayon::prelude::*;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

// ---------- reading tags ----------

fn type_size(ty: u16) -> usize {
    match ty {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => 0,
    }
}

/// Any numeric tag as f64s (BYTE/SHORT/LONG/RATIONAL/SRATIONAL/FLOAT/DOUBLE).
pub(crate) fn reals<R: Read + Seek>(t: &Tiff, r: &mut R, e: &Entry) -> Vec<f64> {
    let sz = type_size(e.ty);
    let n = (e.count as usize).min(1 << 20);
    if sz == 0 || n == 0 {
        return vec![];
    }
    let bytes = if sz * n <= 4 {
        e.val[..sz * n].to_vec()
    } else {
        let mut b = vec![0u8; sz * n];
        if r.seek(SeekFrom::Start(t.base + t.u32(e.val) as u64)).is_err() || r.read_exact(&mut b).is_err() {
            return vec![];
        }
        b
    };
    let u16_ = |c: &[u8]| t.u16([c[0], c[1]]);
    let u32_ = |c: &[u8]| t.u32([c[0], c[1], c[2], c[3]]);
    bytes
        .chunks_exact(sz)
        .map(|c| match e.ty {
            1 | 7 => c[0] as f64,
            6 => c[0] as i8 as f64,
            3 => u16_(c) as f64,
            8 => u16_(c) as i16 as f64,
            4 | 13 => u32_(c) as f64,
            9 => u32_(c) as i32 as f64,
            5 => {
                let d = u32_(&c[4..]);
                if d == 0 { 0.0 } else { u32_(c) as f64 / d as f64 }
            }
            10 => {
                let d = u32_(&c[4..]) as i32;
                if d == 0 { 0.0 } else { u32_(c) as i32 as f64 / d as f64 }
            }
            11 => f32::from_bits(u32_(c)) as f64,
            12 => {
                let a: [u8; 8] = c.get(..8).and_then(|s| s.try_into().ok()).unwrap_or_default();
                let v = if t.le { u64::from_le_bytes(a) } else { u64::from_be_bytes(a) };
                f64::from_bits(v)
            }
            _ => 0.0,
        })
        .collect()
}

struct Ifd<'a, R: Read + Seek> {
    t: &'a Tiff,
    e: Vec<Entry>,
    r: std::cell::RefCell<R>,
}

impl<R: Read + Seek> Ifd<'_, R> {
    fn get(&self, tag: u16) -> Vec<f64> {
        match self.e.iter().find(|e| e.tag == tag) {
            Some(e) => reals(self.t, &mut *self.r.borrow_mut(), e),
            None => vec![],
        }
    }
    fn one(&self, tag: u16) -> Option<f64> {
        self.get(tag).first().copied()
    }
}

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
fn m3(v: &[f64]) -> Option<M3> {
    (v.len() >= 9).then(|| [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]])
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
    fn new(dims: &[f64], data: Vec<f64>, encoding: Option<f64>) -> Option<HsvTable> {
        // Real profiles are at most 90×30×… ; a damaged file can claim anything (NaN, 2^63).
        let dim = |v: f64, max: usize| (v.is_finite() && v >= 0.0 && v <= max as f64).then_some(v as usize);
        let (hues, sats, vals) = (dim(*dims.first()?, 360)?, dim(*dims.get(1)?, 64)?, dim(*dims.get(2).unwrap_or(&1.0), 64)?.max(1));
        let n = hues.checked_mul(sats)?.checked_mul(vals)?.checked_mul(3)?;
        if hues == 0 || sats < 2 || data.len() != n {
            return None;
        }
        Some(HsvTable { hues, sats, vals, data: data.iter().map(|&v| v as f32).collect(), srgb_vals: encoding == Some(1.0) })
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

struct Raw {
    /// The whole raw image as stored (u16), `stride` samples per row.
    data: Vec<u16>,
    stride: usize,
    /// Default crop: offset into `data` and size.
    ox: usize,
    oy: usize,
    w: usize,
    h: usize,
    /// Black level and 1/(white − black) per CFA position (crop coordinates, [y & 1][x & 1]).
    black: [[f32; 2]; 2],
    scale: [[f32; 2]; 2],
    /// Colour (0 R, 1 G, 2 B) at [y & 1][x & 1].
    cfa: [[u8; 2]; 2],
}

fn read_cfa<R: Read + Seek>(t: &Tiff, r: &mut R, sub: &[Entry]) -> Option<Raw> {
    let get = |tag: u16| sub.iter().find(|e| e.tag == tag);
    let width = t.int(get(0x0100)?) as usize;
    let height = t.int(get(0x0101)?) as usize;
    if t.int(get(0x0103)?) != 7 {
        return None; // only lossless JPEG CFA for now
    }
    let tw = t.int(get(0x0142)?) as usize;
    let th = t.int(get(0x0143)?) as usize;
    // Sanity before any allocation: a damaged or hostile header can claim anything.
    if tw == 0 || th == 0 || width == 0 || height == 0 || width.checked_mul(height)? > 400_000_000 || tw.checked_mul(th)? > 64 << 20 {
        return None;
    }
    let offs = reals(t, r, get(0x0144)?);
    let lens = reals(t, r, get(0x0145)?);
    let pat = reals(t, r, get(0x828E)?);
    let dim = get(0x828D).map(|e| reals(t, r, e)).unwrap_or(vec![2.0, 2.0]);
    if dim != [2.0, 2.0] || pat.len() != 4 || pat.iter().any(|&c| !(0.0..=2.0).contains(&c)) {
        return None; // RGB Bayer only (CMYG and other CFAs aren't developed)
    }
    let black_v = get(0xC61A).map(|e| reals(t, r, e)).unwrap_or_default();
    let white = get(0xC61D).map(|e| reals(t, r, e)).and_then(|v| v.first().copied()).unwrap_or(65535.0);
    // Sizes from tags: whole pixels inside the image, or the file is refused (a damaged header can
    // claim 1e30 or NaN; `as usize` would saturate and the sums below overflow).
    let px = |v: f64, max: usize| (v.is_finite() && v >= 0.0 && v <= max as f64).then_some(v as usize);
    let area = get(0xC68D).map(|e| reals(t, r, e)).unwrap_or_default(); // top, left, bottom, right
    let (at, al, ab, ar) = if area.len() == 4 {
        (px(area[0], height)?, px(area[1], width)?, px(area[2], height)?, px(area[3], width)?)
    } else {
        (0, 0, height, width)
    };
    let co = get(0xC61F).map(|e| reals(t, r, e)).unwrap_or_default();
    let cs = get(0xC620).map(|e| reals(t, r, e)).unwrap_or_default();
    let (cx, cy) = if co.len() == 2 { (px(co[0], width)?, px(co[1], height)?) } else { (0, 0) };
    let aw = ar.checked_sub(al)?;
    let ah = ab.checked_sub(at)?;
    let (cw, ch) = if cs.len() == 2 { (px(cs[0], width)?, px(cs[1], height)?) } else { (aw.checked_sub(cx)?, ah.checked_sub(cy)?) };
    if cw == 0 || ch == 0 {
        return None;
    }

    // One read for the whole span of tiles (they're stored together), then slice.
    let across = width.div_ceil(tw);
    let down = height.div_ceil(th);
    // Exactly one tile per slot: more (or repeated offsets) would be decoded for nothing.
    if offs.is_empty() || offs.len() != lens.len() || offs.len() > across.checked_mul(down)? {
        return None;
    }
    let lo = offs.iter().copied().fold(f64::MAX, f64::min) as u64;
    let hi = offs.iter().zip(&lens).map(|(o, l)| (o + l) as u64).max()?;
    if hi <= lo || hi - lo > 1 << 30 {
        return None;
    }
    let mut span = vec![0u8; (hi - lo) as usize];
    r.seek(SeekFrom::Start(t.base + lo)).ok()?;
    r.read_exact(&mut span).ok()?;
    let blobs: Vec<&[u8]> = offs
        .iter()
        .zip(&lens)
        .map(|(&o, &l)| span.get((o as u64 - lo) as usize..(o as u64 - lo + l as u64) as usize))
        .collect::<Option<_>>()?;
    // Each tile holds at most tw×th samples per sample-per-pixel.
    let spp = get(0x0115).map(|e| t.int(e) as usize).unwrap_or(1).clamp(1, 4);
    let max_tile = tw.checked_mul(th)?.checked_mul(spp)?;
    let mut full = vec![0u16; width.checked_mul(height)?];
    // Decode a band of tiles at a time (in parallel across bands) and copy each tile into the frame
    // as soon as it's decoded, so memory stays at the frame plus one tile per thread.
    full.par_chunks_mut(width * th).enumerate().try_for_each(|(band, rows)| -> Option<()> {
        let ty = band * th;
        for col in 0..across {
            let Some(blob) = blobs.get(band * across + col) else { break };
            let tile = crate::ljpeg::decode_limited(blob, max_tile)?;
            let samples = tile.width * tile.components;
            if samples < tw.min(width) || tile.height == 0 {
                return None; // a tile smaller than its slot
            }
            let tx = col * tw;
            let n = samples.min(tw).min(width.saturating_sub(tx));
            for y in 0..tile.height.min(th).min(height - ty) {
                rows[y * width + tx..y * width + tx + n].copy_from_slice(tile.data.get(y * samples..y * samples + n)?);
            }
        }
        Some(())
    })?;
    drop(span);
    // Black level per CFA position (BlackLevelRepeatDim is 1x1 or 2x2 in practice).
    let (ox, oy) = (al.checked_add(cx)?, at.checked_add(cy)?);
    let black_at = |x: usize, y: usize| -> f32 {
        let (sx, sy) = (ox + x - al, oy + y - at);
        match black_v.len() {
            0 => 0.0,
            4 => black_v[(sy & 1) * 2 + (sx & 1)] as f32,
            _ => black_v[0] as f32,
        }
    };
    let black = [[black_at(0, 0), black_at(1, 0)], [black_at(0, 1), black_at(1, 1)]];
    let scale = black.map(|r| r.map(|b| 1.0 / (white as f32 - b).max(1.0)));
    if ox.checked_add(cw)? > width || oy.checked_add(ch)? > height {
        return None;
    }
    let p = |x: usize, y: usize| pat[((y + oy - at) & 1) * 2 + ((x + ox - al) & 1)] as u8;
    Some(Raw { data: full, stride: width, ox, oy, w: cw, h: ch, black, scale, cfa: [[p(0, 0), p(1, 0)], [p(0, 1), p(1, 1)]] })
}

impl Raw {
    #[inline]
    fn at(&self, x: usize, y: usize) -> f32 {
        let v = self.data[(self.oy + y) * self.stride + self.ox + x] as f32;
        ((v - self.black[y & 1][x & 1]) * self.scale[y & 1][x & 1]).max(0.0)
    }
    /// Camera RGB of output pixel (x, y): `block` = 1 → bilinear demosaic at full size;
    /// 2, 4, 8… → the average of a block×block patch (no interpolation, cheap and clean).
    #[inline]
    fn pixel(&self, x: usize, y: usize, block: usize) -> [f32; 3] {
        let mut acc = [0f32; 3];
        let mut n = [0f32; 3];
        if block >= 2 {
            for yy in y * block..(y * block + block).min(self.h) {
                for xx in x * block..(x * block + block).min(self.w) {
                    let c = self.cfa[yy & 1][xx & 1] as usize;
                    acc[c] += self.at(xx, yy);
                    n[c] += 1.0;
                }
            }
            return [0, 1, 2].map(|c| if n[c] > 0.0 { acc[c] / n[c] } else { 0.0 });
        }
        let own = self.cfa[y & 1][x & 1] as usize;
        for dy in -1i32..=1 {
            for dx in -1i32..=1 {
                let (xx, yy) = (x as i32 + dx, y as i32 + dy);
                if (dx == 0 && dy == 0) || xx < 0 || yy < 0 || xx >= self.w as i32 || yy >= self.h as i32 {
                    continue;
                }
                let (xx, yy) = (xx as usize, yy as usize);
                let c = self.cfa[yy & 1][xx & 1] as usize;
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
    let (mut f, t) = open_tiff(path)?;
    let e0 = t.ifd(&mut f, t.ifd0);
    let sub_offs = e0.iter().find(|e| e.tag == 0x014A).map(|e| t.ints(&mut f, e)).unwrap_or_default();
    // The raw image: IFD0 itself or a SubIFD with NewSubfileType 0 and CFA photometric.
    let mut cfa_ifd = None;
    for off in std::iter::once(t.ifd0).chain(sub_offs) {
        let e = t.ifd(&mut f, off);
        let ty = e.iter().find(|x| x.tag == 0x00FE).map(|x| t.int(x)).unwrap_or(0);
        let ph = e.iter().find(|x| x.tag == 0x0106).map(|x| t.int(x)).unwrap_or(0);
        if ty == 0 && ph == 32803 {
            cfa_ifd = Some(e);
            break;
        }
    }
    let raw = read_cfa(&t, &mut f, &cfa_ifd?)?;
    let ifd = Ifd { t: &t, e: e0, r: std::cell::RefCell::new(f) };

    // White balance and camera → XYZ D50.
    let neutral = ifd.get(0xC628);
    let neutral = if neutral.len() == 3 { [neutral[0], neutral[1], neutral[2]] } else { [1.0, 1.0, 1.0] };
    let cm1 = m3(&ifd.get(0xC621));
    let cm2 = m3(&ifd.get(0xC622));
    let fm1 = m3(&ifd.get(0xC714));
    let fm2 = m3(&ifd.get(0xC715));
    let t1 = illuminant_temp(ifd.one(0xC65A).unwrap_or(21.0));
    let t2 = illuminant_temp(ifd.one(0xC65B).unwrap_or(21.0));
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

    let hue_sat = HsvTable::new(
        &ifd.get(0xC6F9),
        {
            // Two maps (one per illuminant) → blend like the matrices.
            let a = ifd.get(0xC6FA);
            let b = ifd.get(0xC6FB);
            if a.len() == b.len() && !b.is_empty() {
                a.iter().zip(&b).map(|(x, y)| x * w + y * (1.0 - w)).collect()
            } else if !a.is_empty() {
                a
            } else {
                b
            }
        },
        ifd.one(0xC7A3),
    );
    let look = HsvTable::new(&ifd.get(0xC725), ifd.get(0xC726), ifd.one(0xC7A4));
    let exposure = ifd.one(0xC62A).unwrap_or(0.0) + if look.is_some() { ifd.one(0xC7A5).unwrap_or(0.0) } else { 0.0 };
    let gain = 2f32.powf(exposure as f32);
    // ProfileToneCurve: x0, y0, x1, y1, … (real ones have a few hundred points; a damaged file
    // can claim a million, so more than 4096 is refused and the curve treated as absent).
    let curve = ifd.get(0xC6FC);
    let curve = if curve.len() / 2 > 4096 || curve.iter().any(|v| !v.is_finite()) { vec![] } else { curve };
    let pts: Vec<(f32, f32)> = curve.as_chunks::<2>().0.iter().map(|c| (c[0] as f32, c[1] as f32)).collect();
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
    let has_curve = curve.len() >= 4;
    let enc: Vec<u8> = (0..=4096)
        .map(|i| {
            let g = srgb_gamma(i as f32 / 4096.0);
            ((if has_curve { g } else { default_curve(g) }) * 255.0).round() as u8
        })
        .collect();

    // Full-size demosaic only when the caller wants (nearly) full size; otherwise
    // average the largest power-of-two blocks that still give at least `max` px.
    let long = raw.w.max(raw.h);
    let block = if (max as usize) * 2 > long + 2 {
        1
    } else {
        let mut b = 2usize;
        while b < 1 << 16 && long / (b * 2) >= max as usize {
            b *= 2;
        }
        b
    };
    let (w0, h0) = (raw.w / block.max(1), raw.h / block.max(1));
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
