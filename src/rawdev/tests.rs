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

/// [`arw`] with the default crop's origin at `origin` (an odd one shifts the CFA's phase in the crop).
fn arw_at(dir: &std::path::Path, name: &str, orientation: u16, origin: (usize, usize)) -> std::path::PathBuf {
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
    let mut t = Tiff::new();
    let mosaic_at = t.blob(&mosaic);
    let jpeg_at = t.blob(&jpeg);
    let sub = t.ifd(vec![
        (0x0100, 4, vec![RAW.0 as u32]),
        (0x0101, 4, vec![RAW.1 as u32]),
        (0x0102, 3, vec![16]),
        (0x0103, 3, vec![1]),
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
    ]);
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
    assert!(arw::readable(&p));
    let m = arw::read(&p).unwrap();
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
        let dev = develop_with(&p, max, Some(Route::Arw)).expect("developed");
        assert!(dev.model.fit_de < 3.0, "camera match ΔE {}", dev.model.fit_de);
        let (dw, dh) = dev.image.dimensions();
        if max == half {
            assert_eq!((dw, dh), (CROP.2 as u32 / 2, CROP.3 as u32 / 2), "half size is the frame at half scale");
        }
        let raw = render_decoded(&p, Decoded { image: dev.image, orientation, developed: true }, &edit);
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
    assert!(develop_with(&fake, 1024, Some(Route::Arw)).is_none());
    assert!(!decode_base(&jpg, 1024, Base::Best).unwrap().developed);
}

/// The staged [`fit::Model::apply_many`] gives [`fit::Model::apply`]'s results to the bit, over the
/// curve's whole domain (black, negative, past its top) and the cube.
#[test]
fn applying_many_pixels_is_applying_each() {
    let d = tempfile::tempdir().unwrap();
    let p = arw(d.path(), "DSC00011.ARW", 1);
    let model = develop_with(&p, 64, Some(Route::Arw)).unwrap().model;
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
