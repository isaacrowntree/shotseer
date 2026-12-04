//! What a file says about its lens: identity (EXIF 2.3 lens tags), the camera's own lens
//! corrections (Sony maker notes and raw tags) and the correction data some files carry (Sony's
//! raw SubIFD parameters, DNG opcodes). Reads a few kilobytes, like `media::read_meta`.

use super::model::{self, DngOpcodes, SonyParams};
use crate::media::{Entry, Tiff, open_tiff};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Did the camera apply a correction to the picture it rendered (its JPEG, or the preview in its
/// raw)? `None`: the file doesn't say, which siftshot treats as "maybe", so never corrects twice.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InCamera {
    pub distortion: Option<bool>,
    pub vignetting: Option<bool>,
    pub ca: Option<bool>,
}

/// Everything read from one file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileLens {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
    /// LensSpecification: min focal, max focal, f-number at min focal, at max focal (0 = unknown).
    pub lens_spec: Option<[f64; 4]>,
    pub focal: Option<f64>,
    pub focal_35: Option<f64>,
    pub aperture: Option<f64>,
    /// Metres (EXIF SubjectDistance), when the camera writes it.
    pub focus_distance: Option<f64>,
    pub orientation: u16,
    pub in_camera: InCamera,
    pub sony: Option<SonyParams>,
    /// Lens opcodes from the file as craft-raw reads them (a DNG's own; Nikon's, derived), on the crop.
    pub opcodes: Option<DngOpcodes>,
    /// A DNG (its raw data may be developed by `dng.rs`, which applies no opcodes).
    pub is_dng: bool,
    /// The picture being corrected was developed from this raw by siftshot (`crate::rawdev`), not
    /// rendered by the camera: set by the caller, never read from the file.
    pub developed: bool,
}

fn bytes<R: Read + Seek>(t: &Tiff, r: &mut R, e: &Entry, size: usize, max: usize) -> Option<Vec<u8>> {
    let n = (e.count as usize).checked_mul(size)?;
    if n == 0 || n > max {
        return None;
    }
    if n <= 4 {
        return Some(e.val[..n].to_vec());
    }
    let mut b = vec![0u8; n];
    r.seek(SeekFrom::Start(t.base + t.u32(e.val) as u64)).ok()?;
    r.read_exact(&mut b).ok()?;
    Some(b)
}

fn sshorts<R: Read + Seek>(t: &Tiff, r: &mut R, e: &Entry) -> Vec<i16> {
    if e.ty != 3 && e.ty != 8 {
        return vec![];
    }
    bytes(t, r, e, 2, 4096).map(|b| b.as_chunks::<2>().0.iter().map(|c| t.u16([c[0], c[1]]) as i16).collect()).unwrap_or_default()
}

fn rationals<R: Read + Seek>(t: &Tiff, r: &mut R, e: &Entry) -> Vec<f64> {
    if e.ty != 5 && e.ty != 10 {
        return vec![];
    }
    bytes(t, r, e, 8, 4096)
        .map(|b| {
            b.as_chunks::<8>()
                .0
                .iter()
                .map(|c| {
                    let (n, d) = (t.u32([c[0], c[1], c[2], c[3]]), t.u32([c[4], c[5], c[6], c[7]]));
                    if d == 0 {
                        0.0
                    } else if e.ty == 10 {
                        n as i32 as f64 / d as i32 as f64
                    } else {
                        n as f64 / d as f64
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A lens name that names nothing: Sony writes "----" (or nothing) for a lens without contacts.
pub fn meaningful(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty() && s.chars().any(|c| c.is_ascii_alphanumeric()) && !s.eq_ignore_ascii_case("unknown") && s != "0"
}

pub fn read(path: &Path) -> Option<FileLens> {
    let (mut r, t) = open_tiff(path)?;
    let mut f = FileLens { orientation: 1, ..Default::default() };
    f.is_dng = crate::media::confirmed(path) == Some(crate::media::Format::Dng);
    let ifd0 = t.ifd(&mut r, t.ifd0);
    let find = |ifd: &[Entry], tag: u16| ifd.iter().find(|e| e.tag == tag).cloned();
    let text = |r: &mut std::io::BufReader<std::fs::File>, e: Option<Entry>| e.and_then(|e| t.ascii(r, &e)).filter(|s| meaningful(s));
    f.make = text(&mut r, find(&ifd0, 0x010F));
    f.model = text(&mut r, find(&ifd0, 0x0110));
    f.orientation = find(&ifd0, 0x0112).map(|e| t.int(&e) as u16).filter(|o| (1..=8).contains(o)).unwrap_or(1);

    let mut sony_flags = InCamera::default();
    if let Some(p) = find(&ifd0, 0x8769) {
        let exif = t.ifd(&mut r, t.int(&p));
        let one = |r: &mut _, tag: u16| {
            find(&exif, tag).and_then(|e| rationals(&t, r, &e).first().copied()).filter(|v| v.is_finite() && *v > 0.0)
        };
        f.focal = one(&mut r, 0x920A);
        f.aperture = one(&mut r, 0x829D);
        f.focus_distance = one(&mut r, 0x9206).filter(|d| *d < 1e6);
        f.focal_35 = find(&exif, 0xA405).map(|e| t.int(&e) as f64).filter(|v| *v > 0.0);
        f.lens_make = text(&mut r, find(&exif, 0xA433));
        f.lens_model = text(&mut r, find(&exif, 0xA434));
        let spec = find(&exif, 0xA432).map(|e| rationals(&t, &mut r, &e)).unwrap_or_default();
        if spec.len() == 4 && spec[0] > 0.0 {
            f.lens_spec = Some([spec[0], spec[1], spec[2], spec[3]]);
        }
        // Sony maker notes: the in-camera "Lens Comp." settings (0x2011 shading, 0x2012 lateral
        // CA, 0x2013 distortion: 0 Off, 2 Auto; ExifTool Sony tags).
        if f.make.as_deref().is_some_and(|m| m.to_ascii_uppercase().starts_with("SONY"))
            && let Some(mn) = find(&exif, 0x927C)
            && mn.count > 12
        {
            let at = t.u32(mn.val);
            let mut head = [0u8; 12];
            if r.seek(SeekFrom::Start(t.base + at as u64)).is_ok() && r.read_exact(&mut head).is_ok() {
                let skip = if head.starts_with(b"SONY DSC ") || head.starts_with(b"SONY CAM ") || head.starts_with(b"SONY MOBILE") {
                    12
                } else {
                    0
                };
                let mn_ifd = t.ifd(&mut r, at + skip);
                let flag = |tag: u16| {
                    mn_ifd.iter().find(|e| e.tag == tag).and_then(|e| match t.int(e) {
                        0 => Some(false),
                        2 => Some(true),
                        _ => None,
                    })
                };
                sony_flags = InCamera { vignetting: flag(0x2011), ca: flag(0x2012), distortion: flag(0x2013) };
            }
        }
    }

    // Raw IFDs (ARW: the raw SubIFD; DNG: the raw SubIFD or IFD0) carry Sony's correction data
    // and the DNG opcode lists.
    let mut ifds = vec![ifd0.clone()];
    if let Some(sub) = find(&ifd0, 0x014A) {
        for off in t.ints(&mut r, &sub).into_iter().take(8) {
            ifds.push(t.ifd(&mut r, off));
        }
    }
    let mut raw_flags = InCamera::default();
    for ifd in &ifds {
        let tag = |tag: u16| find(ifd, tag);
        if let (Some(d), Some(c), Some(v)) = (tag(0x7037), tag(0x7035), tag(0x7032)) {
            let (d, c, v) = (sshorts(&t, &mut r, &d), sshorts(&t, &mut r, &c), sshorts(&t, &mut r, &v));
            f.sony = f.sony.take().or_else(|| SonyParams::from_tags(&d, &c, &v));
        }
        // The raw's record of the same settings (ExifTool EXIF 0x7031 / 0x7034 / 0x7036).
        let int16 = |r: &mut _, e: Option<Entry>| e.and_then(|e| sshorts(&t, r, &e).first().copied());
        if let Some(v) = int16(&mut r, tag(0x7031)) {
            raw_flags.vignetting = match v {
                256 => Some(false),
                257 | 272 => Some(true),
                _ => raw_flags.vignetting,
            };
        }
        if let Some(v) = int16(&mut r, tag(0x7034)) {
            raw_flags.ca = match v {
                0 => Some(false),
                1 => Some(true),
                _ => raw_flags.ca,
            };
        }
        if let Some(v) = int16(&mut r, tag(0x7036)) {
            raw_flags.distortion = match v {
                0 => Some(false),
                1 | 17 => Some(true),
                _ => raw_flags.distortion,
            };
        }
    }
    // The lens corrections craft-raw reads as DNG opcodes: a DNG's own lists, and what it derives from a
    // maker's raw tags once checked against that camera's picture (Nikon's NEFInfo on the Z bodies).
    // Sony's raw parameters above are read here still.
    if f.sony.is_none() {
        f.opcodes = file_opcodes(path);
    }
    // Maker notes first (the settings themselves), then the raw's record of them.
    f.in_camera = InCamera {
        distortion: sony_flags.distortion.or(raw_flags.distortion),
        vignetting: sony_flags.vignetting.or(raw_flags.vignetting),
        ca: sony_flags.ca.or(raw_flags.ca),
    };
    Some(f)
}

/// craft-raw's header read of a raw (no pixels), kept per file (path, size, time): the lens step asks
/// for every render.
fn probe(path: &Path) -> Option<std::sync::Arc<craft_raw::RawInfo>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    type Key = (std::path::PathBuf, u64, Option<std::time::SystemTime>);
    static SEEN: Mutex<Option<HashMap<Key, Option<Arc<craft_raw::RawInfo>>>>> = Mutex::new(None);
    let m = std::fs::metadata(path).ok()?;
    let key = (path.to_path_buf(), m.len(), m.modified().ok());
    if let Some(hit) = SEEN.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|s| s.get(&key)) {
        return hit.clone();
    }
    let info = std::fs::read(path).ok().and_then(|b| craft_raw::probe_info(&b).ok()).map(Arc::new);
    let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    let seen = seen.get_or_insert_with(HashMap::new);
    if seen.len() > 256 {
        seen.clear();
    }
    seen.insert(key, info.clone());
    info
}

/// The file's warp and vignetting opcodes (lists 2 and 3), moved from the active area DNG lays
/// them on to the camera's default crop, the frame siftshot develops and corrects.
fn file_opcodes(path: &Path) -> Option<DngOpcodes> {
    let info = probe(path)?;
    let (a, c) = (info.active_area, info.crop);
    let (aw, ah) = (a.width as f64, a.height as f64);
    let c = if c.width >= 2 && c.height >= 2 { c } else { craft_raw::Rect::new(0, 0, a.width, a.height) };
    let (cw, ch) = (c.width as f64, c.height as f64);
    // A centre (fractions of the active area) in the crop, and how much the crop's radius 1 is of the
    // active area's: a radius r on the crop is k·r on the active area.
    let reframe = |ctr: [f64; 2]| {
        let (px, py) = (ctr[0] * aw, ctr[1] * ah);
        let k = model::norm(cw, ch, [(px - c.x as f64) / cw, (py - c.y as f64) / ch]) / model::norm(aw, ah, ctr);
        ([((px - c.x as f64) / cw).clamp(0.0, 1.0), ((py - c.y as f64) / ch).clamp(0.0, 1.0)], k)
    };
    // Coefficient i multiplies r^(2i): on the crop it is k^(2i) times as large.
    let scaled = |ks: &[f64], first: i32, k: f64| -> Vec<f64> { ks.iter().zip(first..).map(|(v, i)| v * k.powi(2 * i)).collect() };
    let mut d = DngOpcodes::default();
    for op in info.opcodes.list2.iter().chain(&info.opcodes.list3) {
        match op {
            craft_raw::Opcode::WarpRectilinear { planes, center } if matches!(planes.len(), 1 | 3) => {
                let (ctr, k) = reframe(*center);
                d.warp = planes.iter().map(|p| scaled(&p[..4], 0, k).try_into().unwrap_or([1.0, 0.0, 0.0, 0.0])).collect();
                d.warp_center = ctr;
            }
            craft_raw::Opcode::FixVignetteRadial { k: ks, center } => {
                let (ctr, k) = reframe(*center);
                d.vignette = scaled(ks, 1, k).try_into().ok();
                d.vignette_center = ctr;
            }
            _ => {}
        }
    }
    (d.has_warp() || d.vignette.is_some()).then_some(d)
}
