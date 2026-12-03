//! HEIF decoded on every OS: SDR as coded and upright, HLG as SDR + the gain plane a raw develop gives.

use super::*;
use craft_heif::testdata::{Prop, Spec, build};

/// A 10-bit full-range BT.2020 grey picture, signal `left` in the left half and `right` in the right.
fn grey(left: f32, right: f32, transfer: u16) -> Vec<u8> {
    let s = move |x: u32, _y: u32| {
        let e = if x < 32 { left } else { right };
        [(e * 1023.0).round() as u16, 512, 512]
    };
    let mut spec = Spec::new(64, 32, &s);
    spec.bit_depth = 10;
    spec.props = vec![Prop::Nclx(BT2020, transfer, 9, true)];
    build(&spec)
}

/// Sony's "HLG Still Images": mid grey stays mid grey with no gain; a light at HLG 0.9 (~520 nits)
/// becomes SDR near-white and a gain of its ~2.6× over SDR white.
#[test]
fn hlg_becomes_sdr_and_a_gain_plane() {
    let h = decode_bytes(&grey(0.5, 0.9, HLG), 4096).expect("decodes");
    assert!(h.hdr);
    let gain = h.gain.expect("a gain plane");
    assert_eq!(gain.dimensions(), h.image.dimensions());
    let (mid, light) = (h.image.get_pixel(8, 16)[1], h.image.get_pixel(56, 16)[1]);
    // HLG 0.5 at a 1000-nit display is ~51 nits: a quarter of reference white, sRGB ~137.
    assert!((125..=150).contains(&mid), "mid grey {mid}");
    assert!(light >= 245, "the light at SDR white: {light}");
    let (g_mid, g_light) = (crate::rawdev::gain_of(gain.get_pixel(8, 16)[0]), crate::rawdev::gain_of(gain.get_pixel(56, 16)[0]));
    assert!((g_mid - 1.0).abs() < 0.02, "no gain below white: {g_mid}");
    assert!(g_light > 2.2 && g_light < 3.0, "the light's headroom: {g_light}");
}

/// PQ is read the same way: 203 nits (PQ ~0.58) is SDR white, 812 nits two stops above.
#[test]
fn pq_reads_its_nits() {
    let h = decode_bytes(&grey(0.58, 0.75, PQ), 4096).expect("decodes");
    let gain = h.gain.unwrap();
    let g = crate::rawdev::gain_of(gain.get_pixel(56, 16)[0]);
    assert!(g > 3.0 && g < 6.0, "~1000 nits over SDR white: {g}");
}

/// An SDR HEIF (sRGB transfer, 8-bit) comes back as coded, with no gain plane.
#[test]
fn sdr_heif_is_the_picture_as_coded() {
    let s = |x: u32, _y: u32| [if x < 32 { 60 } else { 200 }, 128, 128];
    let mut spec = Spec::new(64, 32, &s);
    spec.props = vec![Prop::Nclx(1, 13, 1, true)];
    let h = decode_bytes(&build(&spec), 4096).unwrap();
    assert!(!h.hdr && h.gain.is_none());
    assert_eq!(h.image.get_pixel(8, 16).0, [60, 60, 60]);
    assert_eq!(h.image.get_pixel(56, 16).0, [200, 200, 200]);
}

/// The container's rotation is applied: a portrait photo comes back portrait (orientation 1), its
/// gain plane too, and a size limit shrinks both alike.
#[test]
fn rotation_and_size_apply_to_both_layers() {
    let s = |x: u32, _y: u32| [if x < 32 { 512 } else { 920 }, 512, 512];
    let mut spec = Spec::new(64, 32, &s);
    spec.bit_depth = 10;
    spec.props = vec![Prop::Nclx(BT2020, HLG, 9, true), Prop::Irot(1)];
    let h = decode_bytes(&build(&spec), 16).unwrap();
    assert_eq!(h.image.dimensions(), (8, 16), "upright and fitted");
    assert_eq!(h.gain.unwrap().dimensions(), (8, 16));
}

/// A broken file is None, never a panic.
#[test]
fn garbage_is_none() {
    assert!(decode_bytes(b"\0\0\0\x18ftypheic\0\0\0\0garbage", 64).is_none());
    let mut f = grey(0.5, 0.9, HLG);
    f.truncate(f.len() / 2);
    assert!(decode_bytes(&f, 64).is_none());
}
