//! The frame's promise: one list of steps, the same for every layer and every pixel layout.

use super::*;
use crate::lens::model::{Correction, KNOTS};
use image::{GrayImage, Luma, Rgb};

/// A picture with structure everywhere (so any misplaced pixel shows), grey: R = G = B.
fn grey_pair(w: u32, h: u32) -> (RgbImage, GrayImage) {
    let v = |x: u32, y: u32| ((x * 7 + y * 13 + (x * y) % 29) % 251) as u8;
    (RgbImage::from_fn(w, h, |x, y| Rgb([v(x, y); 3])), GrayImage::from_fn(w, h, |x, y| Luma([v(x, y)])))
}

fn channel(img: &RgbImage, c: usize) -> GrayImage {
    GrayImage::from_fn(img.width(), img.height(), |x, y| Luma([img.get_pixel(x, y)[c]]))
}

/// A crop, a straighten and a quarter turn on an EXIF-rotated photo.
fn busy_edit() -> Edit {
    Edit { angle: 3.5, crop: Some([0.1, 0.05, 0.7, 0.8]), quarter: 1, ..Default::default() }
}

/// Every orientation, a quarter turn, a straighten and a crop give a one-channel layer exactly what
/// they give each channel of an RGB one: the steps are one implementation for every layout.
#[test]
fn every_layout_takes_the_same_steps() {
    let (rgb, grey) = grey_pair(61, 40);
    let e = busy_edit();
    for orientation in 1..=8 {
        let at = Placement { path: Path::new("/nonexistent/DSC00001.ARW"), orientation, edit: &e, developed: false };
        let a = at.place(rgb.clone(), Layer::Ratio);
        let b = at.place(grey.clone(), Layer::Ratio);
        assert_eq!(a.dimensions(), b.dimensions(), "orientation {orientation}");
        for c in 0..3 {
            assert_eq!(channel(&a, c), b, "orientation {orientation}, channel {c}");
        }
    }
}

/// The picture as a light layer and as a ratio layer differ only in what light alone takes: with no
/// dust and no lens, nothing.
#[test]
fn without_dust_or_lens_light_and_ratio_place_alike() {
    let (rgb, _) = grey_pair(48, 32);
    let e = busy_edit();
    let at = Placement { path: Path::new("/nonexistent/DSC00002.ARW"), orientation: 6, edit: &e, developed: false };
    assert_eq!(at.place(rgb.clone(), Layer::Light), at.place(rgb, Layer::Ratio));
}

/// A lens table with barrel correction (each colour its own scale) and vignetting rising to the corners.
fn lens() -> Correction {
    let lut = (0..KNOTS)
        .map(|i| {
            let r = i as f32 / (KNOTS - 1) as f32;
            let m = 1.0 - 0.06 * r * r;
            [m * 1.002, m, m * 0.998, 1.0 + 0.8 * r * r]
        })
        .collect();
    Correction { lut, center: [0.5, 0.5], scale: 1.0 }
}

/// The lens moves every layer the same way (a one-channel layer where green goes), and brightens only
/// light: a ratio layer is warped, never multiplied by the vignetting gain.
#[test]
fn the_lens_moves_every_layer_and_brightens_only_light() {
    let (rgb, grey) = grey_pair(80, 54);
    let c = lens();
    let ratio = crate::lens::correct(&rgb, &c, Layer::Ratio);
    let plane = crate::lens::correct(&grey, &c, Layer::Ratio);
    assert_eq!(channel(&ratio, 1), plane, "one channel is read where green is");
    let light = crate::lens::correct(&rgb, &c, Layer::Light);
    let (cx, cy) = (40, 27);
    assert_eq!(light.get_pixel(cx, cy), ratio.get_pixel(cx, cy), "no gain at the centre");
    let corner = |img: &RgbImage| (0..6).flat_map(|y| (0..6).map(move |x| (x, y))).map(|(x, y)| img.get_pixel(x, y)[1] as u32).sum::<u32>();
    assert!(corner(&light) > corner(&ratio) + 30, "light is brightened in the corners: {} vs {}", corner(&light), corner(&ratio));
}

/// A render's HDR gain plane lands exactly where its pixels land: a bright light and its gain, placed
/// through the busiest geometry and resized, stay on the same output pixels.
#[test]
fn the_gain_plane_lands_where_its_pixels_land() {
    let (w, h) = (90, 60);
    let lit = |x: u32, y: u32| (x as i32 - 63).abs() <= 2 && (y as i32 - 17).abs() <= 2;
    let picture = RgbImage::from_fn(w, h, |x, y| if lit(x, y) { Rgb([255, 250, 240]) } else { Rgb([20, 20, 20]) });
    let gain = GrayImage::from_fn(w, h, |x, y| Luma([if lit(x, y) { 200 } else { 0 }]));
    let e = busy_edit();
    let at = Placement { path: Path::new("/nonexistent/DSC00003.ARW"), orientation: 8, edit: &e, developed: false };
    let out = Layers { picture, gain: Some(gain) }.place(&at).resize(44, 52);
    let g = out.gain.expect("the plane travels");
    assert_eq!(g.dimensions(), out.picture.dimensions());
    let mut seen = 0;
    for (x, y, p) in out.picture.enumerate_pixels() {
        let (bright, gained) = (p[1] > 128, g.get_pixel(x, y)[0] > 100);
        assert_eq!(bright, gained, "at ({x}, {y}): picture {p:?}, gain {}", g.get_pixel(x, y)[0]);
        seen += bright as u32;
    }
    assert!(seen > 0, "the light is still in the crop");
}
