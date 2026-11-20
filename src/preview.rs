//! Fast previews: the image a camera (or DNG converter) embeds inside a RAW.
//!
//! * Sony ARW: a full-size JPEG in IFD0 (`JPEGInterchangeFormat`).
//! * DNG: reduced-resolution previews in SubIFDs, as JPEG or (DNG 1.7) JPEG XL,
//!   plus a small uncompressed RGB thumbnail in IFD0.
//!
//! Pulling those bytes out is far faster than decoding the RAW, so a card
//! of 25–40 MB RAWs can be shown almost instantly.

use crate::media::open_tiff;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub enum Preview {
    Jpeg(Vec<u8>),
    /// A JPEG XL codestream (DNG 1.7 previews).
    Jxl(Vec<u8>),
    /// Uncompressed 8-bit RGB (DNG IFD0 thumbnail).
    Rgb { width: u32, height: u32, data: Vec<u8> },
}

impl Preview {
    pub fn width_hint(&self) -> u32 {
        match self {
            Preview::Rgb { width, .. } => *width,
            _ => 0,
        }
    }
}

struct Cand {
    off: u64,
    len: u64,
    kind: u8, // 0 jpeg, 1 jxl, 2 rgb
    w: u32,
    h: u32,
    score: u64,
}

/// The best embedded preview, preferring the largest one no wider than `max_w`
/// (0 = largest available).
pub fn embedded(path: &Path, max_w: u32) -> Option<Preview> {
    let (mut r, t) = open_tiff(path)?;
    let mut todo: Vec<u32> = vec![t.ifd0];
    let mut seen = std::collections::HashSet::new();
    let mut cands: Vec<Cand> = vec![];
    while let Some(off) = todo.pop() {
        if off == 0 || !seen.insert(off) || seen.len() > 16 {
            continue;
        }
        let (ifd, next) = t.ifd_with_next(&mut r, off);
        todo.push(next);
        let get = |tag: u16| ifd.iter().find(|e| e.tag == tag);
        if let Some(sub) = get(0x014A) {
            todo.extend(t.ints(&mut r, sub));
        }
        let w = get(0x0100).map(|e| t.int(e)).unwrap_or(0);
        let h = get(0x0101).map(|e| t.int(e)).unwrap_or(0);
        // JPEGInterchangeFormat / Length (ARW preview, EXIF thumbnails).
        if let (Some(o), Some(l)) = (get(0x0201), get(0x0202)) {
            cands.push(Cand { off: t.int(o) as u64, len: t.int(l) as u64, kind: 0, w: 0, h: 0, score: t.int(l) as u64 });
        }
        let reduced = get(0x00FE).is_some_and(|e| t.int(e) & 1 == 1);
        let comp = get(0x0103).map(|e| t.int(e)).unwrap_or(0);
        // One strip or one tile holding the whole image.
        let data = match (get(0x0111), get(0x0117), get(0x0144), get(0x0145)) {
            (Some(o), Some(l), _, _) if o.count == 1 => Some((t.int(o) as u64, t.int(l) as u64)),
            (_, _, Some(o), Some(l)) if o.count == 1 => Some((t.int(o) as u64, t.int(l) as u64)),
            _ => None,
        };
        if let (true, Some((o, l))) = (reduced, data) {
            let bps8 = get(0x0102).is_none_or(|e| e.count <= 4); // 8-bit, checked loosely
            let spp = get(0x0115).map(|e| t.int(e)).unwrap_or(1);
            match comp {
                6 | 7 => cands.push(Cand { off: o, len: l, kind: 0, w, h, score: (w as u64 * h as u64).max(l) }),
                52546 => cands.push(Cand { off: o, len: l, kind: 1, w, h, score: w as u64 * h as u64 }),
                1 if spp == 3 && bps8 && l == w as u64 * h as u64 * 3 => {
                    cands.push(Cand { off: o, len: l, kind: 2, w, h, score: w as u64 * h as u64 / 4 })
                }
                _ => {}
            }
        }
    }
    cands.retain(|c| c.len > 512 && c.len < 128 * 1024 * 1024);
    // Prefer the biggest within max_w, else the smallest above it.
    cands.sort_by_key(|c| std::cmp::Reverse(c.score));
    let pick = if max_w > 0 {
        cands.iter().find(|c| c.w != 0 && c.w <= max_w).or(cands.first())
    } else {
        cands.first()
    };
    let mut ordered: Vec<&Cand> = pick.into_iter().collect();
    ordered.extend(cands.iter().filter(|c| !std::ptr::eq(*c, pick.unwrap())));
    for c in ordered {
        let mut buf = vec![0u8; c.len as usize];
        if r.seek(SeekFrom::Start(t.base + c.off)).is_err() || r.read_exact(&mut buf).is_err() {
            continue;
        }
        match c.kind {
            0 if buf.starts_with(&[0xFF, 0xD8]) && !is_lossless_jpeg(&buf) => return Some(Preview::Jpeg(buf)),
            1 => return Some(Preview::Jxl(buf)),
            2 => return Some(Preview::Rgb { width: c.w, height: c.h, data: buf }),
            _ => {}
        }
    }
    None
}

/// Back-compat helper: the largest embedded JPEG only.
pub fn embedded_jpeg(path: &Path) -> Option<Vec<u8>> {
    match embedded(path, 0)? {
        Preview::Jpeg(b) => Some(b),
        _ => None,
    }
}

/// SOF3 = lossless JPEG (raw sensor data, not a viewable preview).
fn is_lossless_jpeg(b: &[u8]) -> bool {
    let mut i = 2;
    while i + 4 < b.len() && i < 65536 {
        if b[i] != 0xFF {
            return false;
        }
        let m = b[i + 1];
        if m == 0xC3 {
            return true;
        }
        if (0xC0..=0xC2).contains(&m) || m == 0xDA {
            return false;
        }
        i += 2 + u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
    }
    false
}

/// Sony cards keep a small JPEG per clip in `M4ROOT/THMBNL/<clip>T01.JPG`.
pub fn sony_clip_thumbnail(video: &Path) -> Option<PathBuf> {
    let stem = video.file_stem()?.to_string_lossy().to_string();
    let m4root = video.parent()?.parent()?; // …/M4ROOT/CLIP/C0001.MP4
    ["T01.JPG", "T01.jpg"].iter().map(|s| m4root.join("THMBNL").join(format!("{stem}{s}"))).find(|p| p.is_file())
}
