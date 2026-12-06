//! File classification and shot-time extraction.
//!
//! Shot time is read with a tiny TIFF/EXIF walker that only seeks to the few
//! bytes it needs, so scanning a card of 25 MB RAWs reads kilobytes, not gigabytes.

use chrono::{DateTime, Local, NaiveDateTime};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Raw,
    /// Camera-rendered image (JPEG / HEIF) — the "sidecar" of a RAW when both exist.
    Jpeg,
    Video,
    /// Sony clip metadata (C0001M01.XML) that belongs to a video.
    Sidecar,
    /// Lightroom/ACR edit sidecar (DSC00001.xmp): always travels with its photo.
    Xmp,
    /// TIFF / PNG / PSD: rendered or edited images (treated as exports unless they carry camera data).
    Rendered,
}

impl Kind {
    /// Which preset governs this kind.
    pub fn is_video(self) -> bool {
        matches!(self, Kind::Video | Kind::Sidecar)
    }
}

/// The file formats shotseer tells apart, finer than [`Kind`]: what a caller asks ("a DNG?", "a HEIF?")
/// instead of testing extensions itself. One row each in [`FORMATS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// A camera maker's own raw (ARW, NEF, CR3…).
    CameraRaw,
    /// Adobe's DNG: a raw that keeps its metadata inside, often with a rendered preview.
    Dng,
    Jpeg,
    /// HEVC-coded stills: iPhone HEIC, Sony HIF.
    Heif,
    Video,
    /// Sony's clip metadata (C0001M01.XML).
    ClipXml,
    Xmp,
    Png,
    Tiff,
    /// Photoshop's PSD / PSB.
    Psd,
}

/// One row of [`FORMATS`].
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct FormatRow {
    pub format: Format,
    pub kind: Kind,
    /// Lowercase extensions, the usual one first (what a file of this format is named when it arrives
    /// without a name: the phone receiver).
    pub exts: &'static [&'static str],
    /// Do these first bytes ([`head`]) say the file is this format? Rows are tried in order: raws
    /// before TIFF and the video brands, whose containers they share. `|_| false`: known by name only.
    #[serde(skip)]
    pub magic: fn(&[u8]) -> bool,
}

/// HEIF brands (`ftyp` major brand) of stills.
const HEIF_BRANDS: &[&[u8; 4]] = &[b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1"];

fn ftyp_brand(b: &[u8]) -> Option<&[u8]> {
    (b.len() >= 12 && &b[4..8] == b"ftyp").then(|| &b[8..12])
}

/// Every format by extension and the [`Kind`] it files under: the one table (also the UI's,
/// `MEDIA_FORMATS` in bindings.ts).
pub const FORMATS: &[FormatRow] = &[
    FormatRow { format: Format::Dng, kind: Kind::Raw, exts: &["dng"], magic: |b| craft_raw::probe(b) == Some(craft_raw::RawFormat::Dng) },
    FormatRow {
        format: Format::CameraRaw,
        kind: Kind::Raw,
        exts: &["arw", "srf", "sr2", "cr2", "cr3", "nef", "nrw", "raf", "orf", "rw2", "pef", "srw"],
        magic: |b| craft_raw::probe(b).is_some(),
    },
    FormatRow { format: Format::Jpeg, kind: Kind::Jpeg, exts: &["jpg", "jpeg"], magic: |b| b.starts_with(&[0xFF, 0xD8, 0xFF]) },
    FormatRow {
        format: Format::Heif,
        kind: Kind::Jpeg,
        exts: &["heic", "heif", "hif"],
        magic: |b| ftyp_brand(b).is_some_and(|br| HEIF_BRANDS.iter().any(|h| &h[..] == br)),
    },
    FormatRow {
        format: Format::Video,
        kind: Kind::Video,
        exts: &["mp4", "mov", "m4v", "mts", "m2ts", "avi"],
        // An ISO media file of any other brand, AVI, or an MPEG transport stream (M2TS: 4 bytes before each packet).
        magic: |b| {
            ftyp_brand(b).is_some()
                || (b.starts_with(b"RIFF") && b.get(8..12) == Some(b"AVI "))
                || (b.first() == Some(&0x47) && b.get(188) == Some(&0x47))
                || (b.get(4) == Some(&0x47) && b.get(196) == Some(&0x47))
        },
    },
    FormatRow { format: Format::ClipXml, kind: Kind::Sidecar, exts: &["xml"], magic: |_| false },
    FormatRow { format: Format::Xmp, kind: Kind::Xmp, exts: &["xmp"], magic: |_| false },
    FormatRow { format: Format::Png, kind: Kind::Rendered, exts: &["png"], magic: |b| b.starts_with(b"\x89PNG\r\n\x1a\n") },
    FormatRow {
        format: Format::Tiff,
        kind: Kind::Rendered,
        exts: &["tif", "tiff"],
        magic: |b| b.starts_with(b"II*\0") || b.starts_with(b"MM\0*"),
    },
    FormatRow { format: Format::Psd, kind: Kind::Rendered, exts: &["psd", "psb"], magic: |b| b.starts_with(b"8BPS") },
];

fn row(path: &Path) -> Option<&'static FormatRow> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    FORMATS.iter().find(|r| r.exts.contains(&ext.as_str()))
}

/// The file's format, from its name (scans read thousands of names; contents are read later by
/// the decoder the format names).
pub fn format(path: &Path) -> Option<Format> {
    row(path).map(|r| r.format)
}

pub fn classify(path: &Path) -> Option<Kind> {
    row(path).map(|r| r.kind)
}

impl Format {
    /// The [`Kind`] this format files under.
    pub fn kind(self) -> Kind {
        FORMATS.iter().find(|r| r.format == self).map_or(Kind::Rendered, |r| r.kind)
    }

    /// The usual extension for this format.
    pub fn ext(self) -> &'static str {
        FORMATS.iter().find(|r| r.format == self).and_then(|r| r.exts.first()).copied().unwrap_or("bin")
    }
}

/// What these first bytes are, by the first row whose test they pass; None: not a format shotseer
/// knows by content.
pub fn sniff(head: &[u8]) -> Option<Format> {
    FORMATS.iter().find(|r| (r.magic)(head)).map(|r| r.format)
}

/// A file's first bytes, enough for [`sniff`]: 4 KB, or 1 MB for the containers whose raw makers
/// craft-raw tells apart from their headers (TIFF-shaped, and Canon's CR3).
pub fn head(path: &Path) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let mut b = vec![];
    (&mut f).take(4096).read_to_end(&mut b).ok()?;
    if (b.starts_with(b"II") || b.starts_with(b"MM") || ftyp_brand(&b) == Some(b"crx ")) && b.len() == 4096 {
        f.take((1 << 20) - 4096).read_to_end(&mut b).ok()?;
    }
    Some(b)
}

/// What the file really is, for the decoders (a scan of a card goes by names alone): its content
/// ([`sniff`]), except between raws: craft-raw's probe says "a raw" for TIFF-shaped files without a
/// DNGVersion, so a raw's name says which raw (a JPEG named .ARW is still the JPEG it is).
pub fn confirmed(path: &Path) -> Option<Format> {
    let named = format(path);
    match (head(path).as_deref().and_then(sniff), named) {
        (Some(c), Some(n)) if c.kind() == Kind::Raw && n.kind() == Kind::Raw => Some(n),
        (Some(c), _) => Some(c),
        (None, n) => n,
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
    /// EXIF orientation (1 = upright).
    pub orientation: u16,
    /// Written by an editor (Lightroom, Photoshop…), not the camera: an export.
    pub export: bool,
    /// Sub-second part of `taken` in milliseconds, when the camera wrote it (bursts are many per second).
    pub subsec_ms: Option<u32>,
    /// Exposure compensation in EV (a bracket steps it).
    pub exposure_bias: Option<f64>,
    /// The light the frame took in, in stops ([`Meta::exposure`]): a bracket that keeps the
    /// compensation at 0 and steps shutter and ISO (the A7 V's Shooting for HDR) steps this.
    pub exposure: Option<f64>,
    /// One frame of a set the camera shot to be merged ([`Meta::multi_frame`]).
    pub multi_frame: bool,
    /// Its place in the set ([`Meta::sequence`]).
    pub sequence: Option<u16>,
    /// Which camera body took it: make, model and serial number where the file has them (E-A7:
    /// each body's clock offset is kept by this name, `timeline`).
    pub body: Option<String>,
}

impl Item {
    pub fn from_path(path: &Path) -> Option<Item> {
        let kind = classify(path)?;
        let md = std::fs::metadata(path).ok()?;
        if !md.is_file() {
            return None;
        }
        let mtime = md.modified().ok()?;
        let meta = match kind {
            Kind::Raw | Kind::Jpeg | Kind::Rendered => read_meta(path),
            _ => None,
        };
        let orientation = meta.as_ref().map(|m| m.orientation).unwrap_or(1);
        let subsec_ms = meta.as_ref().and_then(|m| m.subsec_ms);
        let exposure_bias = meta.as_ref().and_then(|m| m.exposure_bias);
        let exposure = meta.as_ref().and_then(Meta::exposure);
        let multi_frame = meta.as_ref().is_some_and(|m| m.multi_frame);
        let sequence = meta.as_ref().and_then(|m| m.sequence);
        let body = meta.as_ref().and_then(Meta::body);
        let export = match kind {
            Kind::Raw | Kind::Jpeg => meta.as_ref().is_some_and(Meta::is_export),
            // TIFF/PNG/PSD count as exports unless they carry an untouched camera signature.
            Kind::Rendered => meta.as_ref().is_none_or(|m| m.is_export() || m.make.is_none()),
            _ => false,
        };
        let exif = match kind {
            Kind::Raw | Kind::Jpeg | Kind::Rendered => meta.and_then(|m| m.taken),
            Kind::Sidecar => sony_xml_time(path),
            Kind::Video => sidecar_for(path).and_then(|x| sony_xml_time(&x)).or_else(|| dji_name_time(path)).or_else(|| mp4_time(path)),
            Kind::Xmp => None,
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
            orientation,
            export,
            subsec_ms,
            exposure_bias,
            exposure,
            multi_frame,
            sequence,
            body,
        })
    }

    /// The shot this file belongs to, as the import view shows it and its selection names it: the
    /// group key, except that a clip and its sidecar are a shot of their own even when a photo
    /// shares the name (a Live Photo's HEIC and MOV land in different libraries).
    pub fn shot_id(&self) -> String {
        if self.kind.is_video() { format!("{}#video", self.group) } else { self.group.clone() }
    }

    /// Cheap identity that survives card reformats: name + size + shot time.
    /// Two different photos practically never collide on all three.
    pub fn ledger_key(&self) -> String {
        format!("{}|{}|{}", self.name.to_ascii_uppercase(), self.size, self.taken.format("%Y%m%dT%H%M%S"))
    }
}

/// Camera metadata shown in the viewer (all optional; RAW and JPEG both carry it).
#[derive(Debug, Clone, Default, serde::Serialize, specta::Type)]
pub struct Meta {
    #[specta(type = Option<String>)]
    pub taken: Option<NaiveDateTime>,
    /// EXIF orientation 1..8 (6 = rotate 90° CW, 8 = 90° CCW, 3 = 180°).
    pub orientation: u16,
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    /// f-number, e.g. 2.8
    pub aperture: Option<f64>,
    /// exposure time in seconds, e.g. 0.004
    pub shutter: Option<f64>,
    /// focal length in mm
    pub focal: Option<f64>,
    /// EXIF Software: camera firmware ("ILCE-7M5 v1.00") or the editor that wrote the file.
    pub software: Option<String>,
    /// Exposure compensation in EV (brackets step this).
    pub exposure_bias: Option<f64>,
    /// Sub-second part of the shot time, in milliseconds (bursts are many per second).
    pub subsec_ms: Option<u32>,
    /// EXIF OffsetTimeOriginal in minutes east of UTC ("+10:00" → 600): which zone `taken`'s wall
    /// clock is in. Most cameras don't write it.
    pub offset_minutes: Option<i32>,
    /// EXIF BodySerialNumber, when the camera writes it (tells two bodies of one model apart).
    pub serial: Option<String>,
    /// Where it was taken: [latitude, longitude] in degrees (north and east positive), from the EXIF
    /// GPS block. A sidecar's location wins over it ([`crate::places::gps_of`]).
    pub gps: Option<[f64; 2]>,
    /// One frame of a set the camera shot to be merged (the A7 V's Shooting for HDR and NR Shooting,
    /// 4, 8 or 16 RAWs at 30 fps; `merge`): read from Sony's maker note, [`sony_set_frame`].
    pub multi_frame: bool,
    /// A set frame's place in its set, from 1 (Sony's 0xb04a): two sets shot within a second of each
    /// other part where it starts again.
    pub sequence: Option<u16>,
}

impl Meta {
    /// The camera body's name: "SONY ILCE-7M5 #4021337" (make, model, serial where present).
    pub fn body(&self) -> Option<String> {
        let model = self.model.as_deref().map(str::trim).filter(|m| !m.is_empty())?;
        let make = self.make.as_deref().map(str::trim).filter(|m| !m.is_empty() && !model.starts_with(*m));
        let mut b = match make {
            Some(m) => format!("{m} {model}"),
            None => model.to_string(),
        };
        if let Some(s) = self.serial.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            b.push_str(" #");
            b.push_str(s);
        }
        Some(b)
    }
}

/// Editors and converters whose files are exports, not camera originals.
const EDITORS: &[&str] = &[
    "lightroom",
    "photoshop",
    "capture one",
    "dxo",
    "darktable",
    "gimp",
    "luminar",
    "snapseed",
    "affinity",
    "rawtherapee",
    "on1",
    "pixelmator",
    "picasa",
    "photo editor",
    "acdsee",
    "skylum",
    "topaz",
    "canva",
    "facetune",
    "vsco",
];

impl Meta {
    /// Was this file written by an editor (an export) rather than the camera or a lossless converter?
    /// Adobe DNG Converter output counts as an original.
    pub fn is_export(&self) -> bool {
        let sw = self.software.as_deref().unwrap_or("").to_lowercase();
        EDITORS.iter().any(|e| sw.contains(e))
    }
}

/// Read EXIF DateTimeOriginal from a JPEG or any TIFF-based RAW (ARW, DNG, NEF, CR2…).
pub fn shot_time(path: &Path) -> Option<NaiveDateTime> {
    read_meta(path).and_then(|m| m.taken)
}

/// An EXIF offset tag ("+10:00", "-03:30") in minutes east of UTC.
pub fn parse_offset(s: &str) -> Option<i32> {
    let s = s.trim().trim_end_matches('\0');
    let (sign, rest) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => return None,
    };
    let (h, m) = rest.split_once(':')?;
    let (h, m): (i32, i32) = (h.parse().ok()?, m.parse().ok()?);
    ((0..=14).contains(&h) && (0..60).contains(&m)).then_some(sign * (h * 60 + m))
}

/// Open a JPEG or TIFF-based file and locate its TIFF header.
pub(crate) fn open_tiff(path: &Path) -> Option<(BufReader<File>, Tiff)> {
    let f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut r = BufReader::with_capacity(16 * 1024, f);
    let mut magic = [0u8; 8];
    r.read_exact(&mut magic).ok()?;
    let base = if magic[0] == 0xFF && magic[1] == 0xD8 {
        find_jpeg_exif(&mut r)?
    } else if &magic[..2] == b"II" || &magic[..2] == b"MM" {
        0
    } else if &magic[4..8] == b"ftyp" {
        find_bmff_exif(&mut r, len)? // HEIF / HEIC / Sony HIF
    } else {
        return None;
    };
    r.seek(SeekFrom::Start(base)).ok()?;
    let mut h = [0u8; 8];
    r.read_exact(&mut h).ok()?;
    let mut t = Tiff { le: &h[..2] == b"II", base, ifd0: 0 };
    t.ifd0 = t.u32([h[4], h[5], h[6], h[7]]);
    Some((r, t))
}

/// Read the metadata shotseer cares about, seeking only to the bytes needed. Files that aren't JPEG,
/// TIFF-based or HEIF (Canon CR3, Fujifilm RAF) are read by LightCraft's `craft-metadata`.
impl Meta {
    /// The light the frame took in, in stops (brighter is higher): log2(shutter × ISO/100 / f²).
    pub fn exposure(&self) -> Option<f64> {
        let (t, iso, n) = (self.shutter?, self.iso?, self.aperture?);
        (t > 0.0 && iso > 0 && n > 0.0).then(|| (t * f64::from(iso) / 100.0 / (n * n)).log2())
    }
}

pub fn read_meta(path: &Path) -> Option<Meta> {
    let Some((mut r, t)) = open_tiff(path) else { return craft_meta(path) };
    let ifd0 = t.ifd(&mut r, t.ifd0);
    let mut m = Meta { orientation: 1, ..Default::default() };
    let get = |ifd: &[Entry], tag: u16| ifd.iter().find(|e| e.tag == tag).cloned();
    let parse = |s: String| NaiveDateTime::parse_from_str(&s, "%Y:%m:%d %H:%M:%S").ok();
    m.make = get(&ifd0, 0x010F).and_then(|e| t.ascii(&mut r, &e));
    m.model = get(&ifd0, 0x0110).and_then(|e| t.ascii(&mut r, &e));
    m.software = get(&ifd0, 0x0131).and_then(|e| t.ascii(&mut r, &e)).filter(|s| !s.is_empty());
    m.orientation = get(&ifd0, 0x0112).map(|e| t.int(&e) as u16).filter(|o| (1..=8).contains(o)).unwrap_or(1);
    if let Some(ptr) = get(&ifd0, 0x8769) {
        let exif = t.ifd(&mut r, t.int(&ptr));
        m.taken = get(&exif, 0x9003).and_then(|e| t.ascii(&mut r, &e)).and_then(parse);
        m.iso = get(&exif, 0x8827).map(|e| t.int(&e));
        m.aperture = get(&exif, 0x829D).and_then(|e| t.rational(&mut r, &e));
        m.shutter = get(&exif, 0x829A).and_then(|e| t.rational(&mut r, &e));
        m.focal = get(&exif, 0x920A).and_then(|e| t.rational(&mut r, &e));
        m.lens = get(&exif, 0xA434).and_then(|e| t.ascii(&mut r, &e)).filter(|s| !s.is_empty());
        m.exposure_bias = get(&exif, 0x9204).and_then(|e| t.rational(&mut r, &e));
        m.subsec_ms = get(&exif, 0x9291).and_then(|e| t.ascii(&mut r, &e)).and_then(|s| {
            let d: String = s.chars().filter(char::is_ascii_digit).take(3).collect();
            let n: u32 = d.parse().ok()?;
            Some(n * 10u32.pow(3 - d.len() as u32))
        });
        m.serial = get(&exif, 0xA431).and_then(|e| t.ascii(&mut r, &e)).filter(|s| !s.trim().is_empty());
        m.offset_minutes = get(&exif, 0x9011).and_then(|e| t.ascii(&mut r, &e)).and_then(|s| parse_offset(&s));
        m.sequence = get(&exif, 0x927C).and_then(|e| sony_set_frame(&mut r, &t, &e));
        m.multi_frame = m.sequence.is_some();
    }
    if let Some(ptr) = get(&ifd0, 0x8825) {
        m.gps = read_gps_ifd(&mut r, &t, t.int(&ptr));
    }
    if m.taken.is_none() {
        m.taken = get(&ifd0, 0x0132).and_then(|e| t.ascii(&mut r, &e)).and_then(parse);
    }
    Some(m)
}

/// Sony's maker note (an IFD whose offsets are the file's, after a `SONY DSC \0\0\0` header on older
/// bodies, straight away on newer ones such as the A7 V): a frame of a set shot to be merged (the
/// A7 V's Shooting for HDR and NR Shooting, and any body with them) is shot in Continuous release mode
/// (0xb049 = 2) with its place in the sequence (0xb04a ≥ 1), and the sequence's length in the
/// enciphered block 0x9400 ([`sony_sequence_length`]) is the set's: 4 on every set the owner's A7 V
/// shot, where a plain burst says 0 (continuous) and a single shot 1 (ExifTool's Sony tables). A frame
/// of a pixel-shift group (0x202f) is never one. Tag 0x2025 is no sign either way: the owner's sets
/// carry 0, 5 and 7 there, and so do single shots (a rule on it merged two shots a second apart and
/// missed sets). The frame's place in its set when it is one.
fn sony_set_frame<R: Read + Seek>(r: &mut R, t: &Tiff, note: &Entry) -> Option<u16> {
    let off = t.u32(note.val);
    let mut head = [0u8; 12];
    if note.count < 14 || r.seek(SeekFrom::Start(t.base + off as u64)).is_err() || r.read_exact(&mut head).is_err() {
        return None;
    }
    let at = if head.starts_with(b"SONY DSC ") { off + 12 } else { off };
    let ifd = t.ifd(r, at);
    let tag = |id: u16| ifd.iter().find(|e| e.tag == id);
    let continuous = tag(0xb049).is_some_and(|e| t.int(e) == 2);
    let place = tag(0xb04a).map(|e| t.int(e)).filter(|n| (1..0xffff).contains(n))?;
    if tag(0x202f).is_some_and(|e| sony_pixel_shift(r, t, e)) {
        return None;
    }
    let length = tag(0x9400).and_then(|e| sony_sequence_length(r, t, e));
    (continuous && length.is_some_and(|n| (2..=64).contains(&n))).then_some(place as u16)
}

/// The sequence's length in Sony's block 0x9400, deciphered (Sony's substitution: a byte `b` below
/// 249 is stored as `b³ mod 249`, others as they are). The block has three layouts, told apart as
/// ExifTool tells them, by its first byte as stored: 0x07/0x09/0x0a (Tag9400a: the 2011–2012 DSC, NEX
/// and SLT bodies), length at 34; 0x0c (Tag9400b: NEX-3N, ILCE-3000/3500, SLT-A58, RX100 II…) at 30;
/// 0x23 and later (Tag9400c: every ILCE from the A7 and A6000 on, A7 V 0x41, A7R VI 0x43) at 22, the
/// shots in the sequence (30 is the files it made). A first byte newer than ExifTool's list is taken
/// as Tag9400c, as every body since 2013 has been; anything else (the DSC-H90's 0xd0, the double
/// cipher of 0x04/0x5e/0xe7) has no length here.
fn sony_sequence_length<R: Read + Seek>(r: &mut R, t: &Tiff, e: &Entry) -> Option<u8> {
    let mut b = [0u8; 35];
    if (e.count as usize) < b.len() {
        return None;
    }
    r.seek(SeekFrom::Start(t.base + t.u32(e.val) as u64)).ok()?;
    r.read_exact(&mut b).ok()?;
    let at = match b[0] {
        0x07 | 0x09 | 0x0a => 34,
        0x0c => 30,
        0x23..=0x7f => 22,
        _ => return None,
    };
    Some(sony_decipher(b[at]))
}

/// A frame of a pixel-shift group: 0x202f's first four bytes (the group's id) set; all zero is "n/a".
fn sony_pixel_shift<R: Read + Seek>(r: &mut R, t: &Tiff, e: &Entry) -> bool {
    if e.count < 4 {
        return false;
    }
    if e.count == 4 {
        return e.val != [0; 4];
    }
    let mut b = [0u8; 4];
    r.seek(SeekFrom::Start(t.base + t.u32(e.val) as u64)).is_ok() && r.read_exact(&mut b).is_ok() && b != [0; 4]
}

fn sony_decipher(c: u8) -> u8 {
    if c >= 249 {
        return c;
    }
    (0..249u32).find(|&b| b * b * b % 249 == c as u32).map_or(c, |b| b as u8)
}

/// The head of a file read by `craft-metadata` (see [`craft_meta`]); also the lens step's identity of such files.
pub(crate) fn craft_metadata(path: &Path) -> Option<craft_metadata::Metadata> {
    let read = |n: u64| -> Option<craft_metadata::Metadata> {
        let mut b = vec![];
        File::open(path).ok()?.take(n).read_to_end(&mut b).ok()?;
        let m = craft_metadata::extract(&b);
        (m.make.is_some() || m.capture_time.is_some()).then_some(m)
    };
    read(1 << 20).or_else(|| read(4 << 20))
}

/// `craft-metadata`'s reading of a file's head: CR3 keeps its metadata in the `moov` box and RAF in the
/// JPEG near its start, so the first MB nearly always holds it (4 MB when it doesn't). None when nothing
/// is found, as for a file this reader can't open.
fn craft_meta(path: &Path) -> Option<Meta> {
    let c = craft_metadata(path)?;
    let text = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let taken = c.capture_time.as_ref().and_then(|d| {
        chrono::NaiveDate::from_ymd_opt(d.year as i32, d.month as u32, d.day as u32)?.and_hms_opt(
            d.hour as u32,
            d.minute as u32,
            d.second as u32,
        )
    });
    Some(Meta {
        taken,
        orientation: c.orientation.map_or(1, |o| o.to_exif()),
        make: text(c.make),
        model: text(c.model),
        lens: text(c.lens_model),
        iso: c.iso,
        aperture: c.f_number,
        shutter: c.exposure_time,
        focal: c.focal_length,
        software: text(c.software),
        exposure_bias: c.exposure_bias,
        subsec_ms: c.capture_time.as_ref().map(|d| d.millis as u32).filter(|&ms| ms > 0),
        offset_minutes: c.capture_time.as_ref().and_then(|d| d.offset_minutes).map(i32::from),
        serial: text(c.serial_number),
        gps: c.gps.and_then(|g| crate::places::valid([g.latitude, g.longitude])),
        multi_frame: false,
        sequence: None,
    })
}

/// The EXIF GPS block at `off`: latitude and longitude with their N/S, E/W references.
fn read_gps_ifd<R: Read + Seek>(r: &mut R, t: &Tiff, off: u32) -> Option<[f64; 2]> {
    let gps = t.ifd(r, off);
    let get = |tag: u16| gps.iter().find(|e| e.tag == tag).cloned();
    let dms = |r: &mut R, tag: u16| -> Option<f64> {
        let v = t.rationals(r, &get(tag)?, 3);
        let (d, m, s) = (*v.first()?, v.get(1).copied().unwrap_or(0.0), v.get(2).copied().unwrap_or(0.0));
        Some(d + m / 60.0 + s / 3600.0)
    };
    let reference = |r: &mut R, tag: u16| get(tag).and_then(|e| t.ascii(r, &e)).map(|s| s.trim().to_ascii_uppercase());
    let (lat, lon) = (dms(r, 0x0002)?, dms(r, 0x0004)?);
    let lat = if reference(r, 0x0001).as_deref() == Some("S") { -lat } else { lat };
    let lon = if reference(r, 0x0003).as_deref() == Some("W") { -lon } else { lon };
    crate::places::valid([lat, lon])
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

/// A big-endian unsigned integer of `n` (0…8) bytes at the reader's position.
fn read_be<R: Read>(r: &mut R, n: usize) -> Option<u64> {
    if n > 8 {
        return None;
    }
    let mut b = [0u8; 8];
    r.read_exact(&mut b[8 - n..]).ok()?;
    Some(u64::from_be_bytes(b))
}

/// The ISO-BMFF box of type `want` among the boxes between `start` and `end`: (payload, box end).
fn bmff_child<R: Read + Seek>(r: &mut R, start: u64, end: u64, want: &[u8; 4]) -> Option<(u64, u64)> {
    let mut at = start;
    for _ in 0..1024 {
        if at.checked_add(8)? > end {
            return None;
        }
        r.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 8];
        r.read_exact(&mut h).ok()?;
        let (mut size, mut head) = (u32::from_be_bytes(h[..4].try_into().ok()?) as u64, 8);
        if size == 1 {
            size = read_be(r, 8)?;
            head = 16;
        } else if size == 0 {
            size = end - at;
        }
        let next = at.checked_add(size)?;
        if size < head || next > end {
            return None;
        }
        if &h[4..8] == want {
            return Some((at + head, next));
        }
        at = next;
    }
    None
}

/// HEIF / HEIC / Sony HIF: the `Exif` item, found through `meta` → `iinf` (which item) and `iloc`
/// (where it is); returns the offset of its TIFF header. Reads a few hundred bytes.
fn find_bmff_exif<R: Read + Seek>(r: &mut R, len: u64) -> Option<u64> {
    let (meta, meta_end) = bmff_child(r, 0, len, b"meta")?;
    let inside = meta.checked_add(4)?; // a full box: version + flags first
    // iinf: which item is the Exif block.
    let (iinf, iinf_end) = bmff_child(r, inside, meta_end, b"iinf")?;
    r.seek(SeekFrom::Start(iinf)).ok()?;
    let v = read_be(r, 4)? >> 24;
    let count = read_be(r, if v == 0 { 2 } else { 4 })?;
    let mut at = iinf + if v == 0 { 6 } else { 8 };
    let mut exif_id = None;
    for _ in 0..count.min(4096) {
        let Some((infe, next)) = bmff_child(r, at, iinf_end, b"infe") else { break };
        r.seek(SeekFrom::Start(infe)).ok()?;
        let iv = read_be(r, 4)? >> 24;
        if iv >= 2 {
            let id = read_be(r, if iv == 2 { 2 } else { 4 })?;
            let _protection = read_be(r, 2)?;
            let mut ty = [0u8; 4];
            r.read_exact(&mut ty).ok()?;
            if &ty == b"Exif" {
                exif_id = Some(id);
                break;
            }
        }
        at = next;
    }
    let exif_id = exif_id?;
    // iloc: where that item's bytes are (construction method 0: an offset into the file).
    let (iloc, _) = bmff_child(r, inside, meta_end, b"iloc")?;
    r.seek(SeekFrom::Start(iloc)).ok()?;
    let v = read_be(r, 4)? >> 24;
    let sizes = read_be(r, 2)?;
    let (off_size, len_size, base_size, idx_size) =
        ((sizes >> 12) as usize & 15, (sizes >> 8) as usize & 15, (sizes >> 4) as usize & 15, sizes as usize & 15);
    let idx_size = if v == 1 || v == 2 { idx_size } else { 0 };
    let items = read_be(r, if v < 2 { 2 } else { 4 })?;
    for _ in 0..items.min(65536) {
        let id = read_be(r, if v < 2 { 2 } else { 4 })?;
        let method = if v == 1 || v == 2 { read_be(r, 2)? & 15 } else { 0 };
        let _data_ref = read_be(r, 2)?;
        let base = read_be(r, base_size)?;
        let extents = read_be(r, 2)?;
        let mut first = None;
        for _ in 0..extents {
            read_be(r, idx_size)?;
            let off = read_be(r, off_size)?;
            let _len = read_be(r, len_size)?;
            first.get_or_insert(off);
        }
        if id == exif_id {
            if method != 0 {
                return None;
            }
            // The item starts with a 4-byte offset to the TIFF header (past "Exif\0\0").
            let item = base.checked_add(first?)?;
            r.seek(SeekFrom::Start(item)).ok()?;
            let skip = read_be(r, 4)?;
            let tiff = item.checked_add(4)?.checked_add(skip)?;
            return (tiff.checked_add(8)? <= len).then_some(tiff);
        }
    }
    None
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub tag: u16,
    pub ty: u16,
    pub count: u32,
    pub val: [u8; 4],
}

pub(crate) struct Tiff {
    pub le: bool,
    pub base: u64,
    pub ifd0: u32,
}

impl Tiff {
    pub fn u16(&self, b: [u8; 2]) -> u16 {
        if self.le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
    }
    pub fn u32(&self, b: [u8; 4]) -> u32 {
        if self.le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }
    }
    /// All entries of the IFD at `off` (relative to the TIFF header).
    pub fn ifd<R: Read + Seek>(&self, r: &mut R, off: u32) -> Vec<Entry> {
        self.ifd_with_next(r, off).0
    }
    /// Entries plus the offset of the next IFD in the chain (0 = none).
    pub fn ifd_with_next<R: Read + Seek>(&self, r: &mut R, off: u32) -> (Vec<Entry>, u32) {
        let mut go = || -> Option<(Vec<Entry>, u32)> {
            if off == 0 {
                return None;
            }
            r.seek(SeekFrom::Start(self.base + off as u64)).ok()?;
            let mut b2 = [0u8; 2];
            r.read_exact(&mut b2).ok()?;
            let n = self.u16(b2).min(1024) as usize;
            let mut e = vec![0u8; n * 12 + 4];
            r.read_exact(&mut e).ok()?;
            let entries = e[..n * 12]
                .as_chunks::<12>()
                .0
                .iter()
                .map(|c| Entry {
                    tag: self.u16([c[0], c[1]]),
                    ty: self.u16([c[2], c[3]]),
                    count: self.u32([c[4], c[5], c[6], c[7]]),
                    val: [c[8], c[9], c[10], c[11]],
                })
                .collect();
            let next = self.u32([e[n * 12], e[n * 12 + 1], e[n * 12 + 2], e[n * 12 + 3]]);
            Some((entries, next))
        };
        go().unwrap_or_default()
    }
    /// SHORT or LONG scalar.
    pub fn int(&self, e: &Entry) -> u32 {
        if e.ty == 3 { self.u16([e.val[0], e.val[1]]) as u32 } else { self.u32(e.val) }
    }
    /// LONG/SHORT array (e.g. SubIFD offsets).
    pub fn ints<R: Read + Seek>(&self, r: &mut R, e: &Entry) -> Vec<u32> {
        let size = if e.ty == 3 { 2 } else { 4 };
        let n = e.count.min(64) as usize;
        let bytes = if n * size <= 4 {
            e.val[..n * size].to_vec()
        } else {
            let mut b = vec![0u8; n * size];
            if r.seek(SeekFrom::Start(self.base + self.u32(e.val) as u64)).is_err() || r.read_exact(&mut b).is_err() {
                return vec![];
            }
            b
        };
        bytes
            .chunks_exact(size)
            .map(|c| if size == 2 { self.u16([c[0], c[1]]) as u32 } else { self.u32([c[0], c[1], c[2], c[3]]) })
            .collect()
    }
    pub fn ascii<R: Read + Seek>(&self, r: &mut R, e: &Entry) -> Option<String> {
        let mut buf = vec![0u8; e.count.min(128) as usize];
        if e.count <= 4 {
            let n = buf.len();
            buf.copy_from_slice(&e.val[..n]);
        } else {
            r.seek(SeekFrom::Start(self.base + self.u32(e.val) as u64)).ok()?;
            r.read_exact(&mut buf).ok()?;
        }
        Some(String::from_utf8_lossy(&buf).trim_end_matches('\0').trim().to_string())
    }
    /// Up to `max` unsigned RATIONALs (GPS degrees, minutes, seconds); a zero denominator reads as 0.
    pub fn rationals<R: Read + Seek>(&self, r: &mut R, e: &Entry, max: usize) -> Vec<f64> {
        if e.ty != 5 || e.count == 0 {
            return vec![];
        }
        let n = (e.count as usize).min(max);
        let mut b = vec![0u8; n * 8];
        if r.seek(SeekFrom::Start(self.base + self.u32(e.val) as u64)).is_err() || r.read_exact(&mut b).is_err() {
            return vec![];
        }
        b.as_chunks::<8>()
            .0
            .iter()
            .map(|c| {
                let (n, d) = (self.u32([c[0], c[1], c[2], c[3]]), self.u32([c[4], c[5], c[6], c[7]]));
                if d == 0 { 0.0 } else { n as f64 / d as f64 }
            })
            .collect()
    }
    pub fn rational<R: Read + Seek>(&self, r: &mut R, e: &Entry) -> Option<f64> {
        if e.ty != 5 && e.ty != 10 {
            return None;
        }
        r.seek(SeekFrom::Start(self.base + self.u32(e.val) as u64)).ok()?;
        let mut b = [0u8; 8];
        r.read_exact(&mut b).ok()?;
        let (n, d) = (self.u32([b[0], b[1], b[2], b[3]]), self.u32([b[4], b[5], b[6], b[7]]));
        if e.ty == 10 {
            // SRATIONAL (signed): exposure bias can be negative.
            return (d != 0).then(|| n as i32 as f64 / d as i32 as f64);
        }
        (d != 0).then(|| n as f64 / d as f64)
    }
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

/// DJI names files after the camera-local time they started: `DJI_20261121083216_0005_D.MP4`.
/// That matches how photos' EXIF times work (camera clock), unlike the MP4's UTC time.
pub fn dji_name_time(path: &Path) -> Option<NaiveDateTime> {
    let name = path.file_name()?.to_string_lossy();
    let rest = name.strip_prefix("DJI_")?;
    let digits = rest.get(..14).filter(|d| d.bytes().all(|b| b.is_ascii_digit()))?;
    NaiveDateTime::parse_from_str(digits, "%Y%m%d%H%M%S").ok()
}

/// When a QuickTime/MP4 clip started recording, from its `moov/mvhd` box (stored as UTC,
/// shown in this computer's time zone). Walks box headers only, so a 17 GB clip costs a few reads.
pub fn mp4_time(path: &Path) -> Option<NaiveDateTime> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let (moov, moov_len) = find_box(&mut f, 0, len, b"moov")?;
    let (mvhd, _) = find_box(&mut f, moov, moov.checked_add(moov_len)?, b"mvhd")?;
    f.seek(SeekFrom::Start(mvhd)).ok()?;
    let mut b = [0u8; 12];
    f.read_exact(&mut b).ok()?;
    let secs = if b[0] == 1 { u64::from_be_bytes(b[4..12].try_into().ok()?) } else { u32::from_be_bytes(b[4..8].try_into().ok()?) as u64 };
    // Seconds since 1904-01-01 UTC; 0 (or anything before 2000) means the camera didn't set it.
    let unix = secs.checked_sub(2_082_844_800)? as i64;
    if unix < 946_684_800 {
        return None;
    }
    // TODO: this converts with this computer's *current* zone rules, so a clip shot across a DST
    // change (or imported in another zone than it was shot in) lands an hour or more off its
    // camera-local time. Kept as is for now; a fix needs the camera's offset (e.g. from photos
    // shot alongside), not the importing machine's.
    Some(DateTime::from_timestamp(unix, 0)?.with_timezone(&Local).naive_local())
}

/// Find a child box by type between `start` and `end`; returns (payload offset, payload length).
fn find_box(f: &mut File, start: u64, end: u64, want: &[u8; 4]) -> Option<(u64, u64)> {
    let mut at = start;
    // At most a few thousand boxes; every step must move forward and stay inside `end`.
    for _ in 0..4096 {
        if at.checked_add(8)? > end {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u32::from_be_bytes(h[..4].try_into().ok()?) as u64;
        let mut head = 8;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes(h[8..16].try_into().ok()?);
            head = 16;
        } else if size == 0 {
            size = end - at;
        }
        let next = at.checked_add(size)?;
        if size < head || next > end {
            return None;
        }
        if &h[4..8] == want {
            return Some((at + head, size - head));
        }
        at = next;
    }
    None
}

#[cfg(test)]
mod sony_set_tests {
    use super::*;

    /// A little-endian TIFF with an Exif IFD whose maker note is a bare Sony IFD (as the A7 V writes it)
    /// holding 0x2025 (four bytes), 0xb049 (release mode), 0xb04a (sequence number) and 0x9400 (48 bytes,
    /// enciphered, the sequence length at 0x1e).
    fn sony_tiff(tag_2025: [u8; 4], release: u16, sequence: u16, length: u8) -> Vec<u8> {
        sony_tiff_of(0x41, [0; 4], tag_2025, release, sequence, length)
    }

    /// `first`: the 0x9400 block's first byte as stored (its layout: 0x41 is the A7 V's Tag9400c); the
    /// length goes where that layout keeps it, and a decoy 4 in the other layouts' places.
    /// `shift`: 0x202f's pixel-shift group id (zero: none).
    fn sony_tiff_of(first: u8, shift: [u8; 4], tag_2025: [u8; 4], release: u16, sequence: u16, length: u8) -> Vec<u8> {
        let model = "ILCE-7M5";
        let entry = |tag: u16, ty: u16, count: u32, val: [u8; 4]| {
            let mut e = vec![];
            e.extend(tag.to_le_bytes());
            e.extend(ty.to_le_bytes());
            e.extend(count.to_le_bytes());
            e.extend(val);
            e
        };
        let short = |v: u16| [v.to_le_bytes()[0], v.to_le_bytes()[1], 0, 0];
        let ifd = |entries: Vec<Vec<u8>>| {
            let mut b = (entries.len() as u16).to_le_bytes().to_vec();
            for e in entries {
                b.extend(e);
            }
            b.extend(0u32.to_le_bytes());
            b
        };
        // Layout: header (8), IFD0 at 8 (2 entries: 30 bytes), Exif IFD at 38 (1 entry), maker note at 56
        // (5 entries: 66 bytes), the 0x9400 block after it, then the model's name.
        let (exif_at, note_at) = (38u32, 56u32);
        let block_at = note_at + 66;
        let model_at = block_at + 48;
        let mut name = model.as_bytes().to_vec();
        name.push(0);
        let mut block = vec![0u8; 48];
        let cipher = |v: u8| ((v as u32).pow(3) % 249) as u8;
        let at = match first {
            0x07 | 0x09 | 0x0a => 34,
            0x0c => 30,
            _ => 22,
        };
        for k in [22, 30, 34] {
            block[k] = cipher(4);
        }
        block[at] = cipher(length);
        block[0] = first;
        let note = ifd(vec![
            entry(0x2025, 1, 4, tag_2025),
            entry(0x202f, 7, 4, shift),
            entry(0x9400, 7, block.len() as u32, block_at.to_le_bytes()),
            entry(0xb049, 3, 1, short(release)),
            entry(0xb04a, 3, 1, short(sequence)),
        ]);
        let mut b = b"II*\0".to_vec();
        b.extend(8u32.to_le_bytes());
        b.extend(ifd(vec![entry(0x0110, 2, name.len() as u32, model_at.to_le_bytes()), entry(0x8769, 4, 1, exif_at.to_le_bytes())]));
        b.extend(ifd(vec![entry(0x927C, 7, note.len() as u32 + 48, note_at.to_le_bytes())]));
        assert_eq!(b.len() as u32, note_at);
        b.extend(note);
        assert_eq!(b.len() as u32, block_at);
        b.extend(block);
        b.extend(name);
        b
    }

    fn multi(bytes: Vec<u8>) -> bool {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("DSC00001.ARW");
        std::fs::write(&p, bytes).unwrap();
        read_meta(&p).expect("read").multi_frame
    }

    /// The rule over real files: `SHOTSEER_SET_SCAN=<folder> cargo test --lib -- --ignored sets_in --nocapture`
    /// lists every raw it calls a set frame. Reads only.
    #[test]
    #[ignore]
    fn sets_in_a_folder() {
        let Some(dir) = std::env::var_os("SHOTSEER_SET_SCAN") else { return };
        let mut n = 0;
        for e in
            walkdir::WalkDir::new(dir).into_iter().flatten().filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("arw")))
        {
            n += 1;
            if read_meta(e.path()).is_some_and(|m| m.multi_frame) {
                println!("set frame: {}", e.path().display());
            }
        }
        println!("{n} raws read");
    }

    #[test]
    fn sony_cipher_round_trips() {
        for b in 0..=255u8 {
            let c = if b < 249 { ((b as u32).pow(3) % 249) as u8 } else { b };
            assert_eq!(sony_decipher(c), b);
        }
        assert_eq!(sony_decipher(0x40), 4, "the byte the owner's sets carry");
    }

    #[test]
    fn a_set_frame_is_continuous_numbered_and_of_a_sets_length() {
        // The owner's A7 V sets: 0x2025 at 5 (2026-12-05), 7 and 0 (2026-12-06), all four frames long.
        for first in [0, 5, 7] {
            assert!(multi(sony_tiff([first, 3, 0, 0], 2, 3, 4)), "0x2025 first byte {first}");
        }
        assert!(multi(sony_tiff([0, 0, 0, 0], 2, 1, 16)), "a 16-frame NR set");
    }

    #[test]
    fn ordinary_shots_and_bursts_are_never_a_set_whatever_0x2025_says() {
        // Seen on the owner's A7 V on single shots: 0x2025 at 0, 2, 4, 5 and 7 with Normal release.
        for first in [0, 2, 4, 5, 7] {
            assert!(!multi(sony_tiff([first, 1, 0, 0], 0, 0, 1)), "0x2025 first byte {first}, Normal, Single");
        }
        assert!(!multi(sony_tiff([5, 0, 0, 0], 2, 1, 0)), "a plain continuous burst");
        assert!(!multi(sony_tiff([5, 0, 0, 0], 2, 0, 4)), "no place in a sequence");
        assert!(!multi(sony_tiff([5, 0, 0, 0], 0, 1, 4)), "not continuous");
    }

    /// The sequence's length is read where the block's layout keeps it (ExifTool's Tag9400a/b/c, told
    /// apart by the first byte): a plain burst (0, continuous) is never a set, whatever the other
    /// layouts' places hold.
    #[test]
    fn the_length_is_read_where_each_layout_keeps_it() {
        for first in [0x0a, 0x0c, 0x23, 0x24, 0x31, 0x41, 0x43, 0x50] {
            assert!(multi(sony_tiff_of(first, [0; 4], [0, 0, 0, 0], 2, 2, 4)), "a set, layout {first:#x}");
            assert!(!multi(sony_tiff_of(first, [0; 4], [0, 0, 0, 0], 2, 2, 0)), "a plain burst, layout {first:#x}");
        }
        assert!(!multi(sony_tiff_of(0xd0, [0; 4], [0, 0, 0, 0], 2, 2, 4)), "a layout nobody decodes");
        assert!(!multi(sony_tiff_of(0x41, [7, 0, 0, 0], [0, 0, 0, 0], 2, 2, 4)), "a pixel-shift group");
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("DSC00002.ARW");
        std::fs::write(&p, sony_tiff([0, 0, 0, 0], 2, 3, 4)).unwrap();
        assert_eq!(read_meta(&p).unwrap().sequence, Some(3), "its place in the set");
    }
}
