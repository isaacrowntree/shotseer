//! File classification and shot-time extraction.
//!
//! Shot time is read with a tiny TIFF/EXIF walker that only seeks to the few
//! bytes it needs, so scanning a card of 25 MB RAWs reads kilobytes, not gigabytes.

use chrono::{DateTime, Local, NaiveDateTime};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Raw,
    /// Camera-rendered image (JPEG / HEIF) — the "sidecar" of a RAW when both exist.
    Jpeg,
    Video,
    /// Sony clip metadata (C0001M01.XML) that belongs to a video.
    Sidecar,
}

impl Kind {
    /// Which preset governs this kind.
    pub fn is_video(self) -> bool {
        matches!(self, Kind::Video | Kind::Sidecar)
    }
}

const RAW_EXT: &[&str] = &[
    "arw", "srf", "sr2", "dng", "cr2", "cr3", "nef", "nrw", "raf", "orf", "rw2", "pef", "srw",
];
const JPEG_EXT: &[&str] = &["jpg", "jpeg", "hif", "heif", "heic"];
const VIDEO_EXT: &[&str] = &["mp4", "mov", "mts", "m2ts", "avi"];

pub fn classify(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if RAW_EXT.contains(&ext.as_str()) {
        Some(Kind::Raw)
    } else if JPEG_EXT.contains(&ext.as_str()) {
        Some(Kind::Jpeg)
    } else if VIDEO_EXT.contains(&ext.as_str()) {
        Some(Kind::Video)
    } else if ext == "xml" {
        Some(Kind::Sidecar)
    } else {
        None
    }
}

/// One media file found on a source.
#[derive(Debug, Clone)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub mtime: std::time::SystemTime,
    pub kind: Kind,
    /// When the shot was taken (EXIF DateTimeOriginal, else file mtime), camera-local time.
    pub taken: NaiveDateTime,
    /// Was `taken` from EXIF (true) or the file's mtime (false)?
    pub taken_exact: bool,
    /// Files sharing a group key are one shot (DSC00012.ARW + DSC00012.JPG).
    pub group: String,
}

impl Item {
    pub fn from_path(path: &Path) -> Option<Item> {
        let kind = classify(path)?;
        let md = std::fs::metadata(path).ok()?;
        if !md.is_file() {
            return None;
        }
        let mtime = md.modified().ok()?;
        let exif = match kind {
            Kind::Raw | Kind::Jpeg => shot_time(path),
            Kind::Sidecar => sony_xml_time(path),
            Kind::Video => sidecar_for(path).and_then(|x| sony_xml_time(&x)),
        };
        let taken_exact = exif.is_some();
        let taken = exif.unwrap_or_else(|| DateTime::<Local>::from(mtime).naive_local());
        let name = path.file_name()?.to_string_lossy().into_owned();
        let mut stem = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
        if kind == Kind::Sidecar {
            stem = sidecar_stem(&stem).to_string();
        }
        let dir = path.parent().map(|p| p.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        Some(Item {
            path: path.to_path_buf(),
            name,
            size: md.len(),
            mtime,
            kind,
            taken,
            taken_exact,
            group: format!("{dir}/{stem}"),
        })
    }

    /// Cheap identity that survives card reformats: name + size + shot time.
    /// Two different photos practically never collide on all three.
    pub fn ledger_key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.name.to_ascii_uppercase(),
            self.size,
            self.taken.format("%Y%m%dT%H%M%S")
        )
    }
}

/// Read EXIF DateTimeOriginal from a JPEG or any TIFF-based RAW (ARW, DNG, NEF, CR2…).
pub fn shot_time(path: &Path) -> Option<NaiveDateTime> {
    let mut r = BufReader::with_capacity(16 * 1024, File::open(path).ok()?);
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).ok()?;
    let tiff_base = if magic[0] == 0xFF && magic[1] == 0xD8 {
        find_jpeg_exif(&mut r)?
    } else if &magic[..2] == b"II" || &magic[..2] == b"MM" {
        0
    } else {
        return None;
    };
    tiff_datetime(&mut r, tiff_base)
}

/// Walk JPEG segments to the APP1 "Exif\0\0" block; return offset of its TIFF header.
fn find_jpeg_exif<R: Read + Seek>(r: &mut R) -> Option<u64> {
    let mut pos = 2u64;
    for _ in 0..64 {
        r.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 4];
        r.read_exact(&mut h).ok()?;
        if h[0] != 0xFF {
            return None;
        }
        let marker = h[1];
        let len = u16::from_be_bytes([h[2], h[3]]) as u64;
        if marker == 0xDA || marker == 0xD9 {
            return None; // start of scan: no EXIF
        }
        if marker == 0xE1 {
            let mut id = [0u8; 6];
            r.read_exact(&mut id).ok()?;
            if &id == b"Exif\0\0" {
                return Some(pos + 4 + 6);
            }
        }
        pos += 2 + len;
    }
    None
}

struct Tiff {
    le: bool,
    base: u64,
}

impl Tiff {
    fn u16(&self, b: [u8; 2]) -> u16 {
        if self.le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
    }
    fn u32(&self, b: [u8; 4]) -> u32 {
        if self.le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }
    }
    /// Find `tag` in the IFD at `off`; return (type, count, raw 4-byte value field).
    fn find<R: Read + Seek>(&self, r: &mut R, off: u32, tag: u16) -> Option<(u16, u32, [u8; 4])> {
        r.seek(SeekFrom::Start(self.base + off as u64)).ok()?;
        let mut b2 = [0u8; 2];
        r.read_exact(&mut b2).ok()?;
        let n = self.u16(b2).min(1024);
        let mut e = vec![0u8; n as usize * 12];
        r.read_exact(&mut e).ok()?;
        e.chunks_exact(12).find_map(|c| {
            (self.u16([c[0], c[1]]) == tag).then(|| {
                (self.u16([c[2], c[3]]), self.u32([c[4], c[5], c[6], c[7]]), [c[8], c[9], c[10], c[11]])
            })
        })
    }
    fn ascii<R: Read + Seek>(&self, r: &mut R, count: u32, val: [u8; 4]) -> Option<String> {
        let mut buf = vec![0u8; count.min(64) as usize];
        if count <= 4 {
            let n = buf.len();
            buf.copy_from_slice(&val[..n]);
        } else {
            r.seek(SeekFrom::Start(self.base + self.u32(val) as u64)).ok()?;
            r.read_exact(&mut buf).ok()?;
        }
        Some(String::from_utf8_lossy(&buf).trim_end_matches('\0').trim().to_string())
    }
}

fn tiff_datetime<R: Read + Seek>(r: &mut R, base: u64) -> Option<NaiveDateTime> {
    r.seek(SeekFrom::Start(base)).ok()?;
    let mut h = [0u8; 8];
    r.read_exact(&mut h).ok()?;
    let t = Tiff { le: &h[..2] == b"II", base };
    let ifd0 = t.u32([h[4], h[5], h[6], h[7]]);
    let parse = |s: String| NaiveDateTime::parse_from_str(&s, "%Y:%m:%d %H:%M:%S").ok();
    // Prefer DateTimeOriginal (0x9003) in the EXIF sub-IFD (0x8769)…
    if let Some((_, _, v)) = t.find(r, ifd0, 0x8769) {
        if let Some((_, n, v)) = t.find(r, t.u32(v), 0x9003) {
            if let Some(d) = t.ascii(r, n, v).and_then(parse) {
                return Some(d);
            }
        }
    }
    // …fall back to IFD0 DateTime (0x0132).
    let (_, n, v) = t.find(r, ifd0, 0x0132)?;
    t.ascii(r, n, v).and_then(parse)
}

/// "c1962m01" -> "c1962" (Sony names the clip XML `<clip>M01.XML`).
fn sidecar_stem(stem: &str) -> &str {
    let b = stem.as_bytes();
    if b.len() > 3 && (b[b.len() - 3] == b'm' || b[b.len() - 3] == b'M') && b[b.len() - 2..].iter().all(u8::is_ascii_digit) {
        &stem[..stem.len() - 3]
    } else {
        stem
    }
}

/// The Sony XML that belongs to a clip, if present.
pub fn sidecar_for(video: &Path) -> Option<PathBuf> {
    let dir = video.parent()?;
    let stem = video.file_stem()?.to_string_lossy();
    ["M01.XML", "M01.xml", "m01.xml"].iter().map(|s| dir.join(format!("{stem}{s}"))).find(|p| p.is_file())
}

/// `<CreationDate value="2026-10-23T11:49:24+10:00"/>` -> camera-local time.
pub fn sony_xml_time(path: &Path) -> Option<NaiveDateTime> {
    let mut buf = vec![0u8; 8192];
    let n = File::open(path).ok()?.read(&mut buf).ok()?;
    let s = String::from_utf8_lossy(&buf[..n]);
    let i = s.find("<CreationDate value=\"")? + 21;
    let v = s.get(i..i + 19)?;
    NaiveDateTime::parse_from_str(v, "%Y-%m-%dT%H:%M:%S").ok()
}
