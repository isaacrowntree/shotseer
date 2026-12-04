//! Raw develop tests on synthetic Sony ARWs (the real-file measurements are in examples/rawdev.rs).

use super::*;
use crate::develop::{Base, Decoded, Edit, decode_base, render_decoded};

/// Little TIFF writer: IFDs whose values that don't fit in 4 bytes go to a data area after them.
struct Tiff {
    b: Vec<u8>,
}

/// (tag, type, values) with type 1 BYTE, 2 ASCII, 3 SHORT, 4 LONG.
type Field = (u16, u16, Vec<u32>);

impl Tiff {
    fn new() -> Tiff {
        let mut b = b"II*\0".to_vec();
        b.extend(8u32.to_le_bytes());
        Tiff { b }
    }
    /// Write an IFD at the end; `fix` patches LONG values that are offsets known only later.
    fn ifd(&mut self, mut fields: Vec<Field>) -> usize {
        fields.sort_by_key(|f| f.0);
        let at = self.b.len();
        let data_at = at + 2 + fields.len() * 12 + 4;
        let mut data: Vec<u8> = vec![];
        let mut head: Vec<u8> = (fields.len() as u16).to_le_bytes().to_vec();
        for (tag, ty, vals) in &fields {
            let size = match ty {
                1 | 2 => 1,
                3 => 2,
                _ => 4,
            };
            let mut bytes = vec![];
            for v in vals {
                bytes.extend(&v.to_le_bytes()[..size]);
            }
            head.extend(tag.to_le_bytes());
            head.extend(ty.to_le_bytes());
            head.extend((vals.len() as u32).to_le_bytes());
            if bytes.len() <= 4 {
                bytes.resize(4, 0);
                head.extend(&bytes);
            } else {
                head.extend(((data_at + data.len()) as u32).to_le_bytes());
                data.extend(&bytes);
                if data.len() % 2 == 1 {
                    data.push(0);
                }
            }
        }
        head.extend(0u32.to_le_bytes());
        self.b.extend(head);
        self.b.extend(data);
        at
    }
    fn blob(&mut self, d: &[u8]) -> usize {
        let at = self.b.len();
        self.b.extend(d);
        if self.b.len() % 2 == 1 {
            self.b.push(0);
        }
        at
    }
}

const CROP: (usize, usize, usize, usize) = (8, 6, 240, 160); // origin x, y, size w, h
const RAW: (usize, usize) = (256, 176);

/// The scene in the crop's coordinates: exposure rising left to right over six stops, a warm tint,
/// and three bright dots (feature points) at known places.
fn scene(x: f32, y: f32) -> [f32; 3] {
    let dots = [(60.0, 40.0), (180.0, 50.0), (120.0, 120.0)];
    let base = 0.01 * 2f32.powf(x / CROP.2 as f32 * 6.0) * (1.0 + 0.3 * (y / CROP.3 as f32));
    let mut v = [base * 1.2, base, base * 0.8];
    for (dx, dy) in dots {
        if (x - dx).abs() < 2.5 && (y - dy).abs() < 2.5 {
            v = [0.9, 0.9, 0.9];
        }
    }
    v
}

/// A synthetic ARW: an uncompressed RGGB mosaic of [`scene`] inside the default crop (the border
/// outside it bright, so a wrong crop shows), black 512, white 16383, as-shot WB (2, 1, 1.5), and
/// the camera's picture of the crop (sRGB of the scene) as its embedded JPEG.
fn arw(dir: &std::path::Path, name: &str, orientation: u16) -> std::path::PathBuf {
    arw_at(dir, name, orientation, (CROP.0, CROP.1))
}

/// [`sensor`] with the default crop's origin at `origin` (an odd one shifts the CFA's phase in the crop).
fn arw_at(dir: &std::path::Path, name: &str, orientation: u16, origin: (usize, usize)) -> std::path::PathBuf {
    arw_coded(dir, name, orientation, origin, false)
}

/// Sony's compressed ARW2 tone curve thresholds (0x7010) as written by its bodies.
const ARW2_CURVE: [u32; 4] = [8000, 10400, 12900, 14100];

/// The 14-bit value of each 11-bit ARW2 code under [`ARW2_CURVE`] (slope 1, 2, 4, 8, 16 between
/// the thresholds, as Sony's curve and craft-raw read it).
fn arw2_values() -> Vec<u16> {
    let bp: Vec<usize> = std::iter::once(0).chain(ARW2_CURVE.iter().map(|&v| (v >> 2) as usize)).chain([4095]).collect();
    let mut lut = vec![0u32; 4096];
    let mut seg = 0;
    for i in 1..4096 {
        while seg < 4 && i > bp[seg + 1] {
            seg += 1;
        }
        lut[i] = lut[i - 1] + (1 << seg);
    }
    (0..2048).map(|c| lut[2 * c].min(16383) as u16).collect()
}

/// Rows of 14-bit samples as ARW2: per row, pairs of 16-byte blocks for 32 columns (the even
/// columns, then the odd ones), each an 11-bit max and min, their places and 14 seven-bit deltas
/// shifted by the block's range (lossy above 127 codes of range, as the camera's is).
fn arw2_encode(samples: &[u16], w: usize) -> Vec<u8> {
    let values = arw2_values();
    let code = |v: u16| values.partition_point(|&x| x < v).min(2047) as u16;
    let mut out = vec![];
    for row in samples.chunks(w) {
        for x0 in (0..w).step_by(32) {
            for half in 0..2 {
                let px: Vec<u16> = (0..16).map(|i| code(row[x0 + half + 2 * i])).collect();
                let imax = (0..16).max_by_key(|&i| px[i]).unwrap();
                let imin = (0..16).filter(|&i| i != imax).min_by_key(|&i| px[i]).unwrap();
                let (max, min) = (px[imax], px[imin]);
                let mut sh = 0;
                while sh < 4 && ((max - min) >> sh) > 127 {
                    sh += 1;
                }
                let mut b: u128 = max as u128 | (min as u128) << 11 | (imax as u128) << 22 | (imin as u128) << 26;
                let mut bit = 30;
                for (i, &v) in px.iter().enumerate() {
                    if i != imax && i != imin {
                        b |= ((((v - min) >> sh).min(127)) as u128) << bit;
                        bit += 7;
                    }
                }
                out.extend(b.to_le_bytes());
            }
        }
    }
    out
}

/// [`arw_at`], its mosaic stored uncompressed or (`arw2`) as Sony's compressed ARW2.
fn arw_coded(dir: &std::path::Path, name: &str, orientation: u16, origin: (usize, usize), arw2: bool) -> std::path::PathBuf {
    let (ox, oy) = origin;
    let (cw, ch) = (CROP.2, CROP.3);
    let wb = [2.0f32, 1.0, 1.5];
    let mut mosaic = vec![0u8; RAW.0 * RAW.1 * 2];
    for y in 0..RAW.1 {
        for x in 0..RAW.0 {
            let c = [[0, 1], [1, 2]][y & 1][x & 1];
            let inside = x >= ox && x < ox + cw && y >= oy && y < oy + ch;
            let lin = if inside { scene((x - ox) as f32 + 0.5, (y - oy) as f32 + 0.5)[c] } else { 0.95 };
            let v = (512.0 + lin / wb[c] * (16383.0 - 512.0)).round() as u16;
            mosaic[(y * RAW.0 + x) * 2..][..2].copy_from_slice(&v.to_le_bytes());
        }
    }
    let srgb = |v: f32| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let pic = image::RgbImage::from_fn(cw as u32, ch as u32, |x, y| {
        image::Rgb(scene(x as f32 + 0.5, y as f32 + 0.5).map(|v| (srgb((v * 1.5).min(1.0)) * 255.0).round() as u8))
    });
    let jpeg = crate::preview::encode_jpeg(&pic, 97).unwrap();
    let mosaic = if arw2 {
        let samples: Vec<u16> = mosaic.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        arw2_encode(&samples, RAW.0)
    } else {
        mosaic
    };
    let (compression, bps) = if arw2 { (32767, 8) } else { (1, 16) };
    let mut t = Tiff::new();
    let mosaic_at = t.blob(&mosaic);
    let jpeg_at = t.blob(&jpeg);
    let mut fields = vec![
        (0x0100, 4, vec![RAW.0 as u32]),
        (0x0101, 4, vec![RAW.1 as u32]),
        (0x0102, 3, vec![bps]),
        (0x0103, 3, vec![compression]),
        (0x0106, 3, vec![32803]),
        (0x0111, 4, vec![mosaic_at as u32]),
        (0x0115, 3, vec![1]),
        (0x0117, 4, vec![mosaic.len() as u32]),
        (0x828D, 3, vec![2, 2]),
        (0x828E, 1, vec![0, 1, 1, 2]),
        (0x7310, 3, vec![512; 4]),
        (0x7313, 3, vec![2048, 1024, 1024, 1536]),
        (0xC61D, 3, vec![16383]),
        (0xC61F, 3, vec![ox as u32, oy as u32]),
        (0xC620, 3, vec![cw as u32, ch as u32]),
    ];
    if arw2 {
        fields.push((0x7010, 3, ARW2_CURVE.to_vec()));
    }
    let sub = t.ifd(fields);
    let ascii = |s: &str| s.bytes().chain([0]).map(u32::from).collect::<Vec<_>>();
    let ifd0 = t.ifd(vec![
        (0x010F, 2, ascii("SONY")),
        (0x0110, 2, ascii("ILCE-7M5")),
        (0x0112, 3, vec![orientation as u32]),
        (0x014A, 4, vec![sub as u32]),
        (0x0201, 4, vec![jpeg_at as u32]),
        (0x0202, 4, vec![jpeg.len() as u32]),
    ]);
    t.b[4..8].copy_from_slice(&(ifd0 as u32).to_le_bytes());
    let p = dir.join(name);
    std::fs::write(&p, &t.b).unwrap();
    p
}

/// The brightest blob's centroid (the dots are white, the scene isn't).
fn dot_near(img: &image::RgbImage, x0: f32, y0: f32) -> (f32, f32) {
    let (mut sx, mut sy, mut n) = (0f32, 0f32, 0f32);
    for y in (y0 as i32 - 8).max(0)..(y0 as i32 + 9).min(img.height() as i32) {
        for x in (x0 as i32 - 8).max(0)..(x0 as i32 + 9).min(img.width() as i32) {
            let p = img.get_pixel(x as u32, y as u32);
            let l = p[0] as f32 + p[1] as f32 + p[2] as f32;
            if l > 600.0 {
                let w = l - 600.0;
                sx += w * (x as f32 + 0.5);
                sy += w * (y as f32 + 0.5);
                n += w;
            }
        }
    }
    assert!(n > 0.0, "no dot near ({x0}, {y0})");
    (sx / n, sy / n)
}

/// The in-house decoder reads the synthetic ARW: the crop, levels, white balance and CFA.
#[test]
fn an_uncompressed_arw_is_read() {
    let d = tempfile::tempdir().unwrap();
    let p = arw(d.path(), "DSC00001.ARW", 1);
    assert!(sensor::readable(&p));
    let m = sensor::read(&p).unwrap();
    assert_eq!((m.ox, m.oy, m.w, m.h), CROP);
    assert_eq!((m.black, m.white, m.cfa), ([[512.0; 2]; 2], 16383.0, [[0, 1], [1, 2]]));
    assert_eq!(m.wb, [2.0, 1.0, 1.5]);
}

/// ADR 0023's geometry promise: a raw develop is the camera's frame, so a point given as fractions
/// of the edited output (crop and straighten included) lands on the same feature whether the render
/// starts from the raw or from the camera's picture, upright or turned by its EXIF orientation, at
/// full size and through the half-size (superpixel) develop, whatever the CFA's phase in the crop.
/// And its colours match the camera's picture.
#[test]
fn a_raw_develop_lands_on_the_camera_pictures_features() {
    let d = tempfile::tempdir().unwrap();
    let edit = Edit { angle: 3.0, crop: Some([0.1, 0.12, 0.8, 0.76]), ..Edit::default() };
    let half = (CROP.2.max(CROP.3) / 2) as u32;
    // (orientation, crop origin, size asked for, how close: px of that render)
    let cases = [
        (1u16, (CROP.0, CROP.1), crate::develop::FULL, 0.35),
        (6, (CROP.0, CROP.1), crate::develop::FULL, 0.35),
        (1, (CROP.0, CROP.1), half, 0.5),
        (6, (CROP.0, CROP.1), half, 0.5),
        (1, (CROP.0 + 1, CROP.1 + 1), half, 0.5),
        (8, (CROP.0 + 1, CROP.1), half, 0.5),
    ];
    for (k, &(orientation, origin, max, tol)) in cases.iter().enumerate() {
        let p = arw_at(d.path(), &format!("DSC0010{k}.ARW"), orientation, origin);
        let dev = develop_with(&p, max, Some(Route::CraftRaw)).expect("developed");
        assert!(dev.model.fit_de < 3.0, "camera match ΔE {}", dev.model.fit_de);
        let (dw, dh) = dev.image.dimensions();
        if max == half {
            assert_eq!((dw, dh), (CROP.2 as u32 / 2, CROP.3 as u32 / 2), "half size is the frame at half scale");
        }
        let raw = render_decoded(&p, Decoded { image: dev.image, orientation, developed: true, gain: None }, &edit);
        let cam = render_decoded(&p, decode_base(&p, max, Base::Camera).unwrap(), &edit);
        let case = format!("orientation {orientation}, origin {origin:?}, {dw}x{dh}");
        assert_eq!(raw.dimensions(), cam.dimensions(), "{case}");
        // Each dot, found in the camera's render, is at the same place in the raw's.
        let g = edit.geometry_of();
        let turned = orientation >= 5;
        let aspect = if turned { CROP.3 as f32 / CROP.2 as f32 } else { CROP.2 as f32 / CROP.3 as f32 };
        for (sx, sy) in [(60.0, 40.0), (180.0, 50.0), (120.0, 120.0)] {
            // The dot in the upright photo (fractions), then in the cropped output (pixels).
            let (u, v) = (sx / CROP.2 as f32, sy / CROP.3 as f32);
            let (u, v) = match orientation {
                6 => (1.0 - v, u),
                8 => (v, 1.0 - u),
                _ => (u, v),
            };
            let (ox, oy) = g.from_source(aspect, u, v);
            let (w, h) = (cam.width() as f32, cam.height() as f32);
            let (cx, cy) = dot_near(&cam, ox * w, oy * h);
            let (rx, ry) = dot_near(&raw, cx, cy);
            assert!(
                (cx - ox * w).abs() < 1.5 && (cy - oy * h).abs() < 1.5,
                "{case}: camera dot ({cx}, {cy}) vs predicted ({}, {})",
                ox * w,
                oy * h
            );
            assert!((rx - cx).abs() < tol && (ry - cy).abs() < tol, "{case}: raw dot ({rx}, {ry}) vs camera ({cx}, {cy})");
        }
        // Colour: the middle of the frame, away from the dots.
        let (a, b) = (cam.get_pixel(cam.width() / 2, cam.height() / 3).0, raw.get_pixel(cam.width() / 2, cam.height() / 3).0);
        let f = |p: [u8; 3]| p.map(|v| v as f32 / 255.0);
        let de = fit::delta_e76(fit::lab(f(a)), fit::lab(f(b)));
        assert!(de < 3.0, "{case}: {a:?} vs {b:?} (ΔE {de})");
    }
}

/// A web-sized render takes the half-size develop; a larger one, or a crop whose frame then needs
/// more than half the sensor, the full one (`render_sized` asks for what the cropped frame needs).
#[test]
fn half_size_serves_what_fits_it() {
    use crate::develop::{decode_size, export::Size};
    let long = 7008; // an A7 V: half size 3504 px
    let at = |px: u32, crop: Option<[f32; 4]>| decode_size(&Edit { crop, ..Edit::default() }, &Size::LongEdge { px });
    for (px, crop, half) in [
        (3504, None, true),
        (2560, None, true),
        (1024, Some([0.2, 0.2, 0.5, 0.5]), true),
        (3505, None, false),
        (3504, Some([0.0, 0.0, 0.9, 1.0]), false),
        (2048, Some([0.2, 0.2, 0.5, 0.5]), false),
    ] {
        assert_eq!(half_serves(at(px, crop), long), half, "{px} px, crop {crop:?}");
    }
    assert!(!half_serves(decode_size(&Edit::default(), &Size::Full), long));
}

/// Without sensor data it reads (a JPEG, a raw it can't decode), nothing is developed and the
/// render starts from the camera's picture.
#[test]
fn what_cannot_be_developed_falls_back() {
    let d = tempfile::tempdir().unwrap();
    let jpg = d.path().join("a.jpg");
    std::fs::write(&jpg, crate::preview::encode_jpeg(&image::RgbImage::new(64, 48), 90).unwrap()).unwrap();
    assert!(!can_develop(&jpg));
    let fake = d.path().join("DSC00009.ARW");
    std::fs::write(&fake, crate::testkit::raw_bytes("2026:11:29 22:00:00", None, b"not sensor data")).unwrap();
    assert!(develop_with(&fake, 1024, Some(Route::CraftRaw)).is_none());
    assert!(!decode_base(&jpg, 1024, Base::Best).unwrap().developed);
}

/// The staged [`fit::Model::apply_many`] gives [`fit::Model::apply`]'s results to the bit, over the
/// curve's whole domain (black, negative, past its top) and the cube.
#[test]
fn applying_many_pixels_is_applying_each() {
    let d = tempfile::tempdir().unwrap();
    let p = arw(d.path(), "DSC00011.ARW", 1);
    let model = develop_with(&p, 64, Some(Route::CraftRaw)).unwrap().model;
    assert!(!model.cube.is_empty());
    let px: Vec<[f32; 3]> = (0..20_000)
        .map(|i| {
            let a = (i as f32 * 0.618_034).fract();
            let b = (i as f32 * 0.414_213).fract();
            [a * a * 3.0 - 0.1, a * b * 2.0, b * model.xmax * 1.2]
        })
        .collect();
    let mut many = px.clone();
    let raw: Vec<[f32; 2]> = px.iter().map(|p| fit::raw_range(*p)).collect();
    model.apply_many(&mut many, &raw);
    for (p, m) in px.iter().zip(&many) {
        assert_eq!(model.apply(*p).map(f32::to_bits), m.map(f32::to_bits), "{p:?}");
    }
}

/// The HDR gain plane comes with every develop, the image's size, lifting only what was above the
/// camera's knee (the bright dots, the brightest end of the ramp); a half-size develop read back from
/// the disk cache brings the same plane.
#[test]
fn the_gain_plane_lifts_the_lights_and_survives_the_cache() {
    let d = tempfile::tempdir().unwrap();
    let p = arw(d.path(), "DSC00200.ARW", 1);
    let half = (CROP.2.max(CROP.3) / 2) as u32;
    let first = develop_with(&p, half, Some(Route::CraftRaw)).expect("developed");
    assert_eq!(first.gain.dimensions(), first.image.dimensions());
    let (w, h) = first.gain.dimensions();
    let code = |x: f32, y: f32| first.gain.get_pixel((x * w as f32 / CROP.2 as f32) as u32, (y * h as f32 / CROP.3 as f32) as u32)[0];
    eprintln!(
        "knee {} white {}; dot {} ramp end {} dark {}",
        first.model.knee,
        first.model.white,
        code(180.0, 50.0),
        code(238.0, 150.0),
        code(10.0, 80.0)
    );
    assert!(code(180.0, 50.0) > 0, "a dot gains");
    assert_eq!(code(10.0, 80.0), 0, "the dark end doesn't");
    let lifted = first.gain.pixels().filter(|p| p[0] > 0).count() as f32 / (w * h) as f32;
    assert!(lifted < 0.25, "only the lights: {lifted}");
    let again = develop_with(&p, half, Some(Route::CraftRaw)).expect("from the cache");
    assert!(again.image == first.image && again.gain == first.gain, "the cache keeps the plane");
}

/// Sony's compressed ARW2 (older bodies' "Compressed RAW") reads through craft-raw at the same
/// frame and levels, and develops onto the camera picture's features like the uncompressed file.
#[test]
fn a_compressed_arw2_lands_on_the_camera_pictures_features() {
    let d = tempfile::tempdir().unwrap();
    let plain = arw_at(d.path(), "DSC00300.ARW", 1, (CROP.0, CROP.1));
    let p = arw_coded(d.path(), "DSC00301.ARW", 1, (CROP.0, CROP.1), true);
    assert!(sensor::readable(&p));
    let (a, b) = (sensor::read(&plain).unwrap(), sensor::read(&p).unwrap());
    assert_eq!((b.ox, b.oy, b.w, b.h), CROP);
    assert_eq!((b.black, b.white, b.cfa, b.wb), (a.black, a.white, a.cfa, a.wb));
    // Every sample within the ARW2 coding's step there (codes are 11-bit, the curve up to 16 a code,
    // a block's deltas shifted by up to 4 bits).
    for y in 0..b.h {
        for x in 0..b.w {
            let (u, v) = (a.data[(a.oy + y) * a.stride + a.ox + x], b.data[(b.oy + y) * b.stride + b.ox + x]);
            assert!(u.abs_diff(v) <= u / 16 + 34, "({x}, {y}): {u} vs {v}");
        }
    }
    let edit = Edit::default();
    let dev = develop_with(&p, crate::develop::FULL, Some(Route::CraftRaw)).expect("developed");
    let raw = render_decoded(&p, Decoded { image: dev.image, orientation: 1, developed: true, gain: None }, &edit);
    let cam = render_decoded(&p, decode_base(&p, crate::develop::FULL, Base::Camera).unwrap(), &edit);
    assert_eq!(raw.dimensions(), cam.dimensions());
    for (sx, sy) in [(60.0, 40.0), (180.0, 50.0), (120.0, 120.0)] {
        let (cx, cy) = dot_near(&cam, sx, sy);
        let (rx, ry) = dot_near(&raw, cx, cy);
        assert!((rx - cx).abs() < 0.35 && (ry - cy).abs() < 0.35, "raw dot ({rx}, {ry}) vs camera ({cx}, {cy})");
    }
}

/// A file probed as a raw this route reads but whose data it can't decode is remembered: the next
/// header check says no without probing again (so a Mac goes straight to Core Image).
#[test]
fn a_raw_that_fails_to_read_is_remembered() {
    let d = tempfile::tempdir().unwrap();
    let p = arw(d.path(), "DSC00400.ARW", 1);
    let mut b = std::fs::read(&p).unwrap();
    // The strip's offset past the end of the file: the headers still say ARW.
    let entry = [0x11u8, 0x01, 4, 0, 1, 0, 0, 0];
    let at = b.windows(8).position(|w| w == entry).unwrap() + 8;
    b[at..at + 4].copy_from_slice(&0x7fff_0000u32.to_le_bytes());
    std::fs::write(&p, &b).unwrap();
    assert!(sensor::readable(&p), "the headers are an ARW's");
    assert!(sensor::read(&p).is_none());
    assert!(!sensor::readable(&p), "remembered");
}

/// X-Trans (Fujifilm's 6×6 pattern) reaches the develop as linear RGB through craft-develop: the default
/// crop's size, the white balance carried, and a flat grey sensor (grey once balanced) developed grey.
#[test]
fn an_xtrans_mosaic_develops_through_craft_develop() {
    let (w, h, (cx, cy, cw, ch)) = (96usize, 72usize, (6usize, 6usize, 84usize, 60usize));
    let wb = [2.0f32, 1.0, 1.5];
    let cfa = craft_raw::Cfa::xtrans();
    // A neutral grey at half scale: each colour's sample is the grey divided by its white balance gain.
    let data: Vec<u16> =
        (0..w * h).map(|i| (512.0 + 0.5 / wb[cfa.color_at(i % w, i / w) as usize] * (16383.0 - 512.0)).round() as u16).collect();
    let r = craft_raw::RawImage {
        format: craft_raw::RawFormat::Raf,
        width: w,
        height: h,
        cpp: 1,
        data: craft_raw::RawData::U16(data),
        cfa: Some(cfa),
        bits: 14,
        black: craft_raw::BlackLevel::uniform(512.0),
        white: vec![16383.0],
        active_area: craft_raw::Rect::new(0, 0, w, h),
        crop: craft_raw::Rect::new(cx, cy, cw, ch),
        orientation: Default::default(),
        color: Default::default(),
        wb_multipliers: Some(wb),
        linearized: true,
        linearization_table: None,
        pixel_aspect: 1.0,
        opcodes: Default::default(),
        camera: Default::default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: Default::default(),
        notices: Default::default(),
    };
    let m = sensor::mosaic(r).expect("X-Trans is developed");
    assert!(m.rgb);
    assert_eq!((m.w, m.h), (cw, ch), "the camera's default crop");
    assert_eq!(m.wb, wb);
    let d = demosaic::Developer::new(&m, demosaic::Mode::Full, 0);
    let rows = d.rows(0, d.height);
    let mid = &rows[((ch / 2) * cw + cw / 2) * 3..][..3];
    for c in mid {
        assert!((c - 0.5).abs() < 0.01, "grey at the centre: {mid:?}");
    }
}
