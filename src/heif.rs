//! HEIF stills (Sony HIF, iPhone HEIC) on every OS, through LightCraft's pure-Rust `craft-heif`
//! (ADR 0029): 8- to 16-bit, 4:2:0 and 4:2:2, the container's rotation, mirror and crop applied, so
//! the picture comes back upright.
//!
//! An HDR HEIF (Sony's "HLG Still Images", BT.2100 HLG; PQ files too) is read as what it is: light
//! above SDR white. It becomes an SDR picture, its highlights eased under white, plus the same gain
//! plane a raw develop gives (`rawdev::gain_code`: per pixel, the HDR rendition's luminance over the
//! SDR one's), so the Edit view's HDR preview, the HDR amount and HDR exports treat it like a raw.
//! SDR HEIFs come back as their 8-bit picture.

use image::{GrayImage, RgbImage};
use std::path::Path;

/// A decoded HEIF: the picture upright (orientation 1) and, for an HDR file, its gain plane.
#[derive(Debug, Clone)]
pub struct Heif {
    pub image: RgbImage,
    pub gain: Option<GrayImage>,
    /// The file's transfer characteristics were HDR (HLG or PQ).
    pub hdr: bool,
}

/// H.273 transfer characteristics.
const PQ: u16 = 16;
const HLG: u16 = 18;
/// H.273 colour primaries.
const BT2020: u16 = 9;
const P3: u16 = 12;

/// HDR reference white in nits (BT.2408): SDR white in the SDR picture.
const REFERENCE_WHITE: f32 = 203.0;
/// HLG's nominal peak (BT.2100's reference display) for its OOTF.
const HLG_PEAK: f32 = 1000.0;
/// Where the SDR picture's shoulder starts (linear luminance, SDR white = 1).
const KNEE: f32 = 0.8;

/// Decode `path` with the long edge at most `max` (the HDR plane at the picture's size).
pub fn decode(path: &Path, max: u32) -> Option<Heif> {
    let bytes = std::fs::read(path).ok()?;
    decode_bytes(&bytes, max)
}

/// [`decode`] from the file's bytes.
pub fn decode_bytes(bytes: &[u8], max: u32) -> Option<Heif> {
    let d = match craft_heif::decode(bytes, &craft_heif::Options::default()) {
        Ok(d) => d,
        Err(e) => {
            tracing::debug!("heif: {e:?}");
            return None;
        }
    };
    let (w, h, ch) = (d.width, d.height, if d.has_alpha { 4 } else { 3 });
    let px = |i: usize| [d.data[i * ch], d.data[i * ch + 1], d.data[i * ch + 2]].map(|v| v as f32 / 65535.0);
    let n = (w as usize) * (h as usize);
    if d.data.len() < n * ch {
        return None;
    }
    // Wide primaries from `nclx`, else an ICC profile with Display P3's (iPhones).
    let primaries = if d.colour.primaries == 2 && d.icc.as_deref().is_some_and(crate::develop::export::icc::is_display_p3) {
        P3
    } else {
        d.colour.primaries
    };
    let to_709 = matrix_to_709(primaries);
    let hdr = matches!(d.colour.transfer, HLG | PQ);
    let (image, gain) = if hdr {
        let mut img = RgbImage::new(w, h);
        let mut plane = GrayImage::new(w, h);
        let (out, gp) = (img.as_mut(), plane.as_mut());
        for i in 0..n {
            let lin = display_linear(px(i), d.colour.transfer, primaries);
            let lin = to_709.map_or(lin, |m| mul(&m, lin)).map(|v| v.max(0.0));
            let (sdr, g) = shoulder(lin);
            for c in 0..3 {
                out[i * 3 + c] = (crate::develop::lin_to_srgb(sdr[c]) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            }
            gp[i] = crate::rawdev::gain_code(g);
        }
        (img, Some(plane))
    } else {
        // SDR: the picture as coded, wide primaries (P3, BT.2020) brought into sRGB's.
        let img = RgbImage::from_fn(w, h, |x, y| {
            let p = px((y * w + x) as usize);
            let p = match to_709 {
                Some(m) => mul(&m, p.map(crate::develop::srgb_to_lin)).map(|v| crate::develop::lin_to_srgb(v.clamp(0.0, 1.0))),
                None => p,
            };
            image::Rgb(p.map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8))
        });
        (img, None)
    };
    let image = crate::preview::fit(image, max);
    // The gain plane at exactly the picture's size.
    let (iw, ih) = image.dimensions();
    let gain =
        gain.map(|g| if g.dimensions() == (iw, ih) { g } else { crate::preview::resize(&g, iw, ih, fast_image_resize::FilterType::Box) });
    Some(Heif { image, gain, hdr })
}

/// A signal value → display light, SDR white = 1 (BT.2100: HLG's inverse OETF and OOTF at a
/// 1000-nit display, or PQ's EOTF; reference white 203 nits).
fn display_linear(e: [f32; 3], transfer: u16, primaries: u16) -> [f32; 3] {
    match transfer {
        HLG => {
            let scene = e.map(hlg_inverse_oetf);
            let w = if primaries == BT2020 { [0.2627, 0.6780, 0.0593] } else { [0.2126, 0.7152, 0.0722] };
            let ys = (w[0] * scene[0] + w[1] * scene[1] + w[2] * scene[2]).max(1e-6);
            // OOTF: system gamma 1.2 at a 1000-nit peak.
            let k = HLG_PEAK * ys.powf(0.2) / REFERENCE_WHITE;
            scene.map(|v| v * k)
        }
        PQ => e.map(|v| pq_eotf(v) / REFERENCE_WHITE),
        _ => e.map(crate::develop::srgb_to_lin),
    }
}

/// BT.2100 HLG inverse OETF: signal 0…1 → scene light 0…1.
fn hlg_inverse_oetf(e: f32) -> f32 {
    const A: f32 = 0.178_832_77;
    const B: f32 = 0.284_668_92;
    const C: f32 = 0.559_910_7;
    let e = e.clamp(0.0, 1.0);
    if e <= 0.5 { e * e / 3.0 } else { (((e - C) / A).exp() + B) / 12.0 }
}

/// SMPTE ST 2084 (PQ) EOTF: signal 0…1 → nits.
fn pq_eotf(e: f32) -> f32 {
    const M1: f32 = 0.159_301_76;
    const M2: f32 = 78.84375;
    const C1: f32 = 0.835_937_5;
    const C2: f32 = 18.851_563;
    const C3: f32 = 18.6875;
    let p = e.clamp(0.0, 1.0).powf(1.0 / M2);
    10000.0 * ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// The SDR picture of HDR light (luminance eased under white above [`KNEE`], hue kept) and the gain
/// back to the HDR light.
fn shoulder(lin: [f32; 3]) -> ([f32; 3], f32) {
    let y = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
    if y <= KNEE && lin.iter().all(|&v| v <= 1.0) {
        return (lin, 1.0);
    }
    let ys = if y <= KNEE { y } else { KNEE + (1.0 - KNEE) * (1.0 - (-(y - KNEE) / (1.0 - KNEE)).exp()) };
    let sdr = lin.map(|v| (v * ys / y.max(1e-6)).min(1.0));
    let y2 = (0.2126 * sdr[0] + 0.7152 * sdr[1] + 0.0722 * sdr[2]).max(1e-6);
    (sdr, (y / y2).max(1.0))
}

/// Linear RGB in `primaries` → linear BT.709 / sRGB primaries (None: already those, or unknown).
fn matrix_to_709(primaries: u16) -> Option<[[f32; 3]; 3]> {
    match primaries {
        BT2020 => Some([
            [1.660_491, -0.587_641_1, -0.072_849_86],
            [-0.124_550_5, 1.132_899_9, -0.008_349_4],
            [-0.018_150_76, -0.100_578_9, 1.118_729_7],
        ]),
        P3 => Some([[1.224_940_2, -0.224_940_2, 0.0], [-0.042_056_955, 1.042_057, 0.0], [-0.019_637_555, -0.078_636_05, 1.098_273_6]]),
        _ => None,
    }
}

fn mul(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

#[cfg(test)]
mod tests;
