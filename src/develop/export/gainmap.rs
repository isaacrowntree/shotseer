//! HDR JPEGs with a gain map (ADR 0029): the SDR picture as the file's primary image, exactly as an
//! SDR export, and a second, one-channel JPEG after it saying how much brighter each pixel is in the
//! HDR rendition. Viewers that know gain maps (iOS 18 / macOS 15 and later, Android 14, Chrome,
//! Lightroom, Instagram) show the HDR rendition on an HDR screen, scaled to the headroom it has;
//! everything else shows the SDR picture.
//!
//! The gain map itself (measured against the SDR picture as written, so its 8-bit rounding is handed
//! back) and its metadata (ISO 21496-1, Adobe `hdrgm` and Apple's description in XMP) come from
//! LightCraft's `craft-gainmap`. What is Siftshot's is the file: the primary keeps the export's own
//! EXIF, ICC and one XMP packet (the gain map's directory added to it, `craft_gainmap::primary_xmp`),
//! then gains the ISO 21496-1 version block and an MPF index (APP2, CIPA DC-007) after its other APP
//! segments, as libultrahdr lays them out ([`assemble`]).

use craft_gainmap::{GainMapMeta, GainMapOptions};
use image::RgbImage;

/// Gains below this many stops anywhere: the picture has nothing above white, and is written as a
/// plain SDR JPEG.
pub const MIN_STOPS: f32 = 1.0 / 32.0;

/// The XMP namespace of APP1 packets (with its NUL).
pub(crate) const XMP_NS: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// Rec. 709 / sRGB luminance weights: the ones `develop::tone_hdr` measures its gains with.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// The gain map image for `sdr` (the picture as it will be written) and per-pixel `gains` (the HDR
/// rendition's luminance over the SDR one's, offsets [`crate::develop::HDR_OFFSET`] included), JPEG at
/// `quality`, half size, with its XMP and ISO 21496-1 metadata: None when no pixel gains
/// [`MIN_STOPS`] (nothing to show above white) or the sizes don't match.
pub fn gain_image(sdr: &RgbImage, gains: &[f32], quality: u8) -> Option<(Vec<u8>, GainMapMeta)> {
    let (w, h) = (sdr.width() as usize, sdr.height() as usize);
    // NaN gains count as none (f32::max skips them); nothing lifted enough → no map.
    let top = gains.iter().fold(1f32, |m, g| m.max(*g)).log2();
    if gains.len() != w * h || w == 0 || h == 0 || top < MIN_STOPS {
        return None;
    }
    let o = crate::develop::HDR_OFFSET;
    let lin = |c: u8| crate::develop::srgb_to_lin(c as f32 / 255.0);
    let base: Vec<[f32; 3]> = sdr.pixels().map(|p| p.0.map(lin)).collect();
    // The HDR rendition's luminance, grey (single-channel maps read luminance only).
    let hdr: Vec<[f32; 3]> = base
        .iter()
        .zip(gains)
        .map(|(p, g)| {
            let y = LUMA[0] * p[0] + LUMA[1] * p[1] + LUMA[2] * p[2];
            [(g.max(1.0) * (y + o) - o).max(0.0); 3]
        })
        .collect();
    let opts = GainMapOptions { offset: o, ..GainMapOptions::default() };
    let (map, meta) = craft_gainmap::compute(&base, &hdr, w, h, LUMA, &opts).ok()?;
    let mut jpeg = Vec::with_capacity(map.data.len() / 8);
    jpeg_encoder::Encoder::new(&mut jpeg, quality)
        .encode(&map.data, u16::try_from(map.width).ok()?, u16::try_from(map.height).ok()?, jpeg_encoder::ColorType::Luma)
        .ok()?;
    let mut out = Vec::with_capacity(jpeg.len() + 2048);
    out.extend([0xFF, 0xD8]);
    out.extend(segment(0xE1, &[XMP_NS, meta.to_gain_map_xmp().as_bytes()].concat())?);
    out.extend(segment(0xE2, &meta.to_iso())?);
    out.extend(jpeg.get(2..)?);
    Some((out, meta))
}

/// Whether `jpeg` is a gain map file: its primary carries the ISO 21496-1 version block (as
/// [`assemble`] writes it) and an MPF index naming a second image.
pub fn has_gain_map(jpeg: &[u8]) -> bool {
    let iso = craft_gainmap::primary_iso_marker();
    let mut at = 2;
    let (mut seen_iso, mut seen_mpf) = (false, false);
    while at + 4 <= jpeg.len() && jpeg[at] == 0xFF && (0xE0..=0xEF).contains(&jpeg[at + 1]) {
        let end = at + 2 + u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
        let payload = jpeg.get(at + 4..end.min(jpeg.len())).unwrap_or_default();
        seen_iso |= jpeg[at + 1] == 0xE2 && payload == iso.as_slice();
        seen_mpf |= jpeg[at + 1] == 0xE2 && payload.starts_with(b"MPF\0");
        at = end;
    }
    seen_iso && seen_mpf
}

/// The primary image's XMP packet for a gain map image of `gain_len` bytes: the export's own
/// `packet` (if any) with the gain map's container directory added.
pub fn primary_xmp(packet: Option<&str>, gain_len: usize) -> String {
    craft_gainmap::primary_xmp(packet, gain_len)
}

/// The SDR JPEG `primary` (complete: its EXIF, ICC and an XMP packet from [`primary_xmp`] for this
/// gain map) with the ISO 21496-1 version block and the MPF index added after its other APP segments,
/// and the gain map image appended. None for a primary that isn't a JPEG.
pub fn assemble(mut primary: Vec<u8>, gain: &[u8]) -> Option<Vec<u8>> {
    if primary.get(0..2)? != [0xFF, 0xD8] || gain.get(0..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut at = 2;
    while at + 4 <= primary.len() && primary[at] == 0xFF && (0xE0..=0xEF).contains(&primary[at + 1]) {
        at += 2 + u16::from_be_bytes([primary[at + 2], primary[at + 3]]) as usize;
    }
    let iso = segment(0xE2, &craft_gainmap::primary_iso_marker())?;
    let mpf_at = at + iso.len();
    let primary_len = primary.len() + iso.len() + 4 + MPF_LEN;
    // The gain map's offset counts from the MPF's byte-order mark (after FF E2, length and "MPF\0").
    let mpf = segment(0xE2, &mpf(primary_len as u32, gain.len() as u32, (primary_len - (mpf_at + 8)) as u32))?;
    primary.splice(at..at, iso.into_iter().chain(mpf));
    debug_assert_eq!(primary.len(), primary_len);
    primary.extend_from_slice(gain);
    Some(primary)
}

/// Bytes of the MPF payload ("MPF\0" through the second MP entry).
const MPF_LEN: usize = 86;

/// The MPF index (CIPA DC-007), big-endian: version, two images, their MP entries (the primary a
/// baseline primary image at offset 0, the gain map a dependent one at `offset`).
fn mpf(primary_len: u32, gain_len: u32, offset: u32) -> Vec<u8> {
    let mut b = b"MPF\0".to_vec();
    b.extend(b"MM\0*");
    b.extend(8u32.to_be_bytes()); // first IFD, from the byte-order mark
    b.extend(3u16.to_be_bytes());
    let tag = |b: &mut Vec<u8>, t: u16, ty: u16, n: u32, v: [u8; 4]| {
        b.extend(t.to_be_bytes());
        b.extend(ty.to_be_bytes());
        b.extend(n.to_be_bytes());
        b.extend(v);
    };
    tag(&mut b, 0xB000, 7, 4, *b"0100"); // MPF version
    tag(&mut b, 0xB001, 4, 1, 2u32.to_be_bytes()); // number of images
    tag(&mut b, 0xB002, 7, 32, 50u32.to_be_bytes()); // MP entries, at 50 from the byte-order mark
    b.extend(0u32.to_be_bytes()); // no next IFD
    for (attr, len, off) in [(0x0003_0000u32, primary_len, 0u32), (0, gain_len, offset)] {
        b.extend(attr.to_be_bytes());
        b.extend(len.to_be_bytes());
        b.extend(off.to_be_bytes());
        b.extend([0u8; 4]); // no dependent images
    }
    debug_assert_eq!(b.len(), MPF_LEN);
    b
}

/// An APP segment: marker, length, payload (None past 64 KB).
pub(crate) fn segment(marker: u8, payload: &[u8]) -> Option<Vec<u8>> {
    let len = u16::try_from(payload.len() + 2).ok()?;
    let mut s = Vec::with_capacity(payload.len() + 4);
    s.extend([0xFF, marker]);
    s.extend(len.to_be_bytes());
    s.extend(payload);
    Some(s)
}

#[cfg(test)]
mod tests;
