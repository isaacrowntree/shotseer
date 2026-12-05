//! The colour profile written into each export, so colour-managed apps (browsers, Photos, Lightroom,
//! print drivers) show it as Shotseer did. No colour conversion happens anywhere: the develop maths
//! works on the pixels as decoded, so the profile names the space those pixels are already in. That is
//! sRGB for everything Shotseer decodes (a RAW's built-in preview, an ordinary JPEG, HEIC through
//! ImageIO, which converts to sRGB), and Display P3 for a JPEG that carries a Display P3 profile (an
//! iPhone's), whose pixels pass through in P3.
//!
//! The profiles are Clinton Ingram's Compact ICC Profiles (`saucecontrol/Compact-ICC-Profiles`, CC0 1.0,
//! `assets/icc/`): the v2 "micro" variants, 456 bytes each, readable by every ICC v2 or v4 reader and
//! accurate well within one 8-bit step.

use std::io::Read;
use std::path::Path;

/// sRGB IEC61966-2.1 (v2, 42-point curve).
pub const SRGB: &[u8] = include_bytes!("../../../assets/icc/sRGB-v2-micro.icc");
/// Display P3 (v2, 42-point curve).
pub const DISPLAY_P3: &[u8] = include_bytes!("../../../assets/icc/DisplayP3-v2-micro.icc");

/// The colour space an export's pixels are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Srgb,
    DisplayP3,
}

impl Space {
    /// The profile bytes to embed.
    pub fn profile(self) -> &'static [u8] {
        match self {
            Space::Srgb => SRGB,
            Space::DisplayP3 => DISPLAY_P3,
        }
    }
}

/// The space of what develop renders for `photo`: Display P3 when it's a JPEG whose own profile has
/// P3's primaries, else sRGB.
pub fn of_source(photo: &Path) -> Space {
    let jpeg = crate::media::classify(photo) == Some(crate::media::Kind::Jpeg) && !crate::preview::is_heif(photo);
    if jpeg && jpeg_icc(photo).as_deref().is_some_and(is_display_p3) { Space::DisplayP3 } else { Space::Srgb }
}

/// A JPEG file's ICC profile, joined from its `ICC_PROFILE` APP2 segments (only the header segments are read).
fn jpeg_icc(photo: &Path) -> Option<Vec<u8>> {
    let mut head = vec![];
    std::fs::File::open(photo).ok()?.take(1 << 20).read_to_end(&mut head).ok()?;
    icc_in_jpeg(&head)
}

pub(crate) fn icc_in_jpeg(b: &[u8]) -> Option<Vec<u8>> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut parts: Vec<(u8, &[u8])> = vec![];
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let m = b[i + 1];
        if m == 0xDA || m == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        let end = (i + 2 + len).min(b.len());
        let body = &b[(i + 4).min(end)..end];
        if m == 0xE2 && body.len() > 14 && body.starts_with(b"ICC_PROFILE\0") {
            parts.push((body[12], &body[14..]));
        }
        i = end;
    }
    if parts.is_empty() {
        return None;
    }
    parts.sort_by_key(|p| p.0);
    Some(parts.into_iter().flat_map(|p| p.1.iter().copied()).collect())
}

/// An `XYZ ` tag's first value (s15Fixed16), by signature.
fn xyz(icc: &[u8], sig: &[u8; 4]) -> Option<[f64; 3]> {
    let n = u32::from_be_bytes(icc.get(128..132)?.try_into().ok()?) as usize;
    for k in 0..n.min(256) {
        let e = icc.get(132 + k * 12..144 + k * 12)?;
        if &e[0..4] == sig {
            let off = u32::from_be_bytes(e[4..8].try_into().ok()?) as usize;
            let t = icc.get(off..off + 20)?;
            if &t[0..4] != b"XYZ " {
                return None;
            }
            let f = |j: usize| i32::from_be_bytes(t[8 + j * 4..12 + j * 4].try_into().unwrap_or_default()) as f64 / 65536.0;
            return Some([f(0), f(1), f(2)]);
        }
    }
    None
}

/// Does the profile have Display P3's primaries (D50-adapted, as ICC stores them)? Read from the
/// colorants rather than the name, which vendors spell their own way.
pub(crate) fn is_display_p3(icc: &[u8]) -> bool {
    const P3_RED: [f64; 3] = [0.5151, 0.2412, -0.0011];
    const P3_GREEN: [f64; 3] = [0.2920, 0.6922, 0.0419];
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
    matches!((xyz(icc, b"rXYZ"), xyz(icc, b"gXYZ")), (Some(r), Some(g)) if near(r, P3_RED) && near(g, P3_GREEN))
}
