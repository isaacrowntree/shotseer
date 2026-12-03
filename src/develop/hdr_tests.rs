//! The HDR rendition (ADR 0029): the SDR picture never changes, the gain says what HDR adds.

use super::*;
use image::{GrayImage, Luma, Rgb};

/// A picture with every kind of pixel: dark, mid, skin, saturated, near white; and a gain plane that
/// lifts the brightest band.
fn scene() -> (RgbImage, GrayImage) {
    let img = RgbImage::from_fn(120, 80, |x, y| {
        let t = x as f32 / 119.0;
        match y / 20 {
            0 => Rgb([(t * 255.0) as u8; 3]),
            1 => Rgb([(200.0 * t + 40.0) as u8, (140.0 * t + 30.0) as u8, (110.0 * t + 20.0) as u8]),
            2 => Rgb([(255.0 * t) as u8, 20, (255.0 * (1.0 - t)) as u8]),
            _ => Rgb([250, 248, 245]),
        }
    });
    let plane = GrayImage::from_fn(120, 80, |x, y| Luma([if y >= 60 { (x * 2) as u8 } else { 0 }]));
    (img, plane)
}

/// Edits that touch every step of the tone path: exposure, white balance, highlights/shadows,
/// contrast, saturation, the grade (mask, blacks, roll-off, purple, skin), Pop, Sheen, Mist, Halation.
fn edits() -> Vec<Edit> {
    let mask: grade::Mask = serde_json::from_value(serde_json::json!({
        "ellipses": [{"cx": 0.5, "cy": 0.5, "rx": 0.3, "ry": 0.3}], "ev": 1.2
    }))
    .unwrap();
    vec![
        Edit::default(),
        Edit { exposure: 0.8, ..Default::default() },
        Edit {
            exposure: -0.4,
            temp: 12.0,
            tint: -6.0,
            highlights: -40.0,
            shadows: 30.0,
            contrast: 20.0,
            saturation: 15.0,
            vibrance: 10.0,
            ..Default::default()
        },
        Edit {
            blacks: -65.0,
            rolloff: 65.0,
            purple_sat: -25.0,
            skin_lum: 12.0,
            mask: Some(mask.clone()),
            process: PROCESS,
            ..Default::default()
        },
        Edit {
            exposure: 0.3,
            blacks: -65.0,
            rolloff: 65.0,
            pop: 20.0,
            sheen: 50.0,
            mist: 40.0,
            halation: 50.0,
            mask: Some(mask),
            process: PROCESS,
            ..Default::default()
        },
        Edit { mist: 30.0, halation: 40.0, process: PROCESS, ..Default::default() },
    ]
}

/// Asking for HDR leaves the SDR codes exactly as they were, for every kind of edit, rounded or dithered.
#[test]
fn hdr_never_changes_the_sdr_picture() {
    let (img, plane) = scene();
    for (i, e) in edits().into_iter().enumerate() {
        let e = e.sanitize();
        for q in [Quantise::Round, Quantise::Dither] {
            let mut sdr = img.clone();
            tone_quantised(&mut sdr, &e, process(e.process), q);
            let mut both = img.clone();
            let gains = tone_hdr(&mut both, &e, process(e.process), q, Some(&plane));
            assert!(sdr == both, "edit {i} ({q:?}): the SDR picture changed");
            assert_eq!(gains.map(|g| g.len()), Some(120 * 80), "edit {i}: a gain per pixel");
        }
    }
}

/// Without a plane there's no HDR rendition; with one, a pixel gains only where its source does (or the
/// roll-off squeezes it), never less than SDR, and the gain follows the source's.
#[test]
fn the_gain_follows_the_source() {
    let (img, plane) = scene();
    let e = Edit::default();
    assert!(tone_hdr(&mut img.clone(), &e, process(e.process), Quantise::Round, None).is_none());
    let gains = tone_hdr(&mut img.clone(), &e, process(e.process), Quantise::Round, Some(&plane)).unwrap();
    assert!(gains.iter().all(|&g| g >= 1.0));
    for y in 0..80u32 {
        for x in 0..120u32 {
            let (g, code) = (gains[(y * 120 + x) as usize], plane.get_pixel(x, y)[0]);
            if code == 0 {
                assert_eq!(g, 1.0, "no gain at ({x}, {y})");
            } else {
                // Near-white pixels: the gain is the source's, less the offset's share.
                let want = crate::rawdev::gain_of(code);
                assert!((g - want).abs() / want < 0.03, "({x}, {y}): gain {g}, source {want}");
            }
        }
    }
}

/// The roll-off eases lights into the HDR rendition's range, not under SDR white: an edit with it gives
/// its brightest lights more gain than the same lights without the plane's lift would have.
#[test]
fn the_roll_off_rolls_into_the_hdr_range() {
    let (img, plane) = scene();
    let e = Edit { rolloff: 65.0, process: PROCESS, ..Default::default() }.sanitize();
    let gains = tone_hdr(&mut img.clone(), &e, process(e.process), Quantise::Round, Some(&plane)).unwrap();
    let at = |x: u32, y: u32| gains[(y * 120 + x) as usize];
    // The near-white band without a lift: SDR is squeezed, HDR has room.
    assert!(at(0, 70) > 1.05, "the roll-off's squeeze is given back: {}", at(0, 70));
    assert!(at(119, 70) > at(0, 70), "and the source's lift adds to it");
    assert!(at(119, 70) <= HDR_ROOM * 1.2, "within the HDR range: {}", at(119, 70));
}

/// Exposure pushed up carries the raw's lights above white with it: where the source held light above
/// the knee, a stop more exposure is about a stop more HDR (SDR is at white either way). Where it held
/// none, exposure invents none.
#[test]
fn exposure_lifts_what_the_source_held() {
    let (img, plane) = scene();
    let gains = |ev: f32| {
        let e = Edit { exposure: ev, ..Default::default() };
        tone_hdr(&mut img.clone(), &e, process(e.process), Quantise::Round, Some(&plane)).unwrap()
    };
    let (flat, up) = (gains(0.0), gains(1.0));
    let at = |g: &[f32], x: u32, y: u32| g[(y * 120 + x) as usize];
    let ratio = at(&up, 100, 70) / at(&flat, 100, 70);
    assert!(ratio > 1.5 && ratio < 2.3, "a stop more: x{ratio}");
    assert_eq!(at(&up, 119, 10), 1.0, "the grey ramp's top: SDR white, nothing held above it");
}

/// `HDR_ROOM` is `rawdev`'s headroom.
#[test]
fn the_room_is_the_raw_develops_headroom() {
    assert!((HDR_ROOM - crate::rawdev::fit::HDR_STOPS.exp2()).abs() < 1e-4);
}

/// The HDR amount scales the stops above white: −100 is SDR only, +100 twice the stops, never past
/// `HDR_MAX_STOPS`; the SDR picture stays as it was at every amount.
#[test]
fn the_hdr_amount_scales_the_stops() {
    let (img, plane) = scene();
    let run = |hdr: f32| {
        let e = Edit { hdr, ..Default::default() };
        let mut out = img.clone();
        let g = tone_hdr(&mut out, &e, process(e.process), Quantise::Round, Some(&plane)).unwrap();
        (out, g)
    };
    let (sdr0, base) = run(0.0);
    let at = |g: &[f32]| g[(70 * 120 + 20) as usize]; // a light under 2 stops: doubled, still under the cap
    let (sdr_off, off) = run(-100.0);
    assert!(off.iter().all(|&g| g == 1.0), "−100: nothing above white");
    let (sdr_up, up) = run(100.0);
    assert!(((at(&up).log2() / at(&base).log2()) - 2.0).abs() < 1e-3, "+100: twice the stops");
    assert!(up.iter().all(|&g| g.log2() <= HDR_MAX_STOPS + 1e-4));
    assert!(sdr0 == sdr_off && sdr0 == sdr_up, "the SDR picture never changes");
    assert_eq!(hdr_gain(&Edit { hdr: 100.0, ..Default::default() }, 2f32.powf(3.0)), HDR_MAX_STOPS.exp2(), "capped");
}
