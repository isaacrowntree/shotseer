//! What a file says about its lens: identity (EXIF 2.3 lens tags), the camera's own lens
//! corrections (Sony maker notes and raw tags) and the correction data some files carry (Sony's
//! raw records, DNG opcodes). [`read`] reads a few kilobytes, like `media::read_meta`; the correction
//! data ([`corrections`]) comes from craft-raw's read of the whole file.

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
    let Some((mut r, t)) = open_tiff(path) else { return read_other(path) };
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

    // The maker notes' settings; [`corrections`] adds the raw's record of them where these are silent.
    f.in_camera = sony_flags;
    Some(f)
}

/// [`read`] for files Siftshot's TIFF reader can't open (Canon CR3, Fujifilm RAF), from `craft-metadata`:
/// the lens's identity and the exposure. The camera's own settings aren't read for these makes (unknown,
/// so never corrected twice); their correction data is craft-raw's ([`corrections`]).
fn read_other(path: &Path) -> Option<FileLens> {
    let c = crate::media::craft_metadata(path)?;
    let text = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| meaningful(s));
    let pos = |v: Option<f64>| v.filter(|v| v.is_finite() && *v > 0.0);
    Some(FileLens {
        make: text(c.make),
        model: text(c.model),
        lens_make: text(c.lens_make),
        lens_model: text(c.lens_model),
        lens_spec: c.lens_spec.filter(|s| s[0] > 0.0),
        focal: pos(c.focal_length),
        focal_35: pos(c.focal_length_35mm),
        aperture: pos(c.f_number),
        orientation: c.orientation.map_or(1, |o| o.to_exif()),
        ..Default::default()
    })
}

/// The correction data the file carries, read only where a correction is worked out (the catalog and the
/// lens list need [`read`] alone): Sony's raw records ([`sony_records`]), else the DNG opcodes craft-raw
/// reads (a DNG's own lists, and what it derives from a maker's raw tags once checked against that
/// camera's picture: Nikon's NEFInfo on the Z bodies). Both read the whole file once (kept per file).
pub fn corrections(f: &mut FileLens, path: &Path) {
    if let Some((sony, raw)) = sony_records(path) {
        f.sony = sony;
        // Maker notes first (the settings themselves), then the raw's record of them.
        f.in_camera = InCamera {
            distortion: f.in_camera.distortion.or(raw.distortion),
            vignetting: f.in_camera.vignetting.or(raw.vignetting),
            ca: f.in_camera.ca.or(raw.ca),
        };
    }
    if f.sony.is_none() {
        f.opcodes = file_opcodes(path);
    }
}

/// [`read`] with [`corrections`].
pub fn read_with_corrections(path: &Path) -> Option<FileLens> {
    let mut f = read(path)?;
    corrections(&mut f, path);
    Some(f)
}

/// Sony's raw-file correction records as craft-raw reads them (`RawInfo::lens_metadata`: the raw IFD's
/// 0x7031–0x7037 and, where the raw IFD lacks one, its encrypted SR2SubIFD copy; a malformed record is
/// dropped, not guessed at): the tables, for [`SonyParams`]' conversion, and the camera's settings.
fn sony_records(path: &Path) -> Option<(Option<SonyParams>, InCamera)> {
    use craft_raw::lens_metadata::SonySettingMeaning as M;
    let info = probe(path)?;
    let s = info.lens_metadata.sony.as_ref()?;
    let on = |m: Option<M>| match m? {
        M::Off => Some(false),
        M::Auto | M::ForcedAuto => Some(true),
        _ => None,
    };
    let flags = InCamera {
        vignetting: on(s.shading.setting.value.map(|v| v.meaning)),
        ca: on(s.chromatic_aberration.setting.value.map(|v| v.meaning)),
        distortion: on(s.distortion.setting.value.map(|v| v.meaning)),
    };
    let params = s.distortion.table.value.map(|d| SonyParams {
        distortion: d.to_vec(),
        ca_r: s.chromatic_aberration.table.value.map(|c| c[0].to_vec()).unwrap_or_default(),
        ca_b: s.chromatic_aberration.table.value.map(|c| c[1].to_vec()).unwrap_or_default(),
        vignetting: s.shading.table.value.map(|v| v.to_vec()).unwrap_or_default(),
    });
    Some((params, flags))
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
