//! Process 5's Halation (stream FILM): CineStill 800T's red-orange fringe around the brightest lights.
//! Mirrored in `src/develop/gpu` (the Edit view's shaders) (its halation passes).
//!
//! On film, light from a bright source passes through the emulsion, reflects off the base and the
//! pressure plate and comes back to expose the red-sensitive layer around it; CineStill has no remjet
//! backing to absorb it, hence the red halo. So only the brightest sources halate, by their energy,
//! and the halo is a fringe *around* the source: light trails, LEDs, a white shirt under flash. Skin,
//! the mid-tones and the blacks are left as they were. In linear light on the picture after Mist
//! (8-bit, after every other tool), at `k` = halation / 100 × `halation_gain` (the owner's approved
//! prototype: k 3.0 at the club look's 50):
//!
//! 1. what glows: `hi = clamp((max(Y, 0.8·max RGB) − knee) / (1 − knee))²` (Rec. 709 `Y`);
//! 2. `halo = near_share · blur(hi, near) + (1 − near_share) · blur(hi, far)`, radii shares of the long
//!    edge, on a grid of `halation_grid` cells blurred and sampled bilinearly as Mist's (so a preview
//!    and a full-size export look the same);
//! 3. `halo = max(halo − core · hi, 0)`: a fringe around the source, not over its core;
//! 4. `out = in + k · halo · tint`, `tint` CineStill's red-orange (1, 0.30, 0.10).
//!
//! Face keep-outs (`Mask::faces`) don't apply, as with Mist: an optical effect of the film on the
//! whole frame, which only acts next to sources bright enough to halate (a face in flash light is
//! below the knee; a light beside a face tints it, as it would on film).

use super::Process;
use super::mist::Grid;
use image::RgbImage;
use rayon::prelude::*;

const LUM: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// How much of a pixel (linear light) halates: 0 below the knee, 1 at white.
#[inline]
pub fn hot(c: [f32; 3], knee: f32) -> f32 {
    let y = LUM[0] * c[0] + LUM[1] * c[1] + LUM[2] * c[2];
    let m = c[0].max(c[1]).max(c[2]);
    let t = ((y.max(0.8 * m) - knee) / (1.0 - knee)).clamp(0.0, 1.0);
    t * t
}

/// Halation at `halation` (0…100) over a picture, in place. Nothing when the process has none.
pub fn apply(img: &mut RgbImage, halation: f32, p: &Process) {
    let k = (halation / 100.0).clamp(0.0, 1.0) * p.halation_gain;
    let (w, h) = img.dimensions();
    if k <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let lin: [f32; 256] = std::array::from_fn(|v| super::srgb_to_lin(v as f32 / 255.0));
    // Linear → the nearest 8-bit code: the 255 midpoints between codes, in linear light (as Mist).
    let mids: [f32; 255] = std::array::from_fn(|i| super::srgb_to_lin((i as f32 + 0.5) / 255.0));
    let enc = |v: f32| mids.partition_point(|&m| m < v) as u8;
    let knee = p.halation_knee;
    let near = p.halation_near_share;
    let halo = Grid::<1>::new(
        img,
        &lin,
        p.halation_grid,
        |c| {
            let v = hot(c, knee);
            [v, v]
        },
        [p.halation_near_radius, p.halation_far_radius],
        [[near, 1.0 - near]],
    );
    let (core, tint) = (p.halation_core, p.halation_tint.map(|t| t * k));
    let row_len = w as usize * 3;
    img.par_chunks_mut(row_len).enumerate().for_each(|(y, row)| {
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let around = halo.sample(x as f32 + 0.5, y as f32 + 0.5)[0];
            if around <= 0.0 {
                continue;
            }
            let c = px.map(|v| lin[v as usize]);
            let fringe = (around - core * hot(c, knee)).max(0.0);
            if fringe > 0.0 {
                *px = std::array::from_fn(|i| enc(c[i] + fringe * tint[i]));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{Edit, HALATION_PROCESS, MIST_PROCESS, process, tone, tone_with};
    use image::Rgb;

    fn halated(src: &RgbImage, halation: f32) -> RgbImage {
        let mut out = src.clone();
        tone(&mut out, &Edit { halation, ..Default::default() });
        out
    }

    /// The club look's default (k 3.0, as the owner approved the prototype).
    const CLUB: f32 = crate::develop::suggest::CLUB_HALATION;

    /// A dark club frame at 1200×800: a black room (code 3) with a small white light (r 8), and far from
    /// it a skin patch, a mid-grey patch and a near-black patch.
    fn room() -> RgbImage {
        RgbImage::from_fn(1200, 800, |x, y| {
            let light = ((x as f32 - 300.0).powi(2) + (y as f32 - 300.0).powi(2)).sqrt() < 8.0;
            let patch = |x0: u32| (x0..x0 + 120).contains(&x) && (560..700).contains(&y);
            if light {
                Rgb([252, 252, 250])
            } else if patch(700) {
                Rgb([196, 146, 120]) // skin
            } else if patch(860) {
                Rgb([150, 150, 150]) // mid-grey
            } else if patch(1020) {
                Rgb([18, 16, 20]) // near black
            } else {
                Rgb([3, 3, 3])
            }
        })
    }

    /// Halation 0 changes nothing, and neither does a process without it (4); an edit taking it up
    /// moves to process 5, which renders process 4's tools as process 4 did.
    #[test]
    fn halation_zero_is_the_identity_and_halation_is_process_five() {
        let src = room();
        assert_eq!(halated(&src, 0.0), src, "halation 0: the identity");
        let mut a = src.clone();
        apply(&mut a, 0.0, process(5));
        assert_eq!(a, src);
        let mut b = src.clone();
        tone_with(&mut b, &Edit { halation: 100.0, process: 4, ..Default::default() }, process(4));
        assert_eq!(b, src, "process 4 has no Halation");
        assert_ne!(halated(&src, CLUB), src, "process 5 has");
        assert_eq!(Edit { halation: 40.0, process: 1, ..Default::default() }.sanitize().process, HALATION_PROCESS);
        assert_eq!(Edit { mist: 40.0, process: 1, ..Default::default() }.sanitize().process, MIST_PROCESS, "Mist alone stays on 4");
        let e = Edit { exposure: 0.4, blacks: -30.0, pop: 35.0, sheen: 50.0, mist: 40.0, ..Default::default() };
        let (mut c, mut d) = (src.clone(), src.clone());
        tone_with(&mut c, &Edit { process: 4, ..e.clone() }, process(4));
        tone_with(&mut d, &Edit { process: 5, ..e }, process(5));
        assert_eq!(c, d);
        assert_eq!(crate::develop::history::describe(&Edit::default(), &Edit { halation: 50.0, ..Default::default() }), "Halation +50");
        assert!(!serde_json::to_string(&Edit::default()).unwrap().contains("halation"));
    }

    /// A white point source gains a red-dominant halo (R > G > B in the fringe) that falls off with
    /// distance, and its core isn't tinted.
    #[test]
    fn a_point_source_gains_a_red_fringe_that_falls_off() {
        let src = room();
        let out = halated(&src, CLUB);
        let at = |d: u32| {
            let (p, q) = (out.get_pixel(300 + d, 300), src.get_pixel(300 + d, 300));
            [0, 1, 2].map(|i| p[i] as i32 - q[i] as i32)
        };
        let ring: Vec<[i32; 3]> = [10, 14, 20, 30, 45, 70, 120].iter().map(|&d| at(d)).collect();
        eprintln!("ring (ΔR, ΔG, ΔB) at 10, 14, 20, 30, 45, 70, 120 px: {ring:?}");
        assert!(ring[0][0] > 40, "a visible halo next to the light: {ring:?}");
        for d in &ring[..4] {
            assert!(d[0] > d[1] && d[1] >= d[2], "red-dominant: {ring:?}");
        }
        assert!(ring.windows(2).all(|w| w[0][0] >= w[1][0]), "falls off with distance: {ring:?}");
        assert!(ring[4][0] < ring[0][0] / 4 && ring[6] == [0, 0, 0], "and is gone well before the room's far side: {ring:?}");
        let core = out.get_pixel(300, 300);
        eprintln!("core {:?} → {core:?}", src.get_pixel(300, 300));
        assert!(core[0] as i32 - core[2] as i32 <= 6, "the core stays near white: {core:?}");
    }

    /// Skin, mid-grey and the blacks away from the lights are left as they were (within 1/255).
    #[test]
    fn skin_mid_grey_and_blacks_are_unchanged() {
        let src = room();
        let out = halated(&src, 100.0);
        let mut worst = 0;
        for y in 560..700 {
            for x in (700..820).chain(860..980).chain(1020..1140).chain(0..100) {
                let (p, q) = (out.get_pixel(x, y), src.get_pixel(x, y));
                worst = worst.max((0..3).map(|i| (p[i] as i32 - q[i] as i32).abs()).max().unwrap());
            }
        }
        assert!(worst <= 1, "skin, grey, near black and the room move at most 1/255 at halation 100: {worst}");
        let (a, b) = (crate::develop::mist::dark_mean(&src, 0.05), crate::develop::mist::dark_mean(&out, 0.05));
        assert!((b - a).abs() <= 1.0, "darkest 5%: {a} → {b}");
    }

    /// A well exposed flash-lit face (its brightest channel under the knee, 0.8 × max RGB < 0.5 linear,
    /// so below code ~200 in red) doesn't halate by itself, even at 100.
    #[test]
    fn a_flash_lit_face_does_not_glow() {
        let src = RgbImage::from_fn(600, 400, |x, y| {
            if ((x as f32 - 300.0) / 60.0).powi(2) + ((y as f32 - 200.0) / 80.0).powi(2) < 1.0 {
                Rgb([198, 148, 122])
            } else {
                Rgb([4, 4, 4])
            }
        });
        assert_eq!(halated(&src, 100.0), src);
    }

    /// Radii are shares of the long edge: a render at twice the size, scaled back, matches.
    #[test]
    fn halation_is_size_free() {
        let src = image::imageops::resize(&room(), 600, 400, image::imageops::FilterType::Triangle);
        let big = image::imageops::resize(&src, 1200, 800, image::imageops::FilterType::Triangle);
        let small = image::imageops::resize(&big, 600, 400, image::imageops::FilterType::Triangle);
        let diff = |m: f32| {
            let a = image::imageops::resize(&halated(&big, m), 600, 400, image::imageops::FilterType::Triangle);
            let b = halated(&small, m);
            a.pixels().zip(b.pixels()).map(|(p, q)| (0..3).map(|k| (p[k] as f64 - q[k] as f64).abs()).sum::<f64>()).sum::<f64>()
                / (600.0 * 400.0 * 3.0)
        };
        let (plain, hal) = (diff(0.0), diff(100.0));
        assert!(hal < plain + 0.3, "size-free: {plain} without, {hal} with");
    }
}
