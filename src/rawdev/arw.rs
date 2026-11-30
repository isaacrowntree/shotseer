//! Sony ARW sensor data, read in-house (ADR 0023): the raw SubIFD's mosaic in its three storage
//! formats, plus what developing it needs from the same IFD (black and white levels, as-shot white
//! balance, the CFA pattern and the camera's default crop).
//!
//! * **Lossless compressed** (compression 7, A1 / A7 IV / A7 V and later): 512×512 tiles, each a
//!   lossless JPEG of 4 components holding one 2×2 CFA quad per sample (as LibRaw's
//!   `sony_ljpeg_load_raw` lays them out), decoded by [`crate::ljpeg`].
//! * **Uncompressed** (compression 1): 16-bit little-endian samples.
//! * **Compressed** (compression 32767, 8 bits per sample, "ARW2"): 16 pixels of one colour in 128
//!   bits (an 11-bit max and min, their positions, and 14 seven-bit deltas shifted by the block's
//!   range), expanded to 14 bits by the file's `SonyToneCurve`. The layout is the one dcraw documents.
//!
//! Older bodies keep black level and white balance only in the encrypted SR2 block; those files
//! aren't read here (None), so they fall back to Core Image on a Mac and to the camera's picture
//! elsewhere.

use crate::media::{Entry, Tiff, open_tiff};
use rayon::prelude::*;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The mosaic and how to read it.
pub struct Mosaic {
    /// Samples as stored, `stride` per row.
    pub data: Vec<u16>,
    pub stride: usize,
    /// The camera's default crop inside `data`.
    pub ox: usize,
    pub oy: usize,
    pub w: usize,
    pub h: usize,
    /// Black level per CFA position ([y & 1][x & 1] of the crop) and the white level.
    pub black: [[f32; 2]; 2],
    pub white: f32,
    /// Colour (0 R, 1 G, 2 B) at [y & 1][x & 1] of the crop.
    pub cfa: [[u8; 2]; 2],
    /// As-shot white balance gains for R, G, B (green 1).
    pub wb: [f32; 3],
}

fn reals<R: Read + Seek>(t: &Tiff, r: &mut R, e: Option<&Entry>) -> Vec<f64> {
    e.map(|e| crate::dng::reals(t, r, e)).unwrap_or_default()
}

/// The raw IFD of an ARW: IFD0's SubIFD (or IFD0 itself) whose photometric is CFA.
fn raw_ifd<R: Read + Seek>(t: &Tiff, r: &mut R) -> Option<Vec<Entry>> {
    let e0 = t.ifd(r, t.ifd0);
    let subs = e0.iter().find(|e| e.tag == 0x014A).map(|e| t.ints(r, e)).unwrap_or_default();
    std::iter::once(e0).chain(subs.into_iter().map(|o| t.ifd(r, o))).find(|e| {
        e.iter().find(|x| x.tag == 0x0106).is_some_and(|x| t.int(x) == 32803)
            && e.iter().find(|x| x.tag == 0x0103).is_some_and(|x| matches!(t.int(x), 1 | 7 | 32767))
    })
}

/// Is this a Sony file whose sensor data this module reads? (Header only, no pixels.)
pub fn readable(path: &Path) -> bool {
    let Some((mut f, t)) = open_tiff(path) else { return false };
    let Some(ifd) = raw_ifd(&t, &mut f) else { return false };
    let has = |tag| ifd.iter().any(|e| e.tag == tag);
    is_sony(path) && has(0x7310) && has(0x7313) && has(0x828E)
}

fn is_sony(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("arw") || e.eq_ignore_ascii_case("sr2"))
}

/// Read the mosaic. None for anything unexpected (other formats, damaged or hostile headers).
pub fn read(path: &Path) -> Option<Mosaic> {
    if !is_sony(path) {
        return None;
    }
    let (mut f, t) = open_tiff(path)?;
    let ifd = raw_ifd(&t, &mut f)?;
    let get = |tag: u16| ifd.iter().find(|e| e.tag == tag);
    let width = t.int(get(0x0100)?) as usize;
    let height = t.int(get(0x0101)?) as usize;
    if width < 16 || height < 16 || width.checked_mul(height)? > 400_000_000 {
        return None;
    }
    let comp = t.int(get(0x0103)?);
    let bps = get(0x0102).map(|e| t.int(e)).unwrap_or(16);
    let black_v = reals(&t, &mut f, get(0x7310));
    let wb_v = reals(&t, &mut f, get(0x7313)); // WB_RGGBLevels
    let pat = reals(&t, &mut f, get(0x828E));
    if black_v.len() != 4 || wb_v.len() != 4 || pat.len() != 4 || pat.iter().any(|&c| !(0.0..=2.0).contains(&c)) {
        return None;
    }
    let white = reals(&t, &mut f, get(0xC61D)).first().copied().unwrap_or(16383.0) as f32;
    let data = match comp {
        7 => lossless(&t, &mut f, get(0x0142)?, get(0x0143)?, get(0x0144)?, get(0x0145)?, width, height)?,
        1 => uncompressed(&t, &mut f, &ifd, width, height, bps)?,
        32767 if bps == 8 => arw2(&t, &mut f, &ifd, width, height)?,
        _ => return None,
    };
    let px = |v: f64, max: usize| (v.is_finite() && v >= 0.0 && v <= max as f64).then_some(v as usize);
    let co = reals(&t, &mut f, get(0xC61F));
    let cs = reals(&t, &mut f, get(0xC620));
    let (ox, oy) = if co.len() == 2 { (px(co[0], width)?, px(co[1], height)?) } else { (0, 0) };
    let (w, h) = if cs.len() == 2 { (px(cs[0], width)?, px(cs[1], height)?) } else { (width - ox, height - oy) };
    if w < 16 || h < 16 || ox + w > width || oy + h > height {
        return None;
    }
    // Black level and CFA in the order of the whole frame, re-indexed to the crop's origin.
    let at = |v: &[f64], x: usize, y: usize| v[((y + oy) & 1) * 2 + ((x + ox) & 1)];
    let black = [[at(&black_v, 0, 0) as f32, at(&black_v, 1, 0) as f32], [at(&black_v, 0, 1) as f32, at(&black_v, 1, 1) as f32]];
    let cfa = [[at(&pat, 0, 0) as u8, at(&pat, 1, 0) as u8], [at(&pat, 0, 1) as u8, at(&pat, 1, 1) as u8]];
    let g = ((wb_v[1] + wb_v[2]) / 2.0).max(1.0);
    let wb = [wb_v[0] / g, 1.0, wb_v[3] / g].map(|v| if v.is_finite() && v > 0.1 && v < 10.0 { v as f32 } else { 1.0 });
    // White well above black (NaN fails too).
    if white.is_nan() || white <= black_v.iter().copied().fold(0.0, f64::max) as f32 + 64.0 {
        return None;
    }
    Some(Mosaic { data, stride: width, ox, oy, w, h, black, white, cfa, wb })
}

/// Compression 7: tiles of lossless JPEG, 4 components = one 2×2 quad per sample.
#[allow(clippy::too_many_arguments)]
fn lossless<R: Read + Seek>(
    t: &Tiff,
    r: &mut R,
    tw: &Entry,
    th: &Entry,
    offs: &Entry,
    lens: &Entry,
    width: usize,
    height: usize,
) -> Option<Vec<u16>> {
    let (tw, th) = (t.int(tw) as usize, t.int(th) as usize);
    if tw < 2 || th < 2 || tw % 2 != 0 || th % 2 != 0 || tw.checked_mul(th)? > 16 << 20 {
        return None;
    }
    let offs = crate::dng::reals(t, r, offs);
    let lens = crate::dng::reals(t, r, lens);
    let (across, down) = (width.div_ceil(tw), height.div_ceil(th));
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
    let mut full = vec![0u16; width * height];
    full.par_chunks_mut(width * th).enumerate().try_for_each(|(band, rows)| -> Option<()> {
        let ty = band * th;
        let band_h = (height - ty).min(th);
        for col in 0..across {
            let Some(blob) = blobs.get(band * across + col) else { break };
            let tile = crate::ljpeg::decode_limited(blob, tw * th)?;
            if tile.components != 4 || tile.width * 2 < tw.min(width - col * tw) || tile.height * 2 < band_h {
                return None;
            }
            let tx = col * tw;
            let n = (tw).min(width - tx) / 2;
            for jy in 0..band_h / 2 {
                let src = tile.data.get(jy * tile.width * 4..(jy * tile.width + n) * 4)?;
                let (y0, y1) = (2 * jy * width + tx, (2 * jy + 1) * width + tx);
                for (jx, q) in src.as_chunks::<4>().0.iter().enumerate() {
                    rows[y0 + 2 * jx] = q[0];
                    rows[y0 + 2 * jx + 1] = q[1];
                    rows[y1 + 2 * jx] = q[2];
                    rows[y1 + 2 * jx + 1] = q[3];
                }
            }
        }
        Some(())
    })?;
    Some(full)
}

/// The image's one strip (Sony writes the raw as a single strip).
fn strip<R: Read + Seek>(t: &Tiff, r: &mut R, ifd: &[Entry], want: usize) -> Option<Vec<u8>> {
    let get = |tag: u16| ifd.iter().find(|e| e.tag == tag);
    let off = t.int(get(0x0111)?) as u64;
    let len = (t.int(get(0x0117)?) as usize).max(want);
    if len > 1 << 30 {
        return None;
    }
    let mut b = vec![0u8; want];
    r.seek(SeekFrom::Start(t.base + off)).ok()?;
    r.read_exact(&mut b).ok()?;
    let _ = len;
    Some(b)
}

/// Compression 1: 16-bit little-endian samples.
fn uncompressed<R: Read + Seek>(t: &Tiff, r: &mut R, ifd: &[Entry], width: usize, height: usize, bps: u32) -> Option<Vec<u16>> {
    if !(12..=16).contains(&bps) {
        return None;
    }
    let b = strip(t, r, ifd, width * height * 2)?;
    Some(b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect())
}

/// `SonyToneCurve` (0x7010): four knees that expand the 11-bit codes to 14 bits.
fn arw2_curve<R: Read + Seek>(t: &Tiff, r: &mut R, ifd: &[Entry]) -> Vec<u16> {
    let k = ifd.iter().find(|e| e.tag == 0x7010).map(|e| crate::dng::reals(t, r, e)).unwrap_or_default();
    let mut knees = [0usize, 0, 0, 0, 0, 4095];
    if k.len() == 4 {
        for (i, v) in k.iter().enumerate() {
            knees[i + 1] = ((*v as usize) >> 2) & 0xfff;
        }
    }
    let mut curve: Vec<u16> = (0..0x4001u32).map(|i| i as u16).collect();
    for i in 0..5 {
        for j in knees[i] + 1..=knees[i + 1].min(0x4000) {
            curve[j] = curve[j - 1].saturating_add(1 << i);
        }
    }
    curve
}

/// Compression 32767 at 8 bits per sample: blocks of 16 same-coloured pixels in 16 bytes.
fn arw2<R: Read + Seek>(t: &Tiff, r: &mut R, ifd: &[Entry], width: usize, height: usize) -> Option<Vec<u16>> {
    let curve = arw2_curve(t, r, ifd);
    let b = strip(t, r, ifd, width * height)?;
    let mut out = vec![0u16; width * height];
    out.par_chunks_mut(width).zip(b.par_chunks(width)).for_each(|(row, src)| decode_arw2_row(src, row, &curve));
    Some(out)
}

/// One row of ARW2 blocks: each 16 bytes hold 16 pixels of one colour, two columns apart; a block
/// pair covers 32 columns (the even ones, then the odd ones).
pub(crate) fn decode_arw2_row(src: &[u8], row: &mut [u16], curve: &[u16]) {
    let width = row.len();
    let mut col = 0usize;
    let mut dp = 0usize;
    while col + 30 < width && dp + 16 <= src.len() {
        let d = &src[dp..dp + 16];
        let val = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let max = (val & 0x7ff) as u16;
        let min = ((val >> 11) & 0x7ff) as u16;
        let imax = ((val >> 22) & 0x0f) as usize;
        let imin = ((val >> 26) & 0x0f) as usize;
        let mut sh = 0;
        while sh < 4 && (0x80u16 << sh) <= max.saturating_sub(min) {
            sh += 1;
        }
        let mut bit = 30usize;
        for i in 0..16 {
            let p = if i == imax {
                max
            } else if i == imin {
                min
            } else {
                // (A block whose max and min share a position has 15 deltas: the last reads past it.)
                let byte = bit >> 3;
                let word = u16::from_le_bytes([*d.get(byte).unwrap_or(&0), *d.get(byte + 1).unwrap_or(&0)]);
                let v = ((((word >> (bit & 7)) & 0x7f) << sh) + min).min(0x7ff);
                bit += 7;
                v
            };
            if let Some(o) = row.get_mut(col + 2 * i) {
                *o = curve[((p as usize) << 1).min(curve.len() - 1)];
            }
        }
        col += 32;
        // After the even columns' block comes the odd columns' (col - 31), then the next pair.
        col -= if col & 1 == 1 { 1 } else { 31 };
        dp += 16;
    }
}

#[cfg(test)]
mod tests {
    /// One ARW2 block: the max and min land at their positions, the rest are min + delta << shift,
    /// every other column, through the tone curve.
    #[test]
    fn an_arw2_block_decodes() {
        // max 1000, min 200 (range 800 → shift 3), imax 2, imin 5, deltas 0..13 (×8 + 200).
        let (max, min, imax, imin) = (1000u32, 200u32, 2u32, 5u32);
        let mut bits: u128 = (max | min << 11 | imax << 22 | imin << 26) as u128;
        let mut want = [0u16; 16];
        let mut pos = 30;
        let mut k = 0u16;
        for (i, w) in want.iter_mut().enumerate() {
            *w = match i as u32 {
                x if x == imax => max as u16,
                x if x == imin => min as u16,
                _ => {
                    bits |= (k as u128) << pos;
                    pos += 7;
                    k += 1;
                    (((k - 1) << 3) + min as u16).min(0x7ff)
                }
            };
        }
        let mut src = bits.to_le_bytes().to_vec();
        src.extend_from_slice(&[0u8; 16]); // the odd columns' block: all zero
        let curve: Vec<u16> = (0..0x4001u32).map(|i| i as u16).collect();
        let mut row = vec![0u16; 64];
        super::decode_arw2_row(&src, &mut row, &curve);
        for (i, w) in want.iter().enumerate() {
            assert_eq!(row[2 * i], w << 1, "pixel {i}");
        }
    }
}
