//! Spots placed by hand (J5-11): a click in Edit's Spot tool puts a [`Spot::hand`] where the
//! cursor is; its source is nearby clean texture ([`remove::find_source`]) unless the user drags
//! it somewhere ([`remove::heal_from`]). Hand spots live in the edit beside the ones "Remove dust"
//! placed (`auto`), which a new run replaces; hand spots stay (`fix::merge_into`), and so do they
//! through Reset (J5-16).
//!
//! The photo is decoded as the dust analysis decodes it ([`super::load`]: sensor orientation, half
//! the embedded JPEG), once per photo while spots are being placed.

use super::remove::{self, Spot};
use anyhow::{Context, Result};
use image::RgbImage;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The photo spots were last placed on: path, modification time, unoriented image.
type Decoded = (PathBuf, Option<std::time::SystemTime>, Arc<RgbImage>);
static LAST: Mutex<Option<Decoded>> = Mutex::new(None);

/// The photo in sensor orientation, decoded once while spots are placed on it.
fn image_of(photo: &Path) -> Result<Arc<RgbImage>> {
    let mtime = std::fs::metadata(photo).and_then(|m| m.modified()).ok();
    {
        let last = LAST.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((p, t, img)) = last.as_ref()
            && p == photo
            && *t == mtime
        {
            return Ok(img.clone());
        }
    }
    let img = Arc::new(super::load(photo).context("couldn't read the photo")?.img);
    *LAST.lock().unwrap_or_else(|p| p.into_inner()) = Some((photo.to_path_buf(), mtime, img.clone()));
    Ok(img)
}

/// Where a hand spot heals from: `source` is the offset from its centre the user dragged the source
/// to (fractions of the long edge, sensor axes); without one, a source the user dragged before stays
/// (`Heal::fixed`, colour matched again for where the spot is now), else nearby clean texture is
/// chosen. `others`: the edit's other spots, which a source keeps clear of. The spot comes back
/// sanitised, as a hand spot.
pub fn heal(img: &RgbImage, spot: &Spot, others: &[Spot], source: Option<[f32; 2]>) -> Option<Spot> {
    let mut s = Spot { auto: false, depth: 0.0, ..*spot }.sanitize()?;
    let kept = s.heal.filter(|h| h.fixed).map(|h| [h.dx, h.dy]);
    s.heal = Some(match source.or(kept) {
        Some([dx, dy]) if dx.is_finite() && dy.is_finite() => remove::heal_from(img, &s, others, dx, dy),
        _ => remove::find_source(img, &s, others),
    });
    s.sanitize()
}

/// [`heal`] on a photo's file.
pub fn place(photo: &Path, spot: &Spot, others: &[Spot], source: Option<[f32; 2]>) -> Result<Spot> {
    let img = image_of(photo)?;
    heal(&img, spot, others, source).context("that isn't a spot")
}

#[cfg(test)]
mod tests {
    use super::super::synth::{Truth, residual, scene};
    use super::*;

    const W: u32 = 640;
    const H: u32 = 420;

    /// A speck "Remove dust" never saw, clicked by hand: taken out from nearby clean sky, with no
    /// edge in its source; elsewhere the photo is untouched.
    #[test]
    fn a_hand_spot_heals_from_nearby_clean_texture() {
        let speck = Truth { x: 210.0, y: 90.0, r: 5.0, depth: 0.6, hard: 2.0 };
        let clean = scene(W, H, 7, &[], 0.55);
        let dusty = scene(W, H, 7, &[speck], 0.55);
        let long = W.max(H) as f32;
        // The user's disc: a little bigger than the speck, as with Lightroom's brush.
        let s = Spot::hand(speck.x / W as f32, speck.y / H as f32, 2.6 * speck.r / long);
        let placed = heal(&dusty, &s, &[], None).unwrap();
        let h = placed.heal.expect("a source");
        assert!(!h.fixed && !placed.auto && placed.depth == 0.0);
        // Nearby: within a few discs, and inside the sky (top 55 %).
        let (sx, sy) = (speck.x + h.dx * long, speck.y + h.dy * long);
        assert!((sx - speck.x).hypot(sy - speck.y) < 7.0 * 2.6 * speck.r, "source at ({sx}, {sy})");
        assert!(sy + 2.6 * speck.r < 0.55 * H as f32, "the source is sky, not the ground: ({sx}, {sy})");
        let mut fixed = dusty.clone();
        remove::apply(&mut fixed, &[placed], 1);
        let (b, a) = (residual(&clean, &dusty, &speck), residual(&clean, &fixed, &speck));
        eprintln!("before {b:.2?}\nafter  {a:.2?}");
        assert!(b.core_rms > 10.0);
        assert!(a.core_bias.abs() < 1.5 && a.core_rms < 3.0 && a.ring_bias.abs() < 1.0, "{a:?}");
        let reach = 1.0 * 2.6 * speck.r + 1.0;
        for (x, y, p) in fixed.enumerate_pixels() {
            if (x as f32 + 0.5 - speck.x).hypot(y as f32 + 0.5 - speck.y) > reach {
                assert_eq!(p, dusty.get_pixel(x, y), "nothing outside the disc moves ({x}, {y})");
            }
        }
    }

    /// A source dragged by hand is used, colour matched, and stays where it was put when the spot
    /// moves; one chosen automatically is chosen again for the new place.
    #[test]
    fn a_dragged_source_stays_and_an_automatic_one_follows() {
        let img = scene(W, H, 8, &[], 0.55);
        let s = Spot::hand(0.3, 0.2, 0.01);
        let dragged = heal(&img, &s, &[], Some([0.05, 0.0])).unwrap();
        let h = dragged.heal.unwrap();
        assert!(h.fixed && (h.dx - 0.05).abs() < 2.0 / W as f32 && h.dy.abs() < 2.0 / W as f32, "{h:?}");
        // Moved: the dragged source keeps its offset.
        let moved = heal(&img, &Spot { x: 0.35, ..dragged }, &[], None).unwrap().heal.unwrap();
        assert!(moved.fixed && (moved.dx - h.dx).abs() < 1e-6 && (moved.dy - h.dy).abs() < 1e-6);
        // An automatic source is chosen again, clear of the other spots.
        let auto = heal(&img, &s, &[], None).unwrap();
        let other = Spot::hand(0.3 + auto.heal.unwrap().dx, 0.2 + auto.heal.unwrap().dy * W as f32 / H as f32, 0.012);
        let again = heal(&img, &auto, &[other], None).unwrap().heal.unwrap();
        assert!(!again.fixed);
        let (ax, ay) = (0.3 * W as f32 + again.dx * W as f32, 0.2 * H as f32 + again.dy * W as f32);
        assert!((ax - other.x * W as f32).hypot(ay - other.y * H as f32) > other.r * W as f32, "kept clear of the other spot");
    }

    /// At the frame's edge or on a tiny image there may be no ring to match: a hand spot still gets
    /// a source inside the frame, never none (it would do nothing).
    #[test]
    fn a_hand_spot_always_has_a_source() {
        for (w, h, x, y, r) in [(640, 420, 0.003, 0.004, 0.02), (24, 16, 0.5, 0.5, 0.1), (640, 420, 0.99, 0.5, 0.05)] {
            let img = scene(w, h, 9, &[], 0.55);
            let s = heal(&img, &Spot::hand(x, y, r), &[], None).unwrap();
            let hl = s.heal.unwrap_or_else(|| panic!("{w}x{h} at {x},{y}: a source"));
            assert!(hl.dx != 0.0 || hl.dy != 0.0);
            let long = w.max(h) as f32;
            let (sx, sy) = (x * w as f32 + hl.dx * long, y * h as f32 + hl.dy * long);
            assert!((-1.0..=w as f32 + 1.0).contains(&sx) && (-1.0..=h as f32 + 1.0).contains(&sy), "{w}x{h}: source ({sx}, {sy})");
        }
        assert!(heal(&scene(64, 64, 1, &[], 0.5), &Spot { r: f32::NAN, ..Spot::hand(0.5, 0.5, 0.1) }, &[], None).is_none());
    }
}
