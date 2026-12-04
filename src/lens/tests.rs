//! Synthetic tests: a known lens distorts, darkens and fringes a pattern, siftshot corrects it,
//! the residual is measured. Files are built here byte by byte (TIFF/ARW, JPEG, DNG), so nothing
//! depends on real photos.

use super::model::*;
use super::*;
use image::{Rgb, RgbImage};

// ---------- a tiny TIFF writer (little-endian) ----------

#[derive(Clone)]
enum V {
    Ascii(&'static str),
    Short(Vec<u16>),
    SShort(Vec<i16>),
    Long(Vec<u32>),
    Rational(Vec<(u32, u32)>),
    Undef(Vec<u8>),
    /// A pointer to another IFD (EXIF, SubIFD).
    Ifd(Vec<(u16, V)>),
    /// A Sony maker note: "SONY DSC \0\0\0" + an IFD (offsets relative to the TIFF header).
    Maker(Vec<(u16, V)>),
}

fn tiff(ifd0: Vec<(u16, V)>) -> Vec<u8> {
    let mut b = b"II*\0\x08\0\0\0".to_vec();
    write_ifd(&mut b, ifd0, 0);
    b
}

/// Write an IFD at the end of `b` (`prefix` bytes of header first); returns its offset.
fn write_ifd(b: &mut Vec<u8>, mut entries: Vec<(u16, V)>, prefix: usize) -> u32 {
    entries.sort_by_key(|e| e.0);
    let start = b.len() + prefix;
    let n = entries.len();
    let data_at = start + 2 + n * 12 + 4;
    // Lay out the values after the IFD.
    let mut data: Vec<u8> = vec![];
    let mut recs = vec![];
    let mut children = vec![];
    for (tag, v) in entries {
        let (ty, count, bytes): (u16, u32, Vec<u8>) = match v {
            V::Ascii(s) => (2, s.len() as u32 + 1, [s.as_bytes(), &[0]].concat()),
            V::Short(v) => (3, v.len() as u32, v.iter().flat_map(|x| x.to_le_bytes()).collect()),
            V::SShort(v) => (8, v.len() as u32, v.iter().flat_map(|x| x.to_le_bytes()).collect()),
            V::Long(v) => (4, v.len() as u32, v.iter().flat_map(|x| x.to_le_bytes()).collect()),
            V::Rational(v) => (5, v.len() as u32, v.iter().flat_map(|(n, d)| [n.to_le_bytes(), d.to_le_bytes()].concat()).collect()),
            V::Undef(v) => (7, v.len() as u32, v),
            V::Ifd(e) => {
                children.push((recs.len(), e, false));
                (4, 1, vec![0; 4])
            }
            V::Maker(e) => {
                children.push((recs.len(), e, true));
                (7, 0, vec![])
            }
        };
        let val = if bytes.len() <= 4 {
            let mut x = bytes.clone();
            x.resize(4, 0);
            x
        } else {
            let off = (data_at + data.len()) as u32;
            data.extend(&bytes);
            if data.len() % 2 == 1 {
                data.push(0);
            }
            off.to_le_bytes().to_vec()
        };
        recs.push((tag, ty, count, val));
    }
    b.resize(start - prefix, 0);
    let mut ifd = (n as u16).to_le_bytes().to_vec();
    let rec_pos = b.len() + 2;
    for (tag, ty, count, val) in &recs {
        ifd.extend(tag.to_le_bytes());
        ifd.extend(ty.to_le_bytes());
        ifd.extend(count.to_le_bytes());
        ifd.extend(val);
    }
    ifd.extend(0u32.to_le_bytes());
    b.extend(ifd);
    b.extend(data);
    for (i, e, maker) in children {
        let at = if maker {
            let at = b.len() as u32;
            b.extend(b"SONY DSC \0\0\0");
            write_ifd(b, e, 0);
            let len = b.len() as u32 - at;
            b[rec_pos + i * 12 + 4..rec_pos + i * 12 + 8].copy_from_slice(&len.to_le_bytes());
            at
        } else {
            write_ifd(b, e, 0)
        };
        b[rec_pos + i * 12 + 8..rec_pos + i * 12 + 12].copy_from_slice(&at.to_le_bytes());
    }
    start as u32
}

fn as_jpeg(tiff: &[u8]) -> Vec<u8> {
    let mut b = vec![0xFF, 0xD8, 0xFF, 0xE1];
    b.extend(((tiff.len() + 8) as u16).to_be_bytes());
    b.extend(b"Exif\0\0");
    b.extend(tiff);
    b.extend([0xFF, 0xD9]);
    b
}

/// Sony A7 IV + FE 85 mm F1.4 GM at 85 mm f/1.4, its in-camera Lens Comp. as given (shading,
/// CA, distortion: true = Auto), with or without the raw's correction parameters.
fn sony(lens: &'static str, comp: [bool; 3], params: bool) -> Vec<u8> {
    let flag = |on: bool| V::Long(vec![if on { 2 } else { 0 }]);
    let exif = vec![
        (0x829D, V::Rational(vec![(14, 10)])),
        (0x920A, V::Rational(vec![(85, 1)])),
        (0x9206, V::Rational(vec![(35, 10)])),
        (0xA432, V::Rational(vec![(85, 1), (85, 1), (14, 10), (14, 10)])),
        (0xA433, V::Ascii("Sony")),
        (0xA434, V::Ascii(lens)),
        (0x927C, V::Maker(vec![(0x2011, flag(comp[0])), (0x2012, flag(comp[1])), (0x2013, flag(comp[2]))])),
    ];
    let mut ifd0 = vec![(0x010F, V::Ascii("SONY")), (0x0110, V::Ascii("ILCE-7M4")), (0x0112, V::Short(vec![1])), (0x8769, V::Ifd(exif))];
    if params {
        let nc = 16i16;
        let dist: Vec<i16> = std::iter::once(nc).chain((0..16).map(|i| -(i * i * 8) as i16)).collect();
        let ca: Vec<i16> =
            std::iter::once(2 * nc).chain((0..16).map(|i| (i * 40) as i16)).chain((0..16).map(|i| -(i * 40) as i16)).collect();
        let vig: Vec<i16> = std::iter::once(nc).chain((0..16).map(|i| (i * i * 6) as i16)).collect();
        // The raw IFD with a 16×16 uncompressed mosaic: craft-raw reads Sony's records only from an ARW
        // it can open.
        ifd0.push((
            0x014A,
            V::Ifd(vec![
                (0x0100, V::Long(vec![16])),
                (0x0101, V::Long(vec![16])),
                (0x0102, V::Short(vec![16])),
                (0x0103, V::Short(vec![1])),
                (0x0106, V::Short(vec![32803])),
                (0x0111, V::Long(vec![STRIP])),
                (0x0115, V::Short(vec![1])),
                (0x0117, V::Long(vec![16 * 16 * 2])),
                (0x828D, V::Short(vec![2, 2])),
                (0x828E, V::Undef(vec![0, 1, 1, 2])),
                (0x7310, V::Short(vec![512; 4])),
                (0x7313, V::Short(vec![2048, 1024, 1024, 1536])),
                (0xC61D, V::Short(vec![16383])),
                (0x7031, V::SShort(vec![if comp[0] { 257 } else { 256 }])),
                (0x7032, V::SShort(vig)),
                (0x7034, V::SShort(vec![comp[1] as i16])),
                (0x7035, V::SShort(ca)),
                (0x7036, V::SShort(vec![comp[2] as i16])),
                (0x7037, V::SShort(dist)),
            ]),
        ));
    }
    let mut b = tiff(ifd0);
    if params {
        let at = b.windows(4).position(|w| w == STRIP.to_le_bytes()).expect("the strip's placeholder");
        let end = b.len() as u32;
        b[at..at + 4].copy_from_slice(&end.to_le_bytes());
        b.extend((0..16 * 16).flat_map(|i: u32| (2000 + (i % 7) as u16 * 100).to_le_bytes()));
    }
    b
}

/// Where the synthetic ARW's mosaic goes, patched once the file's length is known.
const STRIP: u32 = 0x5EED_0FF5;

const LENSFUN_XML: &str = r#"<lensdatabase version="2">
    <camera><maker>Sony</maker><model>ILCE-7M4</model><mount>Sony E</mount><cropfactor>1</cropfactor></camera>
    <lens>
        <maker>Sony</maker>
        <model>FE 85mm f/1.4 GM</model>
        <mount>Sony E</mount>
        <cropfactor>1.0</cropfactor>
        <calibration>
            <distortion model="ptlens" focal="85" a="0.002" b="0.001" c="-0.009"/>
            <tca model="poly3" focal="85.0" vr="1.0000711" vb="0.9998958" />
            <vignetting model="pa" focal="85.0" aperture="1.4" distance="1000" k1="-1.3825791" k2="1.1085159" k3="-0.4890005" />
            <vignetting model="pa" focal="85.0" aperture="2.8" distance="1000" k1="0.0163083" k2="-0.3669586" k3="-0.1078632" />
        </calibration>
    </lens>
</lensdatabase>"#;

fn db() -> lensfun::Db {
    let mut d = lensfun::Db::default();
    d.add(LENSFUN_XML);
    d
}

fn write(dir: &Path, name: &str, b: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

// ---------- detection ----------

#[test]
fn reads_lens_identity_and_sony_settings() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "DSC00001.ARW", &sony("FE 85mm F1.4 GM", [false, true, false], true));
    let f = exif::read_with_corrections(&p).unwrap();
    assert_eq!(f.lens_model.as_deref(), Some("FE 85mm F1.4 GM"));
    assert_eq!(f.lens_make.as_deref(), Some("Sony"));
    assert_eq!(f.focal, Some(85.0));
    assert_eq!(f.aperture, Some(1.4));
    assert_eq!(f.focus_distance, Some(3.5));
    assert_eq!(f.lens_spec, Some([85.0, 85.0, 1.4, 1.4]));
    assert_eq!(f.in_camera, exif::InCamera { vignetting: Some(false), ca: Some(true), distortion: Some(false) });
    let s = f.sony.unwrap();
    assert_eq!(s.distortion.len(), 16);
    assert_eq!(s.distortion[15], -(15 * 15 * 8));
    assert_eq!(s.ca_b[3], -120);
    let rep = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], None, 2048).0;
    assert_eq!(rep.spec.as_deref(), Some("85 mm f/1.4"));
    assert_eq!(rep.camera.as_deref(), Some("SONY ILCE-7M4"));
}

#[test]
fn sony_params_decode_as_darktable() {
    let s = SonyParams::from_tags(&[2, -1638, 0], &[4, 2097, 0, -2097, 0], &[2, 8192, 0]).unwrap();
    let r = s.radial(Parts::ALL);
    let d = r.dist.unwrap();
    // knot 0 at radius 0.5 (= (0 + 0.5) / (2 − 1)), distortion −1638 · 2⁻¹⁴ ≈ −0.1, CA ±2097 · 2⁻²¹ ≈ ±0.001.
    let m = d.at(0.5);
    assert!((m[1] - (1.0 - 1638.0 / 16384.0)).abs() < 1e-9);
    assert!((m[0] / m[1] - (1.0 + 2097.0 / 2097152.0)).abs() < 1e-9);
    assert!((m[2] / m[1] - (1.0 - 2097.0 / 2097152.0)).abs() < 1e-9);
    // vignetting 8192 · 2⁻¹³ = 1 → divisor 2^(0.5 − 2^0) = 2^−0.5 → gain √2.
    assert!((r.vig.unwrap().at(0.5)[0] - 2f64.sqrt()).abs() < 1e-9);
    // A count that doesn't match its data is refused.
    assert!(SonyParams::from_tags(&[17, 0], &[], &[]).is_none());
}

#[test]
fn unknown_lens_is_never_corrected() {
    let d = tempfile::tempdir().unwrap();
    for name in ["----", "", "  "] {
        let p = write(d.path(), "DSC00002.ARW", &sony(if name.is_empty() { " " } else { name }, [false, false, false], false));
        let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db()), 2048);
        assert!(!rep.identified && r.is_none(), "{name:?}: {rep:?}");
        assert!(rep.note.contains("not identified"));
    }
}

// ---------- the fallbacks: file data, then lensfun, then nothing ----------

#[test]
fn fallbacks_file_then_lensfun_then_none() {
    let d = tempfile::tempdir().unwrap();
    let db = db();
    // Everything corrected in camera: nothing to do, whatever data there is.
    let p = write(d.path(), "A.ARW", &sony("FE 85mm F1.4 GM", [true, true, true], true));
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db), 2048);
    assert!(r.is_none() && rep.note.contains("Already corrected in camera"), "{rep:?}");

    // Lens Comp. off, the raw carries Sony's data: the file's own data wins over lensfun.
    let p = write(d.path(), "B.ARW", &sony("FE 85mm F1.4 GM", [false, false, false], true));
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db), 2048);
    assert_eq!(rep.source, Source::File, "{rep:?}");
    assert_eq!(rep.corrects, ["distortion", "vignetting", "chromatic aberration"]);
    let r = r.unwrap();
    assert!(r.dist.is_some() && r.vig.is_some());

    // Only distortion was off in camera: only distortion is corrected.
    let p = write(d.path(), "C.ARW", &sony("FE 85mm F1.4 GM", [true, true, false], true));
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db), 2048);
    assert_eq!(rep.corrects, ["distortion"], "{rep:?}");
    let r = r.unwrap();
    assert!(r.vig.is_none());
    let m = r.dist.unwrap().at(0.8);
    assert_eq!(m[0], m[1], "no CA correction when the camera did it");

    // A camera JPEG (no raw data in it), Lens Comp. off: lensfun when installed…
    let jpg = as_jpeg(&sony("FE 85mm F1.4 GM", [false, false, false], false));
    let p = write(d.path(), "D.JPG", &jpg);
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db), 2048);
    assert_eq!(rep.source, Source::Lensfun, "{rep:?}");
    assert_eq!(rep.corrects, ["distortion", "vignetting", "chromatic aberration"]);
    assert!(r.is_some());
    // …nothing when it isn't, saying why…
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], None, 2048);
    assert!(r.is_none() && rep.source == Source::None);
    assert!(rep.note.contains("lens profiles not installed"), "{rep:?}");
    // …and nothing for a lens the database doesn't have.
    let p = write(d.path(), "E.JPG", &as_jpeg(&sony("FE 50mm F1.2 GM", [false, false, false], false)));
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db), 2048);
    assert!(r.is_none() && rep.note.contains("no profile for this lens"), "{rep:?}");

    // A camera whose JPEG doesn't record its settings: left as the camera rendered it.
    let t = tiff(vec![
        (0x010F, V::Ascii("NIKON CORPORATION")),
        (0x0110, V::Ascii("NIKON Z 6_2")),
        (0x8769, V::Ifd(vec![(0x920A, V::Rational(vec![(50, 1)])), (0xA434, V::Ascii("NIKKOR Z 50mm f/1.8 S"))])),
    ]);
    let p = write(d.path(), "F.JPG", &as_jpeg(&t));
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db), 2048);
    assert!(r.is_none() && rep.note.contains("doesn't say"), "{rep:?}");
}

fn dng_ops() -> Vec<u8> {
    let mut b = 2u32.to_be_bytes().to_vec();
    // WarpRectilinear: 1 plane, kr0..kr3, kt0, kt1, centre.
    let mut p = 1u32.to_be_bytes().to_vec();
    for v in [1.0f64, -0.05, 0.01, 0.0, 0.0, 0.0, 0.5, 0.5] {
        p.extend(v.to_be_bytes());
    }
    b.extend(1u32.to_be_bytes());
    b.extend([1, 4, 0, 0]);
    b.extend(0u32.to_be_bytes());
    b.extend((p.len() as u32).to_be_bytes());
    b.extend(p);
    // FixVignetteRadial: k0..k4, centre.
    let mut p = vec![];
    for v in [0.4f64, 0.1, 0.0, 0.0, 0.0, 0.5, 0.5] {
        p.extend(v.to_be_bytes());
    }
    b.extend(3u32.to_be_bytes());
    b.extend([1, 4, 0, 0]);
    b.extend(1u32.to_be_bytes());
    b.extend((p.len() as u32).to_be_bytes());
    b.extend(p);
    b
}

/// A 16×16 uncompressed DNG 1.4 whose raw IFD carries `ops` as OpcodeList3, read by craft-raw.
fn dng_with_ops(ops: Vec<u8>) -> Vec<u8> {
    let raw = vec![
        (0x00FE, V::Long(vec![0])),
        (0x0100, V::Long(vec![16])),
        (0x0101, V::Long(vec![16])),
        (0x0102, V::Short(vec![16])),
        (0x0103, V::Short(vec![1])),
        (0x0106, V::Short(vec![32803])),
        (0x0111, V::Long(vec![0xCAFE_F00D])),
        (0x0115, V::Short(vec![1])),
        (0x0116, V::Long(vec![16])),
        (0x0117, V::Long(vec![512])),
        (0x828D, V::Short(vec![2, 2])),
        (0x828E, V::Undef(vec![0, 1, 1, 2])),
        (0xC61D, V::Long(vec![4095])),
        (0xC74E, V::Undef(ops)),
    ];
    let mut t = tiff(vec![
        (0x010F, V::Ascii("SONY")),
        (0x0110, V::Ascii("ILCE-7M4")),
        (0x8769, V::Ifd(vec![(0x920A, V::Rational(vec![(85, 1)])), (0xA434, V::Ascii("FE 85mm F1.4 GM"))])),
        (0x014A, V::Ifd(raw)),
        (0xC612, V::Undef(vec![1, 4, 0, 0])),
    ]);
    let at = t.len() as u32;
    t.extend((0..256u16).flat_map(|i| (500 + i).to_le_bytes()));
    let mark = t.windows(4).position(|w| w == 0xCAFE_F00Du32.to_le_bytes()).unwrap();
    t[mark..mark + 4].copy_from_slice(&at.to_le_bytes());
    t
}

#[test]
fn dng_opcodes_are_read_and_used_only_for_raw_develops() {
    // No usable preview: siftshot develops the raw, so the opcodes (as craft-raw reads them) apply,
    // before lensfun, and carry their own framing.
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "G.DNG", &dng_with_ops(dng_ops()));
    let f = exif::read_with_corrections(&p).unwrap();
    let ops = f.opcodes.clone().expect("craft-raw read the opcodes");
    assert_eq!(ops.warp.len(), 1);
    assert!(ops.warp[0].iter().zip([1.0, -0.05, 0.01, 0.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{ops:?}");
    let v = ops.vignette.unwrap();
    assert!((v[0] - 0.4).abs() < 1e-9 && (v[1] - 0.1).abs() < 1e-9, "{v:?}");
    let (rep, r) = decide(&p, &f, &[], Some(&db()), 2048);
    assert_eq!(rep.source, Source::File, "{rep:?}");
    assert_eq!(rep.corrects, ["distortion", "vignetting"]);
    let r = r.unwrap();
    assert!(r.framed);
    assert!((r.dist.as_ref().unwrap().at(1.0)[1] - 0.96).abs() < 1e-3);
    assert!((r.vig.as_ref().unwrap().at(1.0)[0] - 1.5).abs() < 1e-3);

    // The same DNG with a full-size preview rendered by its converter: already corrected.
    let jpeg = crate::preview::encode_jpeg(&RgbImage::from_pixel(2400, 1600, Rgb([90, 90, 90])), 80).unwrap();
    let raw = vec![(0x00FE, V::Long(vec![0])), (0x0106, V::Short(vec![32803])), (0xC74E, V::Undef(dng_ops()))];
    let mut t = tiff(vec![
        (0x010F, V::Ascii("SONY")),
        (0x0110, V::Ascii("ILCE-7M4")),
        (0x0201, V::Long(vec![0xDEAD_BEEF])),
        (0x0202, V::Long(vec![jpeg.len() as u32])),
        (0x8769, V::Ifd(vec![(0x920A, V::Rational(vec![(85, 1)])), (0xA434, V::Ascii("FE 85mm F1.4 GM"))])),
        (0x014A, V::Ifd(raw)),
    ]);
    let at = t.len() as u32;
    t.extend(&jpeg);
    let mark = t.windows(4).position(|w| w == 0xDEAD_BEEFu32.to_le_bytes()).unwrap();
    t[mark..mark + 4].copy_from_slice(&at.to_le_bytes());
    let p = write(d.path(), "H.DNG", &t);
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], Some(&db()), 2048);
    assert!(r.is_none() && rep.note.contains("DNG's preview"), "{rep:?}");
}

#[test]
fn lensfun_database_parses_and_matches_names_exactly() {
    let db = db();
    assert_eq!(db.lenses.len(), 1);
    assert_eq!(db.camera_crop("SONY", "ILCE-7M4"), Some(1.0));
    assert!(db.find(Some("Sony"), "FE 85mm F1.4 GM", 1.0).is_some());
    assert!(db.find(Some("SONY"), "Sony FE 85mm f/1.4 GM", 1.0).is_some());
    assert!(db.find(Some("Sony"), "FE 85mm F1.4 GM II", 1.0).is_none(), "a different lens is not this one");
    assert!(db.find(Some("Sigma"), "FE 85mm F1.4 GM", 1.0).is_none());
    let l = db.find(None, "FE 85mm F1.4 GM", 1.0).unwrap();
    let parts = lensfun::Parts { distortion: true, vignetting: true, ca: true };
    let r = l.radial(85.0, Some(1.4), 1.0, parts).unwrap();
    // ptlens at Hugin r = R · √(1.5² + 1): the corner of a 3:2 full-frame photo.
    let rh = 1.5f64.hypot(1.0);
    let want = 0.002 * rh.powi(3) + 0.001 * rh * rh - 0.009 * rh + 1.0 - 0.002 - 0.001 + 0.009;
    let m = r.dist.as_ref().unwrap().at(1.0);
    assert!((m[1] - want).abs() < 1e-3, "{m:?} vs {want}");
    assert!((m[0] / m[1] - 1.0000711).abs() < 1e-6);
    // pa vignetting at the corner, f/1.4 (exact match).
    let fall = 1.0 - 1.3825791 + 1.1085159 - 0.4890005;
    let g = r.vig.as_ref().unwrap().at(1.0)[0];
    assert!((g * fall - 1.0).abs() < 1e-2, "{g} vs {}", 1.0 / fall);
    // No aperture: no vignetting (never a guess).
    assert!(l.radial(85.0, None, 1.0, parts).unwrap().vig.is_none());
}

// ---------- correcting a synthetic lens ----------

/// The ideal scene: a smooth checker (period 24 px) with a dot every 64 px. Linear RGB 0…1.
fn scene(x: f64, y: f64) -> [f64; 3] {
    let s = ((x / 24.0 * std::f64::consts::PI).sin() * (y / 24.0 * std::f64::consts::PI).sin()) * 0.25 + 0.45;
    [s, s * 0.9 + 0.05, s * 0.8 + 0.1]
}

fn srgb8(l: f64) -> u8 {
    (lin_to_srgb(l.clamp(0.0, 1.0) as f32) * 255.0).round() as u8
}

/// A test lens: barrel distortion, lateral CA growing to the corners, strong vignetting.
fn test_lens() -> Radial {
    Radial {
        center: [0.5, 0.5],
        dist: Some(Curve::sample(256, 1.6, |r| {
            let g = 1.0 - 0.06 * r * r;
            [g * (1.0 + 0.002 * r * r), g, g * (1.0 - 0.002 * r * r)]
        })),
        vig: Some(Curve::sample(256, 1.6, |r| [1.0 / (1.0 - 0.35 * r * r)])),
        framed: false,
    }
}

/// Photograph `scene` through `lens` (w × h): each colour from its own distorted position, darkened.
/// `RgbImage::from_fn`, a row per thread (the synthetic lens inverts its model per pixel).
fn par_image(w: u32, h: u32, f: impl Fn(u32, u32) -> Rgb<u8> + Sync) -> RgbImage {
    let f = &f;
    let raw: Vec<u8> = (0..h).into_par_iter().flat_map_iter(|y| (0..w).flat_map(move |x| f(x, y).0)).collect();
    RgbImage::from_raw(w, h, raw).unwrap()
}

fn photograph(lens: &Radial, w: u32, h: u32) -> RgbImage {
    let c = [lens.center[0] * w as f64, lens.center[1] * h as f64];
    let n = model::norm(w as f64, h as f64, lens.center);
    let d = lens.dist.as_ref().unwrap();
    par_image(w, h, |x, y| {
        let (sx, sy) = (x as f64 + 0.5 - c[0], y as f64 + 0.5 - c[1]);
        let rs = sx.hypot(sy) / n;
        let gain = lens.vig.as_ref().unwrap().at(rs)[0];
        let px: [u8; 3] = std::array::from_fn(|ch| {
            // The undistorted radius r with r · m(r) = rs.
            let mut r = rs;
            for _ in 0..12 {
                r = rs / d.at(r)[ch];
            }
            let k = if rs > 0.0 { r / rs } else { 1.0 };
            srgb8(scene(c[0] + sx * k, c[1] + sy * k)[ch] / gain)
        });
        Rgb(px)
    })
}

/// Mean absolute difference (8-bit) to the ideal scene as the correction shows it (zoomed by
/// `scale` about the centre), over the inner 90 % of the frame.
fn residual(img: &RgbImage, scale: f64) -> f64 {
    let (w, h) = (img.width() as f64, img.height() as f64);
    let (mut sum, mut n) = (0.0, 0.0);
    for y in (img.height() / 20)..(img.height() * 19 / 20) {
        for x in (img.width() / 20)..(img.width() * 19 / 20) {
            let (ox, oy) = (x as f64 + 0.5 - w / 2.0, y as f64 + 0.5 - h / 2.0);
            let ideal = scene(w / 2.0 + ox / scale, h / 2.0 + oy / scale);
            let p = img.get_pixel(x, y);
            for ch in 0..3 {
                sum += (p[ch] as f64 - srgb8(ideal[ch]) as f64).abs();
                n += 1.0;
            }
        }
    }
    sum / n
}

#[test]
fn corrects_a_synthetic_lens() {
    let (w, h) = (900, 600);
    let lens = test_lens();
    let shot = photograph(&lens, w, h);
    let c = Correction::new(&lens, w as f64 / h as f64, 1);
    let fixed = correct(&shot, &c, Layer::Light);
    let before = residual(&shot, 1.0);
    let after = residual(&fixed, c.scale as f64);
    eprintln!("synthetic lens: residual {before:.2} → {after:.2} (8-bit mean abs), auto-fill scale {:.4}", c.scale);
    assert!(before > 8.0, "the test lens must visibly distort ({before})");
    assert!(after < 1.0, "corrected within a level on average ({after})");
    // Barrel correction would leave empty corners at scale 1: the auto-fill zooms so it doesn't.
    assert!(c.scale < 1.0 || c.scale > 0.999);
    for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
        assert!(fixed.get_pixel(x, y)[1] > 20, "corner ({x},{y}) is filled");
    }
}

#[test]
fn geometry_residual_of_a_dot_grid() {
    // Dots on a grid, through the lens, corrected: where each dot lands vs where it should.
    let (w, h) = (1200u32, 800u32);
    let lens = test_lens();
    let c = Correction::new(&lens, 1.5, 1);
    let dots: Vec<(f64, f64)> = (1..6).flat_map(|i| (1..4).map(move |j| (i as f64 * 200.0, j as f64 * 200.0))).collect();
    let dist = lens.dist.as_ref().unwrap();
    let n = model::norm(w as f64, h as f64, [0.5, 0.5]);
    let shot = par_image(w, h, |x, y| {
        let (sx, sy) = (x as f64 + 0.5 - 600.0, y as f64 + 0.5 - 400.0);
        let rs = sx.hypot(sy) / n;
        let mut r = rs;
        for _ in 0..12 {
            r = rs / dist.at(r)[1];
        }
        let k = if rs > 0.0 { r / rs } else { 1.0 };
        let (ux, uy) = (600.0 + sx * k, 400.0 + sy * k);
        let v = dots.iter().map(|d| (-((ux - d.0).powi(2) + (uy - d.1).powi(2)) / 18.0).exp()).sum::<f64>();
        let g = srgb8(v.min(1.0) * 0.9);
        Rgb([g, g, g])
    });
    let fixed = correct(&shot, &c, Layer::Light);
    let mut worst: f64 = 0.0;
    let mut before: f64 = 0.0;
    for &(dx, dy) in &dots {
        // Expected in the corrected picture: the ideal position, zoomed about the centre.
        let (ex, ey) = (600.0 + (dx - 600.0) * c.scale as f64, 400.0 + (dy - 400.0) * c.scale as f64);
        let centroid = |img: &RgbImage, cx: f64, cy: f64| {
            let (mut sx, mut sy, mut s) = (0.0, 0.0, 0.0);
            for y in (cy as i64 - 14).max(0)..(cy as i64 + 14).min(h as i64) {
                for x in (cx as i64 - 14).max(0)..(cx as i64 + 14).min(w as i64) {
                    let v = srgb_to_lin(img.get_pixel(x as u32, y as u32)[1] as f32 / 255.0) as f64;
                    sx += v * (x as f64 + 0.5);
                    sy += v * (y as f64 + 0.5);
                    s += v;
                }
            }
            (sx / s, sy / s)
        };
        let (fx, fy) = centroid(&fixed, ex, ey);
        worst = worst.max((fx - ex).hypot(fy - ey));
        let (bx, by) = centroid(&shot, ex, ey);
        before = before.max((bx - ex).hypot(by - ey));
    }
    eprintln!("dot grid: worst dot {before:.2} px off before, {worst:.3} px after");
    assert!(before > 2.0);
    assert!(worst < 0.25, "{worst}");
}

#[test]
fn dust_in_sensor_coordinates_maps_through_the_distortion() {
    // An off-centre optical centre on a portrait photo (EXIF orientation 6), so both the
    // orientation and the distortion matter. A speck at a sensor position must land where
    // Correction::sensor_to_output says, in the corrected upright picture.
    let mut lens = test_lens();
    lens.center = [0.47, 0.53];
    lens.vig = None;
    let (sensor_w, sensor_h) = (900u32, 600u32);
    let (w, h) = (sensor_h, sensor_w); // upright (portrait)
    let aspect = w as f64 / h as f64;
    let c = Correction::new(&lens, aspect, 6);
    let speck = (0.82f32, 0.21f32); // sensor fractions
    let (ux, uy) = crate::dust::to_upright(speck.0, speck.1, 6);
    let (px, py) = (ux as f64 * w as f64, uy as f64 * h as f64);
    // The recorded upright picture: grey with a dark speck at its sensor position.
    let shot = RgbImage::from_fn(w, h, |x, y| {
        let d2 = (x as f64 + 0.5 - px).powi(2) + (y as f64 + 0.5 - py).powi(2);
        let g = srgb8(0.6 - 0.5 * (-d2 / 8.0).exp());
        Rgb([g, g, g])
    });
    let fixed = correct(&shot, &c, Layer::Light);
    let (ex, ey) = c.sensor_to_output(speck.0, speck.1, 6, aspect);
    let (ex, ey) = (ex * w as f64, ey * h as f64);
    let (mut sx, mut sy, mut s) = (0.0, 0.0, 0.0);
    for y in (ey as i64 - 12).max(0)..(ey as i64 + 12).min(h as i64) {
        for x in (ex as i64 - 12).max(0)..(ex as i64 + 12).min(w as i64) {
            let v = 0.6 - srgb_to_lin(fixed.get_pixel(x as u32, y as u32)[1] as f32 / 255.0) as f64; // green: the test lens has CA
            let v = v.max(0.0);
            sx += v * (x as f64 + 0.5);
            sy += v * (y as f64 + 0.5);
            s += v;
        }
    }
    let (fx, fy) = (sx / s, sy / s);
    let err = (fx - ex).hypot(fy - ey);
    let moved = (px - ex).hypot(py - ey);
    eprintln!("dust speck: moved {moved:.1} px by the correction, predicted within {err:.3} px");
    assert!(moved > 3.0, "the correction moves the speck ({moved})");
    assert!(err < 0.3, "{err}");
    // And back: to_source inverts to_output.
    let (bx, by) = c.to_source(ex / w as f64, ey / h as f64, aspect);
    assert!((bx - ux as f64).abs() < 1e-4 && (by - uy as f64).abs() < 1e-4);
}

/// An independent emulation of the GPU preview (`lens.wgsl` `lensSample`), written from its shader:
/// normalised texture coordinates, CLAMP_TO_EDGE, LINEAR filtering, `mix` over the uniform table,
/// float throughout. The export path must agree with it within one 8-bit level.
fn shader(src: &RgbImage, c: &Correction, x: u32, y: u32) -> [u8; 3] {
    let size = [src.width() as f32, src.height() as f32];
    let s = [x as f32 + 0.5, y as f32 + 0.5]; // the fragment's centre (rows from the top, as develop::gpu's passes index them)
    let ctr = [c.center[0] * size[0], c.center[1] * size[1]];
    let off = [s[0] - ctr[0], s[1] - ctr[1]];
    let far = [ctr[0].max(size[0] - ctr[0]), ctr[1].max(size[1] - ctr[1])];
    let t = ((off[0].hypot(off[1])) / far[0].hypot(far[1])).clamp(0.0, 1.0) * 63.0;
    let i = (t as usize).min(62);
    let (a, b) = (c.lut[i], c.lut[i + 1]);
    let m: [f32; 4] = std::array::from_fn(|k| a[k] * (1.0 - (t - i as f32)) + b[k] * (t - i as f32));
    let tex = |u: f32, v: f32, ch: usize| {
        // texture(src, uv): texel centres at (i + 0.5) / size.
        let (x, y) = (u * size[0] - 0.5, v * size[1] - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let at = |xx: f32, yy: f32| {
            let xx = xx.clamp(0.0, size[0] - 1.0) as u32;
            let yy = yy.clamp(0.0, size[1] - 1.0) as u32;
            src.get_pixel(xx, yy)[ch] as f32 / 255.0
        };
        let (fx, fy) = (x - x0, y - y0);
        let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1.0, y0) * fx;
        let bot = at(x0, y0 + 1.0) * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0) * fx;
        top * (1.0 - fy) + bot * fy
    };
    std::array::from_fn(|ch| {
        let v = tex((ctr[0] + off[0] * m[ch]) / size[0], (ctr[1] + off[1] * m[ch]) / size[1], ch);
        let l = (srgb_to_lin(v) * m[3]).clamp(0.0, 1.0);
        (lin_to_srgb(l) * 255.0).round() as u8
    })
}

#[test]
fn export_and_webgl_maths_agree() {
    let mut lens = test_lens();
    lens.center = [0.52, 0.47];
    let shot = photograph(&lens, 300, 200);
    let c = Correction::new(&lens, 1.5, 1);
    let fixed = correct(&shot, &c, Layer::Light);
    let mut worst = 0i32;
    for y in 0..200 {
        for x in 0..300 {
            let g = shader(&shot, &c, x, y);
            let r = fixed.get_pixel(x, y);
            for ch in 0..3 {
                worst = worst.max((g[ch] as i32 - r[ch] as i32).abs());
            }
        }
    }
    assert!(worst <= 1, "export vs shader: {worst} levels");
    // The table size is what the GPU preview's uniform block declares.
    let wgsl = include_str!("../develop/gpu/shaders/develop_head.wgsl");
    assert!(wgsl.contains(&format!("lens: array<vec4<f32>, {KNOTS}>")), "develop_head.wgsl must declare the {KNOTS}-entry table");
}

#[test]
fn identity_and_off_leave_the_picture_alone() {
    let img = RgbImage::from_fn(40, 30, |x, y| Rgb([x as u8 * 5, y as u8 * 7, 99]));
    let none = Radial { center: [0.5, 0.5], dist: None, vig: None, framed: false };
    let c = Correction::new(&none, 40.0 / 30.0, 1);
    assert_eq!(c.scale, 1.0);
    let out = correct(&img, &c, Layer::Light);
    let worst =
        img.pixels().zip(out.pixels()).map(|(a, b)| (0..3).map(|i| (a[i] as i32 - b[i] as i32).abs()).max().unwrap()).max().unwrap();
    assert!(worst <= 1, "{worst}");
    // A file with no lens data at all: untouched, and Off never even reads the file.
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "x.jpg", b"not a jpeg");
    assert_eq!(apply(&p, LensMode::Auto, img.clone(), false, Layer::Light), img);
    assert_eq!(apply(Path::new("/nonexistent"), LensMode::Off, img.clone(), false, Layer::Light), img);
}

#[test]
fn library_lens_list_counts_shots() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("2026/2026-11-27")).unwrap();
    let day = d.path().join("2026/2026-11-27");
    write(&day, "DSC1.ARW", &sony("FE 85mm F1.4 GM", [true; 3], false));
    write(&day, "DSC1.JPG", &as_jpeg(&sony("FE 85mm F1.4 GM", [true; 3], false)));
    write(&day, "DSC2.ARW", &sony("FE 85mm F1.4 GM", [true; 3], false));
    write(&day, "DSC3.ARW", &sony("----", [true; 3], false));
    let v = library_lenses(d.path());
    assert_eq!(v.len(), 2, "{v:?}");
    assert_eq!(v[0].lens, "FE 85mm F1.4 GM");
    assert_eq!(v[0].photos, 2, "a raw + JPEG pair is one shot");
    assert_eq!(v[0].focal, Some((85.0, 85.0)));
    assert_eq!(v[0].cameras, ["ILCE-7M4"]);
    assert_eq!(v[1].lens, "Unknown lens");
}

#[test]
fn git_blob_ids_match_git() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "f", b"hello\n");
    // `printf 'hello\n' | git hash-object --stdin`
    assert_eq!(lensfun::git_blob_sha1(&p).unwrap(), "ce013625030ba8dba906f756967f9e9ca394464a");
    let tree = serde_json::json!({"tree": [
        {"path": "data/db/mil-sony.xml", "type": "blob", "sha": "abc", "size": 10},
        {"path": "data/db/sub/x.xml", "type": "blob", "sha": "def", "size": 10},
        {"path": "data/db/README", "type": "blob", "sha": "f00", "size": 10},
        {"path": "data/other.xml", "type": "blob", "sha": "bad", "size": 10}
    ]});
    let (files, size) = lensfun::files_from_tree(&tree, "c0ffee");
    assert_eq!(
        files,
        vec![(
            "https://raw.githubusercontent.com/lensfun/lensfun/c0ffee/data/db/mil-sony.xml".to_string(),
            "mil-sony.xml".to_string(),
            Some("git-sha1:abc".to_string())
        )]
    );
    assert_eq!(size, 10);
}

#[test]
fn lightroom_sidecar_gets_lens_profile_settings() {
    use crate::xmp::{Force, Want, merge};
    let edited = |lens| Want { edit: crate::develop::Edit { exposure: 0.5, lens, ..Default::default() }, ..Default::default() };
    let now = "2026-11-27T10:00:00";
    // Auto with an edit: Lightroom's profile (its own choice for the lens) and CA removal on.
    let x = merge(None, "ARW", &edited(LensMode::Auto), Force::default(), now).unwrap().xml.unwrap();
    assert!(x.contains(r#"crs:LensProfileEnable="1""#), "{x}");
    assert!(x.contains(r#"crs:LensProfileSetup="LensDefaults""#));
    assert!(x.contains(r#"crs:AutoLateralCA="1""#));
    assert!(!x.contains("LensProfileName") && !x.contains("LensProfileFilename"), "never a profile name siftshot can't know");
    // Turned off in siftshot: off in Lightroom too, the setup left to Lightroom.
    let off = merge(Some(&x), "ARW", &edited(LensMode::Off), Force { develop: true, ..Default::default() }, now).unwrap().xml.unwrap();
    assert!(off.contains(r#"crs:LensProfileEnable="0""#) && off.contains(r#"crs:AutoLateralCA="0""#), "{off}");
    assert!(!off.contains("LensDefaults"));
    // No edit: nothing written (Lightroom's defaults apply).
    assert!(merge(None, "ARW", &Want::default(), Force::default(), now).unwrap().xml.is_none());
    // Lightroom's own choice wins until the user changes it in siftshot; the rest of the sidecar
    // survives byte for byte.
    let lr = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\"\n    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n    xmlns:photoshop=\"http://ns.adobe.com/photoshop/1.0/\"\n   photoshop:SidecarForExtension=\"ARW\"\n   crs:LensProfileEnable=\"0\"\n   crs:Sharpness=\"40\"/>\n </rdf:RDF>\n</x:xmpmeta>\n";
    let m = merge(Some(lr), "ARW", &edited(LensMode::Auto), Force::default(), now).unwrap();
    let x = m.xml.unwrap();
    assert!(x.contains(r#"crs:LensProfileEnable="0""#), "{x}");
    assert!(x.contains("   crs:Sharpness=\"40\""));
    assert!(m.kept.iter().any(|k| k.starts_with("lens profile")), "{:?}", m.kept);
    let x = merge(Some(lr), "ARW", &edited(LensMode::Auto), Force { develop: true, ..Default::default() }, now).unwrap().xml.unwrap();
    assert!(x.contains(r#"crs:LensProfileEnable="1""#), "{x}");
}

/// The real database, when a copy is at `SIFTSHOT_LENSFUN_DIR` (the component's folder, or a
/// checkout's `data/db`): `SIFTSHOT_LENSFUN_DIR=… cargo test --lib real_lensfun -- --ignored --nocapture`.
#[test]
#[ignore]
fn real_lensfun_database() {
    let Some(dir) = std::env::var_os("SIFTSHOT_LENSFUN_DIR") else { return };
    let t = std::time::Instant::now();
    let db = lensfun::Db::load(Path::new(&dir));
    eprintln!("lensfun: {} lenses, {} cameras, loaded in {:.0} ms", db.lenses.len(), db.cameras.len(), t.elapsed().as_secs_f64() * 1e3);
    assert!(db.lenses.len() > 500);
    let crop = db.camera_crop("SONY", "ILCE-7M4").expect("the A7 IV is known");
    for name in ["FE 85mm F1.4 GM", "FE 24-70mm F2.8 GM", "E 18-135mm F3.5-5.6 OSS"] {
        let l = db.find(Some("Sony"), name, crop);
        eprintln!("{name}: {}", l.map(|l| format!("{} ({} crop)", l.models[0], l.crop)).unwrap_or("not in lensfun".into()));
    }
}

// ---------- the owner's lens profiles (Adobe .lcp) ----------

/// One calibration of a synthetic LCP: focal length, APEX aperture, distance, the main model
/// (fx, k1, k2), CA scales (red, blue) and the vignetting model (α1, α2).
struct Cal {
    focal: f64,
    av: f64,
    dist: f64,
    fx: f64,
    k: [f64; 2],
    ca: [f64; 2],
    vig: [f64; 2],
}

/// A synthetic LCP in the element form lens makers' tools write (Viltrox's files look like this).
fn lcp_xml(lens: &str, make: &str, model: &str, raw: bool, cals: &[Cal]) -> String {
    let mut s = String::from(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:stCamera="http://ns.adobe.com/photoshop/1.0/camera-profile">
<photoshop:CameraProfiles><rdf:Seq>"#,
    );
    for c in cals {
        let sub = |name: &str, scale: f64| {
            format!(
                "<stCamera:{name} rdf:parseType=\"Resource\"><stCamera:ScaleFactor>{scale}</stCamera:ScaleFactor><stCamera:FocalLengthX>{fx}</stCamera:FocalLengthX><stCamera:FocalLengthY>{fx}</stCamera:FocalLengthY><stCamera:RadialDistortParam1>0</stCamera:RadialDistortParam1></stCamera:{name}>",
                fx = c.fx
            )
        };
        s += &format!(
            r#"<rdf:li rdf:parseType="Resource">
<stCamera:ProfileName>{lens}</stCamera:ProfileName><stCamera:Make>{make}</stCamera:Make><stCamera:Model>{model}</stCamera:Model>
<stCamera:Lens>{lens}</stCamera:Lens><stCamera:LensPrettyName>{lens}</stCamera:LensPrettyName>
<stCamera:ImageWidth>6000</stCamera:ImageWidth><stCamera:ImageLength>4000</stCamera:ImageLength>
<stCamera:FocalLength>{f}</stCamera:FocalLength><stCamera:ApertureValue>{av}</stCamera:ApertureValue><stCamera:FocusDistance>{d}</stCamera:FocusDistance>
<stCamera:CameraRawProfile>{raw}</stCamera:CameraRawProfile><stCamera:SensorFormatFactor>1.000000</stCamera:SensorFormatFactor>
<stCamera:PerspectiveModel rdf:parseType="Resource"><stCamera:Version>2</stCamera:Version>
<stCamera:FocalLengthX>{fx}</stCamera:FocalLengthX><stCamera:FocalLengthY>{fx}</stCamera:FocalLengthY>
<stCamera:ImageXCenter>0.5</stCamera:ImageXCenter><stCamera:ImageYCenter>0.5</stCamera:ImageYCenter>
<stCamera:RadialDistortParam1>{k1}</stCamera:RadialDistortParam1><stCamera:RadialDistortParam2>{k2}</stCamera:RadialDistortParam2>
<stCamera:ChromaticGreenModel rdf:parseType="Resource"><stCamera:RadialDistortParam1>{k1}</stCamera:RadialDistortParam1><stCamera:RadialDistortParam2>{k2}</stCamera:RadialDistortParam2></stCamera:ChromaticGreenModel>
{red}{blue}
<stCamera:VignetteModel rdf:parseType="Resource"><stCamera:FocalLengthX>{fx}</stCamera:FocalLengthX><stCamera:FocalLengthY>{fx}</stCamera:FocalLengthY>
<stCamera:VignetteModelParam1>{a1}</stCamera:VignetteModelParam1><stCamera:VignetteModelParam2>{a2}</stCamera:VignetteModelParam2></stCamera:VignetteModel>
</stCamera:PerspectiveModel></rdf:li>"#,
            f = c.focal,
            av = c.av,
            d = c.dist,
            raw = if raw { "True" } else { "False" },
            fx = c.fx,
            k1 = c.k[0],
            k2 = c.k[1],
            red = sub("ChromaticRedGreenModel", c.ca[0]),
            blue = sub("ChromaticBlueGreenModel", c.ca[1]),
            a1 = c.vig[0],
            a2 = c.vig[1],
        );
    }
    s + "</rdf:Seq></photoshop:CameraProfiles></rdf:Description></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>"
}

fn prime(av: f64, vig: [f64; 2]) -> Cal {
    Cal { focal: 85.0, av, dist: 3.0, fx: 2.6, k: [-0.06, 0.01], ca: [1.0004, 0.9997], vig }
}

#[test]
fn lcp_parses_both_xmp_forms() {
    let p = lcp::parse(&lcp_xml("FE 85mm F1.4 GM", "SONY", "ILCE-7M4", true, &[prime(1.0, [-0.8, 0.3]), prime(6.0, [-0.2, 0.0])])).unwrap();
    assert_eq!(p.len(), 1);
    let p = &p[0];
    assert_eq!((p.lens.as_str(), p.make.as_deref(), p.model.as_deref(), p.raw), ("FE 85mm F1.4 GM", Some("SONY"), Some("ILCE-7M4"), true));
    assert!((p.aspect - 1.5).abs() < 1e-9 && p.crop == 1.0);
    assert_eq!(p.entries.len(), 2);
    let e = &p.entries[0];
    // ApertureValue is APEX: 1 → f/1.41, 6 → f/8.
    assert!((e.aperture.unwrap() - 2f64.sqrt()).abs() < 1e-9);
    assert!((p.entries[1].aperture.unwrap() - 8.0).abs() < 1e-9);
    assert_eq!(e.distance, Some(3.0));
    let d = e.dist.unwrap();
    assert_eq!((d.fx, d.cx, d.k), (2.6, 0.5, [-0.06, 0.01, 0.0]));
    // Sub-models inherit the focal length and centre they don't give.
    assert_eq!(e.green.unwrap().fx, 2.6);
    assert_eq!((e.red.unwrap().scale, e.blue.unwrap().scale), (1.0004, 0.9997));
    assert_eq!(e.vignette.unwrap().k, [-0.8, 0.3, 0.0]);

    // Adobe's own files: rdf:Description with attributes, entities in names, a fisheye entry
    // (not supported: noted, the rest used).
    let attr = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
 <rdf:Description rdf:about="" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:stCamera="http://ns.adobe.com/photoshop/1.0/camera-profile">
  <photoshop:CameraProfiles><rdf:Seq>
   <rdf:li><rdf:Description stCamera:Make="Canon" stCamera:Model="Canon EOS R5" stCamera:Lens="RF24-70mm F2.8 L IS USM"
      stCamera:LensPrettyName="Canon RF 24-70mm f/2.8 L &amp; co" stCamera:CameraRawProfile="True" stCamera:FocalLength="24" stCamera:ApertureValue="2.970854" stCamera:SensorFormatFactor="1">
    <stCamera:PerspectiveModel><rdf:Description stCamera:Version="2" stCamera:FocalLengthX="0.68" stCamera:FocalLengthY="0.68"
       stCamera:RadialDistortParam1="-0.1" stCamera:RadialDistortParam2="0.02" stCamera:TangentialDistortParam1="0.001">
      <stCamera:VignetteModel stCamera:VignetteModelParam1="-0.5" stCamera:VignetteModelParam2="0.1"/>
    </rdf:Description></stCamera:PerspectiveModel>
   </rdf:Description></rdf:li>
   <rdf:li><rdf:Description stCamera:Make="Canon" stCamera:Model="Canon EOS R5" stCamera:Lens="RF24-70mm F2.8 L IS USM" stCamera:CameraRawProfile="True" stCamera:FocalLength="70">
    <stCamera:FisheyeModel stCamera:FisheyeModelParam1="0.1"/>
   </rdf:Description></rdf:li>
  </rdf:Seq></photoshop:CameraProfiles></rdf:Description></rdf:RDF></x:xmpmeta>"#;
    let p = lcp::parse(attr).unwrap();
    assert_eq!(p.len(), 1, "{p:?}");
    let p = &p[0];
    assert_eq!(p.name, "Canon RF 24-70mm f/2.8 L & co");
    assert_eq!(p.entries.len(), 1);
    let e = &p.entries[0];
    assert_eq!(e.dist.unwrap().k, [-0.1, 0.02, 0.0]);
    let v = e.vignette.unwrap();
    assert_eq!((v.k, v.fx), ([-0.5, 0.1, 0.0], 0.68), "the vignette model inherits the focal length");
    assert!(e.red.is_none());
    assert_eq!(p.skipped, ["tangential distortion", "fisheye model"]);

    // Not a lens profile at all.
    assert!(lcp::parse("<x/>").is_err());
    assert!(lcp::parse("not xml <<<").is_err());
    let fisheye_only = attr
        .replace("<stCamera:PerspectiveModel>", "<stCamera:FisheyeModel>")
        .replace("</stCamera:PerspectiveModel>", "</stCamera:FisheyeModel>");
    assert!(lcp::parse(&fisheye_only).is_err());
}

/// The conversion into Siftshot's radial model puts a point where Adobe's formula, applied in
/// pixels on a 6000 × 4000 frame, says the recorded point is; red and blue and the vignetting gain too.
#[test]
fn lcp_model_matches_adobes_formula() {
    let cal = Cal { focal: 85.0, av: 6.0, dist: 3.0, fx: 0.8, k: [-0.055, 0.0074], ca: [1.0003, 0.9998], vig: [-1.1, 1.3] };
    let p = lcp::parse(&lcp_xml("Test 85", "SONY", "ILCE-7M4", false, &[cal])).unwrap().remove(0);
    let (r, parts) = p.radial(85.0, Some(8.0), None, Some(1.0), Parts::ALL).unwrap();
    assert_eq!(parts, Parts::ALL);
    let (w, h) = (6000.0f64, 4000.0f64);
    let (u0, v0, fpx) = (0.5 * w, 0.5 * h, 0.8 * w);
    let half_diag = (w / 2.0).hypot(h / 2.0);
    let poly = |r2: f64, k: [f64; 2]| 1.0 + k[0] * r2 + k[1] * r2 * r2;
    for (u, v) in [(4500.0, 1000.0), (5900.0, 3900.0), (3100.0, 2500.0), (100.0, 2000.0)] {
        // Adobe, in pixels: green's recorded point, then red's from green's.
        let (x, y) = ((u - u0) / fpx, (v - v0) / fpx);
        let g = poly(x * x + y * y, [-0.055, 0.0074]);
        let (xg, yg) = (x * g, y * g);
        let red = 1.0003; // its RadialDistortParams are 0: only the scale
        let (ug, vg) = (u0 + xg * fpx, v0 + yg * fpx);
        let (ur, vr) = (u0 + xg * red * fpx, v0 + yg * red * fpx);
        // Siftshot's model.
        let rr = (u - u0).hypot(v - v0) / half_diag;
        let m = r.dist.as_ref().unwrap().at(rr);
        let (sg, tg) = (u0 + (u - u0) * m[1], v0 + (v - v0) * m[1]);
        let (sr, tr) = (u0 + (u - u0) * m[0], v0 + (v - v0) * m[0]);
        assert!((sg - ug).abs() < 0.02 && (tg - vg).abs() < 0.02, "green at ({u}, {v}): {sg},{tg} vs {ug},{vg}");
        assert!((sr - ur).abs() < 0.02 && (tr - vr).abs() < 0.02, "red at ({u}, {v}): {sr},{tr} vs {ur},{vr}");
        // Vignetting: the recorded light is the true light × (1 + α1 r² + α2 r⁴) at the recorded point.
        let (xs, ys) = ((ug - u0) / fpx, (vg - v0) / fpx);
        let gain = 1.0 / poly(xs * xs + ys * ys, [-1.1, 1.3]);
        let rs = (ug - u0).hypot(vg - v0) / half_diag;
        assert!((r.vig.as_ref().unwrap().at(rs)[0] - gain).abs() < 1e-3, "gain at ({u}, {v})");
    }
    // Barrel (k1 < 0): the corner is read from nearer the centre, as Sony's and lensfun's data.
    assert!(r.dist.as_ref().unwrap().at(1.0)[1] < 0.99);
    // Only what's asked for.
    let (r, parts) = p.radial(85.0, Some(8.0), None, Some(1.0), Parts { distortion: true, ..Parts::NONE }).unwrap();
    assert_eq!(parts, Parts { distortion: true, ..Parts::NONE });
    let m = r.dist.unwrap().at(0.9);
    assert!(r.vig.is_none() && m[0] == m[1] && m[1] == m[2]);
    // A photo of a smaller sensor (APS-C crop mode) sees the middle of the calibration frame.
    let ff = p.radial(85.0, None, None, Some(1.0), Parts::ALL).unwrap().0.dist.unwrap().at(1.0)[1];
    let apsc = p.radial(85.0, None, None, Some(1.5), Parts::ALL).unwrap().0.dist.unwrap().at(1.0)[1];
    let mid = p.radial(85.0, None, None, Some(1.0), Parts::ALL).unwrap().0.dist.unwrap().at(1.0 / 1.5)[1];
    assert!((apsc - mid).abs() < 1e-4 && apsc > ff);
}

#[test]
fn lcp_interpolates_focal_length_aperture_and_distance() {
    // A zoom calibrated at 24 and 70 mm (two focus distances at 24), vignetting at f/2.8 and f/8.
    let cal = |focal, av, dist, k1, a1| Cal { focal, av, dist, fx: 0.8, k: [k1, 0.0], ca: [1.0, 1.0], vig: [a1, 0.0] };
    let p = lcp::parse(&lcp_xml(
        "Zoom 24-70",
        "SONY",
        "ILCE-7M4",
        true,
        &[cal(24.0, 3.0, 1000.0, -0.10, -0.6), cal(24.0, 6.0, 0.5, -0.20, -0.2), cal(70.0, 3.0, 1000.0, 0.04, -0.4)],
    ))
    .unwrap()
    .remove(0);
    let m = |focal: f64, dist: Option<f64>| {
        p.radial(focal, None, dist, Some(1.0), Parts { distortion: true, ..Parts::NONE }).unwrap().0.dist.unwrap().at(1.0)[1]
    };
    let alone = |k1: f64| {
        let one = lcp::parse(&lcp_xml("x", "SONY", "ILCE-7M4", true, &[cal(50.0, 3.0, 1000.0, k1, 0.0)])).unwrap().remove(0);
        one.radial(50.0, None, None, Some(1.0), Parts { distortion: true, ..Parts::NONE }).unwrap().0.dist.unwrap().at(1.0)[1]
    };
    // Far focus at 24 mm: the far calibration; close: the close one; outside the range: the end.
    assert!((m(24.0, None) - alone(-0.10)).abs() < 1e-9);
    assert!((m(24.0, Some(0.6)) - alone(-0.20)).abs() < 1e-9);
    assert!((m(16.0, None) - alone(-0.10)).abs() < 1e-9 && (m(200.0, None) - alone(0.04)).abs() < 1e-9);
    // 47 mm: halfway between 24 and 70 (the models blend linearly).
    assert!((m(47.0, None) - (alone(-0.10) + alone(0.04)) / 2.0).abs() < 1e-9);
    // Vignetting: an exact calibration wins; nearer apertures weigh more.
    let g = |focal: f64, ap: f64| {
        p.radial(focal, Some(ap), None, Some(1.0), Parts { vignetting: true, ..Parts::NONE }).unwrap().0.vig.unwrap().at(1.0)[0]
    };
    let g28 = g(24.0, 2.0f64.powf(1.5));
    let g8 = g(24.0, 8.0);
    assert!(g28 > g8 && g8 > 1.0, "{g28} {g8}");
    let g4 = g(24.0, 4.0);
    assert!(g4 < g28 && g4 > g8, "{g4}");
}

/// Decides with the owner's profiles: they come first, still never on top of the camera's own
/// correction, raw profiles only for raw develops, and only for the lens (and a compatible camera).
#[test]
fn lcp_profile_comes_first_and_respects_the_camera() {
    let d = tempfile::tempdir().unwrap();
    let jpeg_prof = lcp::parse(&lcp_xml("FE 85mm F1.4 GM", "SONY", "ILCE-7RM5", false, &[prime(1.0, [-0.8, 0.3])])).unwrap();
    let raw_prof = lcp::parse(&lcp_xml("FE 85mm F1.4 GM", "SONY", "ILCE-7M4", true, &[prime(1.0, [-0.8, 0.3])])).unwrap();
    let both: Vec<lcp::Profile> = jpeg_prof.iter().chain(&raw_prof).cloned().collect();

    // Distortion off in camera, shading and CA on (the owner's A7 V): only distortion, from the
    // JPEG profile (made on another full-frame body), before the file's Sony data and lensfun.
    let p = write(d.path(), "A.ARW", &sony("FE 85mm F1.4 GM", [true, true, false], true));
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &both, Some(&db()), 2048);
    assert_eq!(rep.source, Source::Profile, "{rep:?}");
    assert_eq!(rep.corrects, ["distortion"]);
    assert_eq!(rep.note, "Corrected with your profile FE 85mm F1.4 GM (JPEG profile): distortion");
    let r = r.unwrap();
    assert!(r.vig.is_none());
    let expect = jpeg_prof[0].radial(85.0, Some(1.4), Some(3.5), Some(1.0), Parts { distortion: true, ..Parts::NONE }).unwrap().0;
    assert_eq!(r.dist, expect.dist, "the profile's curve, not Sony's");

    // Everything off in camera: all three from the profile.
    let p = write(d.path(), "B.ARW", &sony("FE 85mm F1.4 GM", [false, false, false], true));
    let (rep, _) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &both, Some(&db()), 2048);
    assert_eq!(
        (rep.source, rep.corrects.clone()),
        (Source::Profile, vec!["distortion".into(), "vignetting".into(), "chromatic aberration".into()])
    );
    assert_eq!(rep.profile.as_deref(), Some("FE 85mm F1.4 GM (JPEG profile)"));

    // Everything on in camera: nothing, profile or not.
    let p = write(d.path(), "C.ARW", &sony("FE 85mm F1.4 GM", [true, true, true], true));
    let (rep, r) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &both, Some(&db()), 2048);
    assert!(r.is_none() && rep.note.contains("Already corrected in camera"), "{rep:?}");

    // Only a raw profile: not for what the camera rendered (the file's own data, as before).
    let p = write(d.path(), "D.ARW", &sony("FE 85mm F1.4 GM", [true, true, false], true));
    let (rep, _) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &raw_prof, Some(&db()), 2048);
    assert_eq!(rep.source, Source::File, "{rep:?}");

    // Another lens, or a profile made for a different sensor format: not used.
    let other = lcp::parse(&lcp_xml("FE 50mm F1.2 GM", "SONY", "ILCE-7M4", false, &[prime(1.0, [0.0, 0.0])])).unwrap();
    let (rep, _) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &other, Some(&db()), 2048);
    assert_eq!(rep.source, Source::File);
    let mut apsc = jpeg_prof.clone();
    apsc[0].crop = 1.5;
    let (rep, _) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &apsc, Some(&db()), 2048);
    assert_eq!(rep.source, Source::Profile, "a photo that doesn't say its crop takes the lens's profile");
    let f = exif::FileLens { focal_35: Some(85.0), ..exif::read_with_corrections(&p).unwrap() };
    let (rep, _) = decide(&p, &f, &apsc, Some(&db()), 2048);
    assert_eq!(rep.source, Source::File, "full frame photo, APS-C profile from another body: {rep:?}");
    // The same body wins over another body's profile.
    let mut own = jpeg_prof.clone();
    own[0].model = Some("ILCE-7M4".into());
    own[0].name = "own body".into();
    let mixed: Vec<lcp::Profile> = jpeg_prof.iter().chain(&own).cloned().collect();
    assert_eq!(lcp::find(&mixed, &exif::read_with_corrections(&p).unwrap(), false).unwrap().name, "own body");

    // A DNG developed from raw: the raw profile, before the DNG's own opcodes.
    let raw = vec![(0x00FE, V::Long(vec![0])), (0x0106, V::Short(vec![32803])), (0xC74E, V::Undef(dng_ops()))];
    let t = tiff(vec![
        (0x010F, V::Ascii("SONY")),
        (0x0110, V::Ascii("ILCE-7M4")),
        (0x8769, V::Ifd(vec![(0x920A, V::Rational(vec![(85, 1)])), (0xA434, V::Ascii("FE 85mm F1.4 GM"))])),
        (0x014A, V::Ifd(raw)),
    ]);
    let p = write(d.path(), "G.DNG", &t);
    let (rep, _) = decide(&p, &exif::read_with_corrections(&p).unwrap(), &both, Some(&db()), 2048);
    assert_eq!(rep.source, Source::Profile, "{rep:?}");
    assert_eq!(rep.profile.as_deref(), Some("FE 85mm F1.4 GM (raw profile)"));
    assert_eq!(rep.corrects, ["distortion", "vignetting", "chromatic aberration"]);
}

/// The real Viltrox profiles against the camera's own data, when given:
/// `SIFTSHOT_LCP_DIR=<folder of .lcp> SIFTSHOT_LCP_PHOTO=<ARW> cargo test --lib real_lcp -- --ignored --nocapture`.
/// Reads both, writes nothing.
#[test]
#[ignore]
fn real_lcp_against_sony_data() {
    let (Some(dir), Some(photo)) = (std::env::var_os("SIFTSHOT_LCP_DIR"), std::env::var_os("SIFTSHOT_LCP_PHOTO")) else { return };
    let profiles: Vec<lcp::Profile> = lcp::load_dir(Path::new(&dir)).into_iter().flat_map(|s| s.profiles).collect();
    assert!(!profiles.is_empty());
    let f = exif::read_with_corrections(Path::new(&photo)).unwrap();
    let sony = f.sony.as_ref().expect("Sony correction data").radial(Parts::ALL);
    let sd = sony.dist.unwrap();
    for raw in [true, false] {
        let p = lcp::find(&profiles, &f, raw).expect("a matching profile");
        let (r, _) = p.radial(f.focal.unwrap(), f.aperture, f.focus_distance, lcp::photo_crop(&f), Parts::ALL).unwrap();
        let d = r.dist.unwrap();
        eprintln!("{} ({}):", p.name, if raw { "raw" } else { "JPEG" });
        for rr in [0.25, 0.5, 0.75, 0.9, 1.0] {
            let (a, b) = (d.at(rr), sd.at(rr));
            eprintln!(
                "  R {rr:.2}: LCP m_g {:.5} ({:+.2} %), Sony m_g {:.5} ({:+.2} %); LCP red/green {:+.4} %, blue/green {:+.4} %; vignetting gain {:.3}",
                a[1],
                (a[1] - 1.0) * 100.0,
                b[1],
                (b[1] - 1.0) * 100.0,
                (a[0] / a[1] - 1.0) * 100.0,
                (a[2] / a[1] - 1.0) * 100.0,
                r.vig.as_ref().map(|v| v.at(rr)[0]).unwrap_or(1.0)
            );
        }
    }
}
/// ADR 0023: an ARW developed from its sensor data by siftshot takes every correction Sony's
/// parameters hold, while the camera's own picture of it takes only what Lens Comp. had off.
#[test]
fn a_raw_develop_of_an_arw_takes_every_sony_correction() {
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "DSC00002.ARW", &sony("FE 85mm F1.4 GM", [false, true, false], true));
    let camera = decide(&p, &exif::read_with_corrections(&p).unwrap(), &[], None, 2048).0;
    assert_eq!(camera.corrects, ["distortion", "vignetting"], "Lens Comp. had CA on: the camera's picture has it");
    let mut f = exif::read_with_corrections(&p).unwrap();
    f.developed = true;
    let (rep, r) = decide(&p, &f, &[], None, 2048);
    assert_eq!(rep.source, Source::File);
    assert_eq!(rep.corrects, ["distortion", "vignetting", "chromatic aberration"]);
    let r = r.unwrap();
    assert!(r.dist.is_some() && r.vig.is_some());
}

/// A Fujifilm RAF (its header, then the camera's JPEG with the EXIF): Siftshot's TIFF reader can't open it,
/// craft-metadata reads it, for the shot's metadata and for the lens's identity.
#[test]
fn a_raf_is_read_through_craft_metadata() {
    let exif = vec![
        (0x9003, V::Ascii("2024:06:26 07:27:39")),
        (0x829D, V::Rational(vec![(50, 10)])),
        (0x920A, V::Rational(vec![(35, 1)])),
        (0xA434, V::Ascii("XF35mmF1.4 R")),
    ];
    let jpeg = as_jpeg(&tiff(vec![
        (0x010F, V::Ascii("FUJIFILM")),
        (0x0110, V::Ascii("X-T50")),
        (0x0112, V::Short(vec![6])),
        (0x8769, V::Ifd(exif)),
    ]));
    let mut raf = b"FUJIFILMCCD-RAW 0201FF383501X-T50".to_vec();
    raf.resize(84, 0);
    let at = 160u32;
    raf.extend(at.to_be_bytes());
    raf.extend((jpeg.len() as u32).to_be_bytes());
    raf.resize(at as usize, 0);
    raf.extend(&jpeg);
    let d = tempfile::tempdir().unwrap();
    let p = write(d.path(), "DSCF0001.RAF", &raf);
    let m = crate::media::read_meta(&p).expect("the RAF's metadata");
    assert_eq!(m.taken.map(|t| t.to_string()).as_deref(), Some("2024-06-26 07:27:39"));
    assert_eq!((m.make.as_deref(), m.model.as_deref(), m.orientation), (Some("FUJIFILM"), Some("X-T50"), 6));
    assert_eq!((m.aperture, m.focal), (Some(5.0), Some(35.0)));
    let f = exif::read(&p).expect("the lens's identity");
    assert_eq!((f.lens_model.as_deref(), f.orientation), (Some("XF35mmF1.4 R"), 6));
}
