//! Light, non-destructive editing on the camera's own full-resolution rendering:
//! straighten + crop (Lightroom-style, auto-filling the frame), exposure, contrast,
//! highlights/shadows, white balance and colour, then export as JPEG with the
//! camera metadata carried over. The same code renders the live preview and the export.

use anyhow::{Context, Result};
use image::{GrayImage, RgbImage, imageops};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(default)]
pub struct Edit {
    /// Straighten, degrees (positive = clockwise), −45…45.
    pub angle: f32,
    /// Crop as x, y, w, h (0…1) of the straightened, auto-filled frame.
    pub crop: Option<[f32; 4]>,
    /// Exposure in EV, −4…4.
    pub exposure: f32,
    /// −100…100 each.
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub temp: f32,
    pub tint: f32,
    pub vibrance: f32,
    pub saturation: f32,
    /// Dust spots taken out (sensor coordinates; `dust::remove`), before everything else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<crate::dust::Spot>,
}

impl Edit {
    pub fn is_identity(&self) -> bool {
        *self == Edit::default()
    }

    /// Every value in its range, NaN/∞ → neutral, the crop inside the frame (or none). Applied
    /// wherever edits come in (loaded, saved, received over sync), so a damaged or hostile
    /// edits.json can't ask the renderer for a 5 TB image.
    pub fn sanitize(&self) -> Edit {
        let r = |v: f32, lim: f32| if v.is_finite() { v.clamp(-lim, lim) } else { 0.0 };
        Edit {
            angle: r(self.angle, 45.0),
            crop: self.crop.and_then(clamp_crop),
            exposure: r(self.exposure, 4.0),
            contrast: r(self.contrast, 100.0),
            highlights: r(self.highlights, 100.0),
            shadows: r(self.shadows, 100.0),
            temp: r(self.temp, 100.0),
            tint: r(self.tint, 100.0),
            vibrance: r(self.vibrance, 100.0),
            saturation: r(self.saturation, 100.0),
            spots: self.spots.iter().filter_map(crate::dust::Spot::sanitize).take(crate::dust::remove::MAX_SPOTS).collect(),
        }
    }
}

/// A crop (x, y, w, h as fractions of the frame) clamped inside the frame: x, y in 0…1, w, h > 0,
/// x + w ≤ 1, y + h ≤ 1. Not a number anywhere, or nothing left → no crop. Mirrored in
/// `app/frontend/src/lib/gldevelop.ts` (`clampCrop`).
pub fn clamp_crop(c: [f32; 4]) -> Option<[f32; 4]> {
    if c.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let x = c[0].clamp(0.0, 1.0);
    let y = c[1].clamp(0.0, 1.0);
    let w = c[2].min(1.0 - x);
    let h = c[3].min(1.0 - y);
    (w > 0.0 && h > 0.0).then_some([x, y, w, h])
}

/// Scale that makes a W×H image, rotated by `deg`, still fill a W×H frame (no empty corners).
pub(crate) fn fill_scale(w: f32, h: f32, deg: f32) -> f32 {
    let t = deg.abs().to_radians();
    let (c, s) = (t.cos(), t.sin());
    ((w * c + h * s) / w).max((w * s + h * c) / h)
}

/// Straighten + crop, by inverse mapping each output pixel (bilinear).
pub fn geometry(src: &RgbImage, e: &Edit) -> RgbImage {
    let (w, h) = (src.width() as f32, src.height() as f32);
    let e = &e.sanitize();
    if e.angle == 0.0 && e.crop.is_none() {
        return src.clone();
    }
    let k = fill_scale(w, h, e.angle);
    let [cx, cy, cw, ch] = e.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (ow, oh) = ((w * cw).round().max(1.0) as u32, (h * ch).round().max(1.0) as u32);
    let (sin, cos) = (-e.angle).to_radians().sin_cos();
    let mut out = RgbImage::new(ow, oh);
    let row_len = ow as usize * 3;
    out.par_chunks_mut(row_len).enumerate().for_each(|(y, row)| {
        for x in 0..ow as usize {
            // Output pixel → frame coords (0..w, 0..h) → centred → un-zoom → un-rotate → source.
            let fx = cx * w + x as f32 + 0.5 - w / 2.0;
            let fy = cy * h + y as f32 + 0.5 - h / 2.0;
            let (fx, fy) = (fx / k, fy / k);
            let sx = fx * cos - fy * sin + w / 2.0 - 0.5;
            let sy = fx * sin + fy * cos + h / 2.0 - 0.5;
            let px = bilinear(src, sx, sy);
            row[x * 3..x * 3 + 3].copy_from_slice(&px);
        }
    });
    out
}

fn bilinear(img: &RgbImage, x: f32, y: f32) -> [u8; 3] {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let raw = img.as_raw();
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (xa, xb) = (x0.clamp(0, w - 1) as usize, (x0 + 1).clamp(0, w - 1) as usize);
    let (ya, yb) = (y0.clamp(0, h - 1) as usize, (y0 + 1).clamp(0, h - 1) as usize);
    let stride = w as usize * 3;
    let (ra, rb) = (&raw[ya * stride..], &raw[yb * stride..]);
    let mut o = [0u8; 3];
    for i in 0..3 {
        let (a, b, c, d) = (ra[xa * 3 + i] as f32, ra[xb * 3 + i] as f32, rb[xa * 3 + i] as f32, rb[xb * 3 + i] as f32);
        let top = a + (b - a) * fx;
        let bot = c + (d - c) * fx;
        o[i] = (top + (bot - top) * fy).round().clamp(0.0, 255.0) as u8;
    }
    o
}

/// Tone and colour, per pixel. Works in linear light for exposure/WB, display space for contrast.
pub fn tone(img: &mut RgbImage, e: &Edit) {
    if e.exposure == 0.0
        && e.contrast == 0.0
        && e.highlights == 0.0
        && e.shadows == 0.0
        && e.temp == 0.0
        && e.tint == 0.0
        && e.vibrance == 0.0
        && e.saturation == 0.0
    {
        return;
    }
    // A 3×256 → output LUT isn't enough (channels interact), so do it per pixel; it's cheap.
    let lin: Vec<f32> = (0..256).map(|v| srgb_to_lin(v as f32 / 255.0)).collect();
    let gain = 2f32.powf(e.exposure);
    let (wr, wg, wb) = (1.0 + 0.004 * e.temp, 1.0 - 0.004 * e.tint, 1.0 - 0.004 * e.temp);
    let (hi, sh, con) = (e.highlights / 100.0, e.shadows / 100.0, e.contrast / 100.0);
    let (sat, vib) = (e.saturation / 100.0, e.vibrance / 100.0);
    // powf is most of the cost; tables are exact to well under one 8-bit step.
    const N: usize = 1 << 14;
    const RANGE: f32 = 4.0;
    let enc_t: Vec<f32> = (0..=N).map(|i| lin_to_srgb(i as f32 / N as f32 * RANGE)).collect();
    let dec_t: Vec<f32> = (0..=N).map(|i| srgb_to_lin(i as f32 / N as f32)).collect();
    let lookup = |t: &[f32], x: f32| {
        let f = x * N as f32;
        let i = (f as usize).min(N - 1);
        let w = f - i as f32;
        t[i] + (t[i + 1] - t[i]) * w
    };
    let enc = |v: f32| {
        if v <= 0.0 {
            0.0
        } else if v < RANGE {
            lookup(&enc_t, v / RANGE)
        } else {
            lin_to_srgb(v)
        }
    };
    let dec = |v: f32| lookup(&dec_t, v.clamp(0.0, 1.0));
    img.par_chunks_mut(3 * 1024).for_each(|chunk| {
        for p in chunk.as_chunks_mut::<3>().0 {
            let mut r = lin[p[0] as usize] * gain * wr;
            let mut g = lin[p[1] as usize] * gain * wg;
            let mut b = lin[p[2] as usize] * gain * wb;
            // Highlights / shadows on luminance (in display space), applied as a ratio to keep hue.
            let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-6);
            let ld = enc(l);
            let ws = (1.0 - ld / 0.5).clamp(0.0, 1.0).powi(2);
            let wh = ((ld - 0.5) / 0.5).clamp(0.0, 1.0).powi(2);
            let ld2 = (ld + sh * 0.35 * ws + hi * 0.35 * wh).clamp(0.0, 1.0);
            let ratio = dec(ld2) / l;
            r *= ratio;
            g *= ratio;
            b *= ratio;
            // To display space; contrast around mid-grey.
            let mut c = [enc(r), enc(g), enc(b)];
            if con != 0.0 {
                for v in c.iter_mut() {
                    *v = (*v - 0.5) * (1.0 + con) + 0.5;
                }
            }
            // Vibrance boosts muted colours more; saturation boosts all.
            let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let mx = c[0].max(c[1]).max(c[2]);
            let mn = c[0].min(c[1]).min(c[2]);
            let s_now = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
            let amt = 1.0 + sat + vib * (1.0 - s_now);
            for (i, v) in c.iter().enumerate() {
                p[i] = ((y + (v - y) * amt).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    });
}

fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}
fn lin_to_srgb(v: f32) -> f32 {
    let v = v.max(0.0);
    if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Take the edit's dust spots out of an upright image of a photo with EXIF `orientation`
/// (self-contained: the maths is `dust::remove`, mirrored in `gldust.ts`).
pub fn spots(img: &mut RgbImage, e: &Edit, orientation: u16) {
    crate::dust::remove::apply(img, &e.spots, orientation);
}

/// Render an edit on a photo at most `max` px on the long edge.
pub fn render(path: &Path, e: &Edit, max: u32) -> Option<RgbImage> {
    let (src, o) = crate::preview::decode_unoriented(path, max, max)?;
    let mut src = crate::preview::orient(src, o);
    spots(&mut src, e, o);
    // No straighten or crop: the decoded image is the output (no full-size copy).
    let g = e.sanitize();
    let mut out = if g.angle == 0.0 && g.crop.is_none() { src } else { geometry(&src, e) };
    tone(&mut out, e);
    Some(out)
}

/// Estimate the tilt of the dominant long straight line (horizon, or a vertical like a building
/// edge or door frame) with a Hough transform, and return the rotation that levels it.
/// Returns None unless a line spans a good part of the frame (texture like waves doesn't count).
pub fn auto_straighten(path: &Path) -> Option<f32> {
    let img = crate::preview::decode(path, 900)?;
    let g: GrayImage = imageops::grayscale(&img);
    let (w, h) = (g.width() as i32, g.height() as i32);
    let v = |x: i32, y: i32| g.get_pixel(x as u32, y as u32)[0] as f32;
    // Edge points with their dominant direction: strong vertical gradient → part of a horizontal line.
    let mut horiz = vec![];
    let mut vert = vec![];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let gx = (v(x + 1, y - 1) + 2.0 * v(x + 1, y) + v(x + 1, y + 1)) - (v(x - 1, y - 1) + 2.0 * v(x - 1, y) + v(x - 1, y + 1));
            let gy = (v(x - 1, y + 1) + 2.0 * v(x, y + 1) + v(x + 1, y + 1)) - (v(x - 1, y - 1) + 2.0 * v(x, y - 1) + v(x + 1, y - 1));
            if gx * gx + gy * gy < 60.0 * 60.0 {
                continue;
            }
            if gy.abs() > 3.0 * gx.abs() {
                horiz.push((x, y));
            } else if gx.abs() > 3.0 * gy.abs() {
                vert.push((x, y));
            }
        }
    }
    // Hough over ±10° in 0.1° steps. For horizontal lines rho = y·cos − x·sin; vertical: swap axes.
    let best = |pts: &[(i32, i32)], span: i32, swap: bool| -> Option<(f32, f32)> {
        if pts.len() < 50 {
            return None;
        }
        let angles: Vec<f32> = (-100..=100).map(|i| i as f32 / 10.0).collect();
        let diag = (w.max(h) as f32 * 1.5) as usize;
        let mut top = (0u32, 0f32);
        for &a in &angles {
            let (s, c) = a.to_radians().sin_cos();
            let mut acc = vec![0u32; diag * 2];
            for &(x, y) in pts {
                let (u, t) = if swap { (y, x) } else { (x, y) };
                let rho = (t as f32 * c - u as f32 * s) as isize + diag as isize;
                if rho >= 0 && (rho as usize) < acc.len() {
                    acc[rho as usize] += 1;
                }
            }
            let m = *acc.iter().max().unwrap_or(&0);
            if m > top.0 {
                top = (m, a);
            }
        }
        // A real line covers a good share of the frame across.
        (top.0 as f32 > span as f32 * 0.55).then_some((top.1, top.0 as f32 / span as f32))
    };
    let hl = best(&horiz, w, false);
    let vl = best(&vert, h, true);
    let (angle, _) = match (hl, vl) {
        // Horizontal and vertical lines must agree; perspective (a receding edge, a tilted camera)
        // makes them disagree, and then the honest answer is "not sure".
        (Some(a), Some(b)) if (a.0 + b.0).abs() > 1.5 => return None,
        (Some(a), Some(b)) => {
            if a.1 >= b.1 {
                a
            } else {
                (-b.0, b.1)
            }
        }
        (Some(a), None) => a,
        (None, Some(b)) => (-b.0, b.1),
        (None, None) => return None,
    };
    if angle.abs() < 0.2 || angle.abs() > 3.0 {
        return None; // already level, or a "tilt" that's really perspective
    }
    // `angle` is the line's tilt; the Edit angle that levels it is the opposite (see the
    // convention test below). Lightroom's CropAngle is the tilt too: Edit angle = -CropAngle.
    Some(-angle)
}

// ---------- storage ----------

pub fn edits_path(library: &Path) -> PathBuf {
    library.join(crate::library::STATE_DIR).join("edits.json")
}

pub fn load_edits(library: &Path) -> HashMap<String, Edit> {
    let all: HashMap<String, Edit> =
        std::fs::read(edits_path(library)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.into_iter().map(|(k, e)| (k, e.sanitize())).collect()
}

pub fn save_edit(file: &Path, e: &Edit) -> Result<()> {
    let e = &e.sanitize();
    let root = crate::library::root_of(file).context("not in a siftshot library")?;
    let rel = file.strip_prefix(&root)?.to_string_lossy().replace('\\', "/");
    let mut all = load_edits(&root);
    if e.is_identity() {
        all.remove(&rel);
    } else {
        all.insert(rel, e.clone());
    }
    let p = edits_path(&root);
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&all)?)?;
    std::fs::rename(tmp, p)?;
    crate::xmp::after_change(file, crate::xmp::Force { develop: true, ..Default::default() });
    Ok(())
}

pub fn edit_for(file: &Path) -> Edit {
    crate::library::root_of(file)
        .and_then(|root| {
            let rel = file.strip_prefix(&root).ok()?.to_string_lossy().replace('\\', "/");
            load_edits(&root).remove(&rel)
        })
        .unwrap_or_default()
}

// ---------- export ----------

/// Render full size and write a JPEG with the camera's metadata. Returns the written path.
pub fn export(path: &Path, e: &Edit, dest_dir: &Path, quality: u8, max_px: Option<u32>) -> Result<PathBuf> {
    let img = render(path, e, max_px.unwrap_or(16384)).context("could not read the photo")?;
    std::fs::create_dir_all(dest_dir)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut out = dest_dir.join(format!("{stem}.jpg"));
    let mut n = 1;
    while out.exists() {
        out = dest_dir.join(format!("{stem}_{n}.jpg"));
        n += 1;
    }
    let buf = crate::preview::encode_jpeg(&img, quality).context("encoding the JPEG")?;
    std::fs::write(&out, &buf)?;
    // Carry the camera metadata over (shot time keeps the export linked to its original).
    if let Some(m) = crate::media::read_meta(path) {
        use little_exif::exif_tag::ExifTag;
        use little_exif::rational::uR64;
        let mut md = little_exif::metadata::Metadata::new();
        let r = |v: f64| uR64 { nominator: (v * 10000.0).round() as u32, denominator: 10000 };
        if let Some(t) = m.taken {
            md.set_tag(ExifTag::DateTimeOriginal(t.format("%Y:%m:%d %H:%M:%S").to_string()));
        }
        if let Some(v) = m.make {
            md.set_tag(ExifTag::Make(v));
        }
        if let Some(v) = m.model {
            md.set_tag(ExifTag::Model(v));
        }
        if let Some(v) = m.lens {
            md.set_tag(ExifTag::LensModel(v));
        }
        if let Some(v) = m.iso {
            md.set_tag(ExifTag::ISO(vec![v.min(u16::MAX as u32) as u16]));
        }
        if let Some(v) = m.aperture {
            md.set_tag(ExifTag::FNumber(vec![r(v)]));
        }
        if let Some(v) = m.shutter {
            md.set_tag(ExifTag::ExposureTime(vec![r(v)]));
        }
        if let Some(v) = m.focal {
            md.set_tag(ExifTag::FocalLength(vec![r(v)]));
        }
        md.set_tag(ExifTag::Software("siftshot".into()));
        md.write_to_file(&out).context("writing metadata")?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    /// The direction convention everything else relies on (Straighten tool, Lightroom import):
    /// a line that runs down to the right at t degrees on screen is levelled by angle = -t.
    #[test]
    fn positive_angle_rotates_clockwise_and_levels_upward_lines() {
        let (w, h) = (400u32, 300u32);
        let t = 5f32;
        let mut img = RgbImage::from_pixel(w, h, image::Rgb([0, 0, 0]));
        for x in 0..w {
            let y = (h as f32 / 2.0 + (x as f32 - w as f32 / 2.0) * t.to_radians().tan()).round() as i32;
            for dy in -1..=1 {
                if let Some(p) = img.get_pixel_mut_checked(x, (y + dy) as u32) {
                    *p = image::Rgb([255, 255, 255]);
                }
            }
        }
        let row_of = |im: &RgbImage, x: u32| (0..im.height()).max_by_key(|&y| im.get_pixel(x, y)[0]).unwrap() as i32;
        let tilt = |a: f32| {
            let o = geometry(&img, &Edit { angle: a, ..Default::default() });
            (row_of(&o, o.width() * 3 / 4) - row_of(&o, o.width() / 4)).abs()
        };
        assert!(tilt(-t) <= 1, "angle -t levels it (left {}, right {})", tilt(-t), tilt(t));
        assert!(tilt(t) > 10);
    }

    use super::*;
    #[test]
    fn identity_is_untouched_and_fill_scale_is_sane() {
        let img = RgbImage::from_fn(30, 20, |x, y| image::Rgb([x as u8 * 8, y as u8 * 12, 128]));
        let e = Edit::default();
        let mut out = geometry(&img, &e);
        tone(&mut out, &e);
        assert_eq!(out, img);
        assert!((fill_scale(3.0, 2.0, 0.0) - 1.0).abs() < 1e-6);
        assert!(fill_scale(3.0, 2.0, 5.0) > 1.0);
        let crop = Edit { crop: Some([0.25, 0.25, 0.5, 0.5]), ..Default::default() };
        assert_eq!(geometry(&img, &crop).dimensions(), (15, 10));
        let bright = Edit { exposure: 1.0, ..Default::default() };
        let mut b = img.clone();
        tone(&mut b, &bright);
        assert!(b.get_pixel(5, 5)[0] >= img.get_pixel(5, 5)[0]);
    }
}
