//! Just enough JPEG to check a tool kept the metadata (EXIF, ICC profile, XMP) and to make the
//! conformance sample.

const EXIF_HEAD: &[u8] = b"Exif\0\0";
const XMP_HEAD: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const ICC_HEAD: &[u8] = b"ICC_PROFILE\0";

/// The APPn segments before the image data: (marker, payload).
pub fn segments(b: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = vec![];
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return out;
    }
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            break;
        }
        let m = b[i + 1];
        if m == 0xD8 || (0xD0..=0xD7).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        if m == 0xDA || m == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if len < 2 || i + 2 + len > b.len() {
            break;
        }
        out.push((m, &b[i + 4..i + 2 + len]));
        i += 2 + len;
    }
    out
}

/// The EXIF block (TIFF data after "Exif\0\0").
pub fn exif(b: &[u8]) -> Option<Vec<u8>> {
    segments(b).into_iter().find(|(m, p)| *m == 0xE1 && p.starts_with(EXIF_HEAD)).map(|(_, p)| p[EXIF_HEAD.len()..].to_vec())
}

/// The XMP packet.
pub fn xmp(b: &[u8]) -> Option<String> {
    segments(b)
        .into_iter()
        .find(|(m, p)| *m == 0xE1 && p.starts_with(XMP_HEAD))
        .map(|(_, p)| String::from_utf8_lossy(&p[XMP_HEAD.len()..]).into_owned())
}

/// The ICC profile, reassembled from its APP2 chunks.
pub fn icc(b: &[u8]) -> Option<Vec<u8>> {
    let mut chunks: Vec<(u8, &[u8])> = segments(b)
        .into_iter()
        .filter(|(m, p)| *m == 0xE2 && p.starts_with(ICC_HEAD) && p.len() > ICC_HEAD.len() + 2)
        .map(|(_, p)| (p[ICC_HEAD.len()], &p[ICC_HEAD.len() + 2..]))
        .collect();
    if chunks.is_empty() {
        return None;
    }
    chunks.sort_by_key(|c| c.0);
    Some(chunks.into_iter().flat_map(|c| c.1.iter().copied()).collect())
}

/// A minimal EXIF block (little-endian TIFF) with Make set.
pub fn exif_with_make(make: &str) -> Vec<u8> {
    let mut s = make.as_bytes().to_vec();
    s.push(0);
    let mut t = b"II*\0".to_vec();
    t.extend(8u32.to_le_bytes()); // IFD0 at 8
    t.extend(1u16.to_le_bytes()); // one entry
    t.extend(0x010Fu16.to_le_bytes()); // Make
    t.extend(2u16.to_le_bytes()); // ASCII
    t.extend((s.len() as u32).to_le_bytes());
    t.extend(26u32.to_le_bytes()); // value offset: 8 + 2 + 12 + 4
    t.extend(0u32.to_le_bytes()); // no next IFD
    t.extend(s);
    t
}

/// The Make tag of an EXIF block written by [`exif_with_make`] (or any simple IFD0).
pub fn exif_make(t: &[u8]) -> Option<String> {
    let le = t.get(..2)? == b"II";
    let u16_at = |o: usize| t.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_at = |o: usize| {
        t.get(o..o + 4)
            .map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) })
    };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    for k in 0..n {
        let e = ifd + 2 + 12 * k;
        if u16_at(e)? == 0x010F {
            let len = u32_at(e + 4)? as usize;
            let off = if len <= 4 { e + 8 } else { u32_at(e + 8)? as usize };
            let raw = t.get(off..off + len)?;
            return Some(String::from_utf8_lossy(raw).trim_end_matches('\0').to_string());
        }
    }
    None
}

/// A structurally valid, tiny ICC profile (header only, no tags): enough to see whether a tool
/// carried the input's profile across byte for byte.
pub fn tiny_icc() -> Vec<u8> {
    let mut p = vec![0u8; 132];
    p[..4].copy_from_slice(&132u32.to_be_bytes());
    p[4..8].copy_from_slice(b"sift");
    p[8] = 4; // version 4.0
    p[12..16].copy_from_slice(b"mntr");
    p[16..20].copy_from_slice(b"RGB ");
    p[20..24].copy_from_slice(b"XYZ ");
    p[36..40].copy_from_slice(b"acsp");
    p
}

/// A JPEG with the given metadata: `rgb` is w×h×3.
pub fn encode(
    rgb: &[u8],
    w: u16,
    h: u16,
    quality: u8,
    exif: Option<&[u8]>,
    icc: Option<&[u8]>,
    xmp: Option<&str>,
) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(rgb.len() / 6);
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    if let Some(e) = exif {
        let mut seg = EXIF_HEAD.to_vec();
        seg.extend_from_slice(e);
        enc.add_app_segment(1, &seg)?;
    }
    if let Some(x) = xmp {
        let mut seg = XMP_HEAD.to_vec();
        seg.extend_from_slice(x.as_bytes());
        enc.add_app_segment(1, &seg)?;
    }
    if let Some(p) = icc {
        enc.add_icc_profile(p)?;
    }
    enc.encode(rgb, w, h, jpeg_encoder::ColorType::Rgb)?;
    Ok(out)
}

/// The conformance sample: a studio-like frame (grey backdrop with a vignette, a cast shadow and a
/// dark figure), EXIF Make "ShotseerCheck" and a tiny ICC profile.
pub fn sample() -> anyhow::Result<Vec<u8>> {
    let (w, h) = (640u16, 800u16);
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let (fx, fy) = (x as f32 / w as f32 - 0.5, y as f32 / h as f32 - 0.4);
            let mut v = 228.0 - 90.0 * (fx * fx + fy * fy);
            let (sx, sy) = ((x - 420) as f32 / 70.0, (y - 420) as f32 / 220.0);
            v -= 45.0 * (-(sx * sx + sy * sy)).exp();
            let (bx, by) = ((x - 300) as f32 / 80.0, (y - 450) as f32 / 260.0);
            let body = bx * bx + by * by < 1.0;
            let (hx, hy) = ((x - 300) as f32 / 45.0, (y - 160) as f32 / 55.0);
            let head = hx * hx + hy * hy < 1.0;
            let px = if head {
                [215.0, 175.0, 150.0]
            } else if body {
                [40.0, 45.0, 60.0]
            } else {
                [v + 3.0, v, v - 4.0]
            };
            rgb.extend(px.iter().map(|c: &f32| c.clamp(0.0, 255.0) as u8));
        }
    }
    encode(&rgb, w, h, 92, Some(&exif_with_make("ShotseerCheck")), Some(&tiny_icc()), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_carries_its_metadata() {
        let s = sample().expect("sample");
        assert_eq!(exif(&s).and_then(|e| exif_make(&e)).as_deref(), Some("ShotseerCheck"));
        assert_eq!(icc(&s), Some(tiny_icc()));
        assert!(xmp(&s).is_none());
        assert!(image::load_from_memory(&s).is_ok());
    }
}
