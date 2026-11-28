//! Match exposure and white balance across a set (E-A6, within ADR 0019's basics): every photo's
//! exposure, temperature and tint are set so its mid-tones come out like the reference photo's, so a
//! burst or a scene shot under changing light reads as one set. Contrast, highlights, shadows,
//! colour and the crop (the style) stay as each photo has them: that stays with the editor.
//!
//! The develop model is used as it is (`develop::render` for the frame, `develop::tone` to try
//! values): nothing here knows its constants, so it follows the model wherever stream D takes it.

use crate::develop::{self, Edit};
use anyhow::{Context, Result};
use image::RgbImage;
use std::path::{Path, PathBuf};

/// Size the measurements are made at (long edge).
const PX: u32 = 256;

fn lin(v: u8) -> f32 {
    let v = v as f32 / 255.0;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// Only exposure, temperature and tint of `e` (the stage that's matched).
fn basics(e: &Edit) -> Edit {
    Edit { exposure: e.exposure, temp: e.temp, tint: e.tint, ..Edit::default() }
}

/// The frame as the edit's geometry and lens make it, before any tone (what the tone stage sees).
fn frame(path: &Path, e: &Edit) -> Option<RgbImage> {
    develop::render(
        path,
        &Edit {
            exposure: 0.0,
            temp: 0.0,
            tint: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            ..e.clone()
        },
        PX,
    )
}

/// Mean linear R, G, B of the mid-tones (pixels of `mask` neither near black nor clipped).
fn means(img: &RgbImage, mask: &[bool]) -> [f32; 3] {
    let mut s = [0f64; 3];
    let mut n = 0f64;
    for (p, &m) in img.pixels().zip(mask) {
        if m {
            for k in 0..3 {
                s[k] += lin(p[k]) as f64;
            }
            n += 1.0;
        }
    }
    if n == 0.0 { [0.0; 3] } else { s.map(|v| (v / n) as f32) }
}

/// Exposure (log2 of green), temperature (log R/B) and tint (log G / mean of R and B), the three
/// numbers the three values steer.
fn features(m: [f32; 3]) -> [f32; 3] {
    let m = m.map(|v| v.max(1e-5));
    [m[1].log2(), (m[0] / m[2]).ln(), (m[1] / ((m[0] + m[2]) / 2.0)).ln()]
}

fn measure(base: &RgbImage, mask: &[bool], e: &Edit) -> [f32; 3] {
    let mut img = base.clone();
    develop::tone(&mut img, e);
    features(means(&img, mask))
}

fn clamp(e: &mut Edit) {
    e.exposure = e.exposure.clamp(-4.0, 4.0);
    e.temp = e.temp.clamp(-100.0, 100.0);
    e.tint = e.tint.clamp(-100.0, 100.0);
}

/// The exposure, temperature and tint that bring `base`'s mid-tones to `target` (Newton's method
/// with the model's own slopes, measured).
fn solve(base: &RgbImage, mask: &[bool], target: [f32; 3], start: &Edit) -> Edit {
    let mut e = basics(start);
    let steps = [0.25f32, 5.0, 5.0];
    for _ in 0..6 {
        let f = measure(base, mask, &e);
        let r = [target[0] - f[0], target[1] - f[1], target[2] - f[2]];
        if r.iter().all(|x| x.abs() < 1e-3) {
            break;
        }
        // Jacobian by forward differences: columns exposure, temp, tint.
        let mut j = [[0f32; 3]; 3];
        for (c, h) in steps.iter().enumerate() {
            let mut t = e.clone();
            match c {
                0 => t.exposure += h,
                1 => t.temp += h,
                _ => t.tint += h,
            }
            let g = measure(base, mask, &t);
            for row in 0..3 {
                j[row][c] = (g[row] - f[row]) / h;
            }
        }
        let Some(d) = solve3(j, r) else { break };
        e.exposure += d[0];
        e.temp += d[1];
        e.tint += d[2];
        clamp(&mut e);
    }
    e
}

/// Solve the 3×3 system `a · x = b` (Cramer's rule); None when it's singular.
fn solve3(a: [[f32; 3]; 3], b: [f32; 3]) -> Option<[f32; 3]> {
    let det = |m: [[f32; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(a);
    if d.abs() < 1e-9 {
        return None;
    }
    let mut x = [0f32; 3];
    for (c, xc) in x.iter_mut().enumerate() {
        let mut m = a;
        for row in 0..3 {
            m[row][c] = b[row];
        }
        *xc = det(m) / d;
    }
    Some(x)
}

/// What matching changed on one photo.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct Matched {
    pub path: String,
    /// Its edit before (for Undo) and after.
    pub before: Edit,
    pub after: Edit,
}

fn mask_of(base: &RgbImage) -> Vec<bool> {
    base.pixels()
        .map(|p| {
            let l = 0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2]);
            p.0.iter().all(|&c| c < 250) && l > 0.01
        })
        .collect()
}

/// The edits that match `others` to `reference` (nothing saved).
pub fn plan(reference: &Path, others: &[PathBuf]) -> Result<Vec<Matched>> {
    let re = develop::edit_for(reference);
    let rb = frame(reference, &re).with_context(|| format!("{} can't be read", reference.display()))?;
    let target = measure(&rb, &mask_of(&rb), &basics(&re));
    let mut out = vec![];
    for p in others.iter().filter(|p| p.as_path() != reference) {
        let before = develop::edit_for(p);
        let Some(base) = frame(p, &before) else { continue };
        let b = solve(&base, &mask_of(&base), target, &before);
        let round = |v: f32, k: f32| (v * k).round() / k;
        let after = Edit { exposure: round(b.exposure, 100.0), temp: round(b.temp, 10.0), tint: round(b.tint, 10.0), ..before.clone() };
        out.push(Matched { path: p.display().to_string(), before, after });
    }
    Ok(out)
}

/// Match and save (each photo's edit keeps everything but exposure, temperature and tint).
pub fn apply(reference: &Path, others: &[PathBuf]) -> Result<Vec<Matched>> {
    let m = plan(reference, others)?;
    for x in &m {
        develop::save_edit(Path::new(&x.path), &x.after)?;
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Exif, photo_in, picture};

    #[test]
    fn a_darker_warmer_frame_is_brought_to_the_reference() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        crate::library::library_id(root).unwrap();
        let day = root.join("2026/2026-11-08");
        let img = picture(3, 480, 320);
        photo_in(&day, "REF", &img, &Exif::at("2026:11:08 10:00:00"));
        // The same scene a stop darker under warmer light: linear R × 0.6, G × 0.5, B × 0.4.
        let mut off = img.clone();
        for p in off.pixels_mut() {
            for (k, g) in [0.6f32, 0.5, 0.4].iter().enumerate() {
                let l = lin(p[k]) * g;
                let s = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
                p[k] = (s.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        photo_in(&day, "OFF", &off, &Exif::at("2026:11:08 10:00:05"));
        // A style on the frame stays.
        develop::save_edit(&day.join("OFF.ARW"), &Edit { contrast: 20.0, ..Edit::default() }).unwrap();
        let m = apply(&day.join("REF.ARW"), &[day.join("OFF.ARW")]).unwrap();
        let after = &m[0].after;
        assert!((after.exposure - 1.0).abs() < 0.15, "about a stop up: {after:?}");
        assert!(after.temp < -5.0, "cooler: {after:?}");
        assert_eq!(after.contrast, 20.0, "the style stays");
        assert_eq!(develop::edit_for(&day.join("OFF.ARW")), *after, "saved");
        // Measured through the develop model, the two now agree within a few percent.
        let feats = |p: &Path| {
            let e = develop::edit_for(p);
            let b = frame(p, &e).unwrap();
            let mask = mask_of(&b);
            measure(&b, &mask, &basics(&e))
        };
        let (a, b) = (feats(&day.join("REF.ARW")), feats(&day.join("OFF.ARW")));
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 0.05, "feature {k}: reference {a:?}, matched {b:?}");
        }
    }
}
