//! A raw file's sensor data as the develop needs it (ADR 0023 and its addendum): the Bayer mosaic,
//! black and white levels, the as-shot white balance, the CFA pattern and the camera's default crop,
//! read by LightCraft's `craft-raw` (containers and decompression for Sony ARW/SR2/SRF, Nikon NEF/NRW,
//! Canon CR2/CR3, Fujifilm RAF, Panasonic RW2, Olympus ORF, Pentax PEF, Samsung SRW and DNG).
//!
//! What it gives, [`Mosaic`], is what the in-house decoder gave before, sample for sample on Sony's
//! ARWs: the develop ([`super::demosaic`], [`super::fit`]) is Shotseer's. Sony's M and S sizes come
//! as linear RGB ([`Mosaic::rgb`]: no demosaic), and so do Fujifilm's X-Trans raws, demosaiced by
//! LightCraft's `craft-develop` ([`xtrans`]). Anything else that isn't one sample per pixel on a 2×2
//! Bayer pattern with square pixels (linear DNGs, Foveon, the F828's four colours) is refused, and so
//! is a raw without an as-shot white balance: those fall back to Core Image on a Mac and to the
//! camera's picture elsewhere.

use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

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
    /// As-shot white balance gains for R, G, B (green 1); all 1 when the file has none (`dng`).
    pub wb: [f32; 3],
    /// Linear RGB already demosaiced and white balanced (Sony's M and S sizes of lossless
    /// compressed raw: linear YCbCr, which craft-raw turns into RGB), three samples a pixel
    /// (`data[(y * stride + x) * 3 + c]`); `cfa` means nothing then and the develop skips demosaicing.
    pub rgb: bool,
}

/// The formats this route develops (DNG has its own rule: `dng.rs`).
fn developed_format(f: craft_raw::RawFormat) -> bool {
    use craft_raw::RawFormat as F;
    matches!(f, F::Arw | F::Nef | F::Nrw | F::Cr2 | F::Cr3 | F::Raf | F::Rw2 | F::Orf | F::Pef | F::Srw)
}

/// What the header check and earlier reads said about a file, by path, size and time: a file this
/// process failed to read (a compressed ORF) isn't offered again.
type Seen = HashMap<PathBuf, (u64, Option<SystemTime>, bool)>;
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()))
}

fn remember(path: &Path, ok: bool) {
    if let Some((len, time)) = stamp(path) {
        SEEN.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashMap::new).insert(path.to_path_buf(), (len, time, ok));
    }
}

/// Is this a raw whose sensor data this module reads? From the first MB (the container's headers),
/// then from what reading it found; no pixels.
pub fn readable(path: &Path) -> bool {
    let Some((len, time)) = stamp(path) else { return false };
    if let Some(&(l, t, ok)) = SEEN.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|s| s.get(path))
        && (l, t) == (len, time)
    {
        return ok;
    }
    let ok = head(path, 1 << 20).and_then(|b| craft_raw::probe(&b)).is_some_and(developed_format);
    remember(path, ok);
    ok
}

fn head(path: &Path, n: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut b = vec![];
    std::fs::File::open(path).ok()?.take(n).read_to_end(&mut b).ok()?;
    Some(b)
}

/// Read the mosaic of a raw this route develops. None for anything else (other formats, damaged or
/// hostile files; remembered, see [`readable`]).
pub fn read(path: &Path) -> Option<Mosaic> {
    let m = decode(path).filter(|r| developed_format(r.format)).filter(has_wb).and_then(mosaic);
    if m.is_none() {
        remember(path, false);
    }
    m
}

/// craft-raw's decode of the whole file.
pub(crate) fn decode(path: &Path) -> Option<craft_raw::RawImage> {
    let bytes = std::fs::read(path).ok()?;
    craft_raw::decode(&bytes).map_err(|e| tracing::debug!("{}: raw data not read: {e}", path.display())).ok()
}

fn has_wb(r: &craft_raw::RawImage) -> bool {
    r.wb_multipliers.is_some() || r.color.as_shot_neutral.is_some()
}

/// craft-raw's image as a [`Mosaic`]: one sample per pixel on a 2×2 Bayer pattern, square pixels;
/// the default crop inside the active area (the whole active area when the crop is degenerate).
pub(crate) fn mosaic(mut r: craft_raw::RawImage) -> Option<Mosaic> {
    r.apply_linearization();
    if r.cpp == 1 && r.cfa.as_ref().is_some_and(|c| !c.is_bayer() && c.width == 6 && c.height == 6) {
        return xtrans(&r);
    }
    // Sony's M / S sizes: linear RGB, white balanced (unit multipliers), one black for all.
    let rgb = r.format == craft_raw::RawFormat::Arw && r.cpp == 3 && r.cfa.is_none();
    let cfa = if rgb { craft_raw::Cfa::bayer("RGGB")? } else { r.cfa.clone().filter(|c| c.is_bayer())? };
    let cpp = if rgb { 3 } else { 1 };
    if r.cpp != cpp || (r.pixel_aspect - 1.0).abs() > 0.01 || r.black.repeat_rows > 2 || r.black.repeat_cols > 2 {
        return None;
    }
    let a = r.active_area;
    let c = r.crop.clipped(a.width, a.height);
    let c = if c.width >= 16 && c.height >= 16 { c } else { craft_raw::Rect::new(0, 0, a.width, a.height) };
    let (ox, oy, w, h) = (a.x + c.x, a.y + c.y, c.width, c.height);
    if w < 16 || h < 16 || ox + w > r.width || oy + h > r.height {
        return None;
    }
    // The black level's repeat at the crop's origin (anchored at the active area); its per-row and
    // per-column deltas are folded into the samples below.
    let repeat = craft_raw::BlackLevel { delta_h: vec![], delta_v: vec![], ..r.black.clone() };
    let at = |x: usize, y: usize| repeat.at(c.x + x, c.y + y, 0, cpp);
    let black = [[at(0, 0), at(1, 0)], [at(0, 1), at(1, 1)]];
    // The CFA is anchored at the full data's (0, 0).
    let cfa = [[cfa.color_at(ox, oy), cfa.color_at(ox + 1, oy)], [cfa.color_at(ox, oy + 1), cfa.color_at(ox + 1, oy + 1)]];
    let white = r.white_at(0);
    if white.is_nan() || white <= black.iter().flatten().copied().fold(0.0, f32::max) + 64.0 {
        return None;
    }
    let neutral = || {
        let n = r.color.as_shot_neutral?;
        n.iter().all(|v| v.is_finite() && *v > 0.0).then(|| [n[1] / n[0], 1.0, n[1] / n[2]].map(|v| v as f32))
    };
    let wb = r.wb_multipliers.or_else(neutral).unwrap_or([1.0; 3]).map(|v| if v.is_finite() && v > 0.1 && v < 10.0 { v } else { 1.0 });
    let craft_raw::RawData::U16(mut data) = r.data else { return None };
    let (dh, dv) = (&r.black.delta_h, &r.black.delta_v);
    if dh.iter().chain(dv).any(|d| *d != 0.0) {
        if rgb {
            return None;
        }
        data.par_chunks_mut(r.width).skip(a.y).take(a.height).enumerate().for_each(|(y, row)| {
            let d_row = dv.get(y).copied().unwrap_or(0.0);
            for (x, v) in row[a.x..a.x + a.width].iter_mut().enumerate() {
                let d = d_row + dh.get(x).copied().unwrap_or(0.0);
                *v = (*v as f32 - d).round().clamp(0.0, 65535.0) as u16;
            }
        });
    }
    if data.len() != r.width * r.height * cpp {
        return None;
    }
    Some(Mosaic { data, stride: r.width, ox, oy, w, h, black, white, cfa, wb, rgb })
}

/// An X-Trans raw (Fujifilm's 6×6 pattern) as linear RGB: craft-develop's sensor stage (levels, the as-shot
/// white balance applied before its X-Trans demosaic and taken off again after, the camera's default crop),
/// handed over like Sony's M and S sizes ([`Mosaic::rgb`]): the develop levels it and applies the white
/// balance; the camera match and everything after are Shotseer's as for any raw.
fn xtrans(r: &craft_raw::RawImage) -> Option<Mosaic> {
    use craft_develop::sensor::{RawDevelopExt, demosaic::Method};
    if (r.pixel_aspect - 1.0).abs() > 0.01 {
        return None;
    }
    let neutral = || {
        let n = r.color.as_shot_neutral?;
        n.iter().all(|v| v.is_finite() && *v > 0.0).then(|| [n[1] / n[0], 1.0, n[1] / n[2]].map(|v| v as f32))
    };
    let wb = r.wb_multipliers.or_else(neutral)?;
    let wb = [wb[0] / wb[1], 1.0, wb[2] / wb[1]];
    if !wb.iter().all(|v| v.is_finite() && *v > 0.1 && *v < 10.0) {
        return None;
    }
    // Without OpcodeList3: craft-develop would lay the file's lens warp on the picture here, and Shotseer's
    // lens step (from the same opcodes, `lens::exif::corrections`) would lay it again.
    let mut r = r.clone();
    r.opcodes.list3.clear();
    let rgb = r.develop_balanced(Method::Ahd, wb).map_err(|e| tracing::debug!("X-Trans not developed: {e}")).ok()?;
    let (w, h) = (rgb.width, rgb.height);
    if w < 16 || h < 16 || rgb.data.len() != w * h {
        return None;
    }
    // On the sensor's scale, 0…1 from black to white: kept as 16-bit codes, white 65535.
    let mut data = vec![0u16; w * h * 3];
    data.par_chunks_mut(w * 3).zip(rgb.data.par_chunks(w)).for_each(|(out, row)| {
        for (o, p) in out.as_chunks_mut::<3>().0.iter_mut().zip(row) {
            *o = p.map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u16);
        }
    });
    Some(Mosaic { data, stride: w, ox: 0, oy: 0, w, h, black: [[0.0; 2]; 2], white: 65535.0, cfa: [[0, 1], [1, 2]], wb, rgb: true })
}

/// What kind of Sony raw a file is, from its raw IFD's tags (for `examples/rawdev.rs --survey`): the
/// coding, the size and Sony's own `SonyRawFileType` (0x7000) when written. None for other makes.
pub fn sony_kind(path: &Path) -> Option<String> {
    if head(path, 1 << 20).and_then(|b| craft_raw::probe(&b)) != Some(craft_raw::RawFormat::Arw) {
        return None;
    }
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    let (mut f, t) = crate::media::open_tiff(path)?;
    let e0 = t.ifd(&mut f, t.ifd0);
    let subs = e0.iter().find(|e| e.tag == 0x014A).map(|e| t.ints(&mut f, e)).unwrap_or_default();
    let ifds: Vec<_> = std::iter::once(e0).chain(subs.into_iter().map(|o| t.ifd(&mut f, o))).collect();
    let tag = |ifd: &[crate::media::Entry], k: u16| ifd.iter().find(|e| e.tag == k).map(|e| t.int(e));
    let raw = ifds
        .iter()
        .filter(|i| {
            tag(i, 0x0103).is_some_and(|c| matches!(c, 1 | 7 | 32766 | 32767)) && tag(i, 0x0106).is_some_and(|p| matches!(p, 6 | 32803))
        })
        .max_by_key(|i| tag(i, 0x0100).unwrap_or(0) as u64 * tag(i, 0x0101).unwrap_or(0) as u64);
    let Some(raw) = raw else { return Some(format!("{} (no plain raw IFD: SR2/SRF or old layout)", ext.to_uppercase())) };
    let (w, h) = (tag(raw, 0x0100).unwrap_or(0), tag(raw, 0x0101).unwrap_or(0));
    let bps = tag(raw, 0x0102).unwrap_or(0);
    let what = match (tag(raw, 0x0103).unwrap_or(0), tag(raw, 0x0106).unwrap_or(0)) {
        (1, _) => format!("uncompressed, {bps}-bit"),
        (7, 6) => "lossless compressed M/S (linear YCbCr)".to_string(),
        (7, _) => "lossless compressed (Bayer: L, or an APS-C crop)".to_string(),
        (32766, _) => "compressed RAW 2 / HQ (ARW 6.0)".to_string(),
        // ARW2 stores one byte a pixel whatever BitsPerSample says.
        (32767, _) if tag(raw, 0x0117).is_some_and(|n| n as u64 == w as u64 * h as u64) => "compressed (ARW2, cRAW)".to_string(),
        (32767, _) => "compressed, packed 12-bit (old)".to_string(),
        (c, p) => format!("compression {c}, photometric {p}"),
    };
    let srt = tag(raw, 0x7000).map(|v| format!(", SonyRawFileType {v}")).unwrap_or_default();
    Some(format!("{what}, {w}x{h}{srt}"))
}
