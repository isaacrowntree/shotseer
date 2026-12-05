//! Face keep-outs that survive geometry (stream AUTOFACE, ADR 0019 addendum "keep-outs in the
//! upright photo"). Pop and Sheen leave faces exactly as shot (`presence`, `Mask::face_weight`); the
//! faces they leave alone are ellipses kept in the **upright photo** (`Mask::keepouts`: before the
//! edit's quarter turns, straighten and crop), so the owner can turn or crop afterwards and every
//! keep-out stays on its face. Each render maps them into its own output ([`resolve`], called by
//! `render_decoded`; mirrored by the GPU preview's uniforms, `develop::gpu::uniforms`) as output-frame ellipses in
//! `Mask::faces`, which is what the renderers read.
//!
//! Edits made before this kept their keep-outs in `Mask::faces`, in the cropped output of the
//! geometry they were placed in. They render where they are; reading the edit ([`migrate`], from
//! `initial_edit`/`edit_for`) and saving it move them into `keepouts` through that geometry, so they
//! land exactly where they were (`a_migrated_keepout_lands_where_it_was`) and then follow later turns
//! and crops. `shotseer keepouts migrate` writes that for a folder on request.
//!
//! The maps, for a photo of upright aspect `a` (width / height):
//! - a quarter turn clockwise: centre (x, y) → (1 − y, x), radii swapped (the long edge is the same),
//!   aspect 1 / a;
//! - straighten and crop (`Geometry::from_source` in the turned frame): the centre through the
//!   geometry, radii × k / share (`Geometry::scale`: output pixels per photo pixel, and the output's
//!   long edge as a share of the photo's), the angle plus the straighten (both clockwise).

use super::grade::{Ellipse, MAX_ELLIPSES, Mask, wrap_deg};
use super::{Edit, Geometry};
use std::path::Path;

fn turn_cw(e: &Ellipse) -> Ellipse {
    Ellipse { cx: 1.0 - e.cy, cy: e.cx, rx: e.ry, ry: e.rx, ..*e }
}

fn turn_ccw(e: &Ellipse) -> Ellipse {
    Ellipse { cx: e.cy, cy: 1.0 - e.cx, rx: e.ry, ry: e.rx, ..*e }
}

/// A keep-out in the upright photo → the cropped output of an edit with `quarter` turns and `g`.
pub fn to_output(e: &Ellipse, quarter: u8, g: &Geometry, upright_aspect: f32) -> Ellipse {
    let q = quarter % 4;
    let mut t = *e;
    for _ in 0..q {
        t = turn_cw(&t);
    }
    let a = if q % 2 == 1 { 1.0 / upright_aspect.max(1e-3) } else { upright_aspect.max(1e-3) };
    let (cx, cy) = g.from_source(a, t.cx, t.cy);
    let (k, share) = g.scale(a);
    let s = k / share.max(1e-6);
    Ellipse { cx, cy, rx: t.rx * s, ry: t.ry * s, feather: t.feather, angle: wrap_deg(t.angle + g.angle) }
}

/// The inverse of [`to_output`]: an ellipse in the cropped output → the upright photo.
pub fn to_source(e: &Ellipse, quarter: u8, g: &Geometry, upright_aspect: f32) -> Ellipse {
    let q = quarter % 4;
    let a = if q % 2 == 1 { 1.0 / upright_aspect.max(1e-3) } else { upright_aspect.max(1e-3) };
    let (cx, cy) = g.to_source(a, e.cx, e.cy);
    let (k, share) = g.scale(a);
    let s = share / k.max(1e-6);
    let mut t = Ellipse { cx, cy, rx: e.rx * s, ry: e.ry * s, feather: e.feather, angle: wrap_deg(e.angle - g.angle) };
    for _ in 0..q {
        t = turn_ccw(&t);
    }
    t
}

/// The edit's keep-outs in its cropped output: the old output-frame ones as they are, then the
/// upright ones mapped (those that can reach the output), at most [`MAX_ELLIPSES`].
pub fn in_output(e: &Edit, upright_aspect: f32) -> Vec<Ellipse> {
    let Some(m) = &e.mask else { return vec![] };
    let g = e.geometry_of();
    let mapped = m.keepouts.iter().map(|k| to_output(k, e.quarter, &g, upright_aspect)).filter(|k| {
        let r = k.rx.max(k.ry) * (1.0 + k.feather) * 2.0;
        k.cx > -r && k.cx < 1.0 + r && k.cy > -r && k.cy < 1.0 + r
    });
    m.faces.iter().copied().chain(mapped).take(MAX_ELLIPSES).collect()
}

/// The edit as the renderers read it: its keep-outs mapped into the cropped output (`Mask::faces`),
/// none left in `keepouts`. `upright_aspect` is the photo's before the edit's quarter turns (the
/// rendered source's own, so the preview and the export agree).
pub fn resolve(e: &Edit, upright_aspect: f32) -> Edit {
    match &e.mask {
        Some(m) if !m.keepouts.is_empty() => {
            let faces = in_output(e, upright_aspect);
            Edit { mask: Some(Mask { faces, keepouts: vec![], ..m.clone() }), ..e.clone() }
        }
        _ => e.clone(),
    }
}

/// An edit's old output-frame keep-outs (`Mask::faces`) moved into the upright photo through the
/// geometry and quarter turns of `made_in` (the edit they were placed with: usually `e` itself).
/// The render is unchanged; a later turn or crop then keeps them on the faces.
pub fn migrate_from(e: &Edit, made_in: &Edit, upright_aspect: f32) -> Edit {
    match &e.mask {
        Some(m) if !m.faces.is_empty() => {
            let g = made_in.geometry_of();
            let mut keepouts: Vec<Ellipse> = m.faces.iter().map(|f| to_source(f, made_in.quarter, &g, upright_aspect)).collect();
            keepouts.extend(m.keepouts.iter().copied());
            keepouts.truncate(MAX_ELLIPSES);
            Edit { mask: Some(Mask { faces: vec![], keepouts, ..m.clone() }), ..e.clone() }
        }
        _ => e.clone(),
    }
}

/// [`migrate_from`] with the edit's own geometry.
pub fn migrate(e: &Edit, upright_aspect: f32) -> Edit {
    migrate_from(e, e, upright_aspect)
}

/// Whether an edit still has output-frame keep-outs.
pub fn needs_migration(e: &Edit) -> bool {
    e.mask.as_ref().is_some_and(|m| !m.faces.is_empty())
}

/// [`migrate`] for a photo's edit, its upright aspect read from the file; unchanged when there is
/// nothing to move or the file can't be read.
pub fn migrate_for(file: &Path, e: Edit) -> Edit {
    if !needs_migration(&e) {
        return e;
    }
    match super::subjects::aspect_of(file) {
        Some(a) => migrate(&e, a),
        None => e,
    }
}

/// Keep-outs round detected faces: each box (fractions of the upright photo, `w`×`h` px in all)
/// grown 25% with nothing changed inside, fading in over a further third, as the club look has
/// always grown them (the wisps at a face's edge stay as shot). `angle` turns each box (degrees
/// clockwise) when it was found in a straightened frame.
pub fn around(boxes: &[(f32, f32, f32, f32, f32)], w: u32, h: u32) -> Vec<Ellipse> {
    let l = w.max(h).max(1) as f32;
    boxes
        .iter()
        .take(MAX_ELLIPSES)
        .map(|&(x, y, bw, bh, angle)| Ellipse {
            cx: x + bw / 2.0,
            cy: y + bh / 2.0,
            rx: bw * w as f32 / l / 2.0 * 1.25 / 0.75,
            ry: bh * h as f32 / l / 2.0 * 1.25 / 0.75,
            feather: 0.25,
            angle,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{Edit, tone};

    fn ell(cx: f32, cy: f32, rx: f32, ry: f32) -> Ellipse {
        Ellipse { cx, cy, rx, ry, feather: 0.25, angle: 0.0 }
    }

    fn close(a: &Ellipse, b: &Ellipse) -> bool {
        let c = |x: f32, y: f32| (x - y).abs() < 1e-4;
        c(a.cx, b.cx) && c(a.cy, b.cy) && c(a.rx, b.rx) && c(a.ry, b.ry) && c(a.feather, b.feather) && c(wrap_deg(a.angle - b.angle), 0.0)
    }

    fn geometries() -> Vec<(u8, Geometry)> {
        let mut v = vec![];
        for q in 0..4u8 {
            for (angle, crop) in [(0.0, None), (9.97, Some([0.3979626, 0.0, 0.6020374, 0.6020374])), (-4.5, Some([0.1, 0.2, 0.7, 0.5]))] {
                v.push((q, Geometry { angle, crop }));
            }
        }
        v
    }

    /// Output → upright → output is the identity for every quarter turn, straighten and crop.
    #[test]
    fn the_maps_are_inverse() {
        let e = ell(0.38, 0.26, 0.11, 0.12);
        for (q, g) in geometries() {
            for a in [1.5, 2.0 / 3.0, 1.0] {
                let back = to_output(&to_source(&e, q, &g, a), q, &g, a);
                assert!(close(&back, &e), "q {q} {g:?} a {a}: {back:?}");
                let src = ell(0.6, 0.3, 0.05, 0.08);
                let again = to_source(&to_output(&src, q, &g, a), q, &g, a);
                assert!(close(&again, &src), "q {q} {g:?} a {a}: {again:?}");
            }
        }
    }

    /// A quarter turn moves a face at the top left of a landscape photo to the top right of the
    /// portrait, the same size; a straighten turns the ellipse with the picture.
    #[test]
    fn keepouts_follow_turns_and_straightens() {
        let face = ell(0.2, 0.25, 0.05, 0.08);
        let out = to_output(&face, 1, &Geometry::default(), 1.5);
        assert!(close(&out, &ell(0.75, 0.2, 0.08, 0.05)), "{out:?}");
        let out = to_output(&face, 2, &Geometry::default(), 1.5);
        assert!(close(&out, &ell(0.8, 0.75, 0.05, 0.08)), "{out:?}");
        let straight = to_output(&face, 0, &Geometry { angle: 10.0, crop: None }, 1.5);
        assert!((straight.angle - 10.0).abs() < 1e-5 && straight.rx > face.rx, "{straight:?}");
        // A crop to the left half: the face is twice as far across, and twice as big a share.
        let half = to_output(&face, 0, &Geometry { angle: 0.0, crop: Some([0.0, 0.0, 0.5, 1.0]) }, 1.5);
        // The output is 0.75 × 1 (long edge its height: 1 of the photo's 1.5), so radii grow × 1.5.
        assert!(close(&half, &ell(0.4, 0.25, 0.075, 0.12)), "{half:?}");
    }

    /// The owner's 69 hand-checked frames keep their keep-outs exactly: an old output-frame keep-out
    /// migrated into the upright photo maps back to where it was under the edit's geometry, and the
    /// render is the same, pixel for pixel within one level (rounding).
    #[test]
    fn a_migrated_keepout_lands_where_it_was() {
        let (w, h) = (360u32, 240u32);
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            let t = if (x / 3 + y / 5) % 2 == 0 { 40 } else { -40 };
            let v = |b: i32| (b + t).clamp(0, 255) as u8;
            image::Rgb([v(100), v(110), v(140)])
        });
        for (q, g) in geometries() {
            // DSC01033's own edit (straightened 9.97°, cropped), and the others.
            let mask = Mask {
                ellipses: vec![ell(0.5, 0.53, 0.39, 0.46)],
                ev: 2.3,
                faces: vec![ell(0.38, 0.26, 0.11, 0.12), ell(0.7, 0.4, 0.05, 0.06)],
                keepouts: vec![],
                ..Default::default()
            };
            let old =
                Edit { angle: g.angle, crop: g.crop, quarter: q, pop: 20.0, sheen: 50.0, mask: Some(mask.clone()), ..Default::default() }
                    .sanitize();
            let aspect = w as f32 / h as f32;
            let new = migrate(&old, aspect);
            let nm = new.mask.as_ref().unwrap();
            assert!(nm.faces.is_empty() && nm.keepouts.len() == 2, "{nm:?}");
            for (o, k) in mask.faces.iter().zip(&nm.keepouts) {
                let back = to_output(k, q, &old.geometry_of(), aspect);
                assert!(close(&back, o), "q {q} {g:?}: {back:?} vs {o:?}");
            }
            // Rendered the same: the old keep-outs as they were, the new ones resolved.
            let render = |e: &Edit| {
                let mut out = super::super::geometry(&img, e);
                tone(&mut out, &resolve(e, aspect));
                out
            };
            let (a, b) = (render(&old), render(&new));
            let worst = a.pixels().zip(b.pixels()).flat_map(|(p, r)| (0..3).map(move |i| (p[i] as i32 - r[i] as i32).abs())).max();
            assert!(worst <= Some(1), "q {q} {g:?}: worst {worst:?}");
            // Saved and read back, it stays put; migrating again changes nothing.
            let json: Edit = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
            assert_eq!(migrate(&json.sanitize(), aspect), json.sanitize());
        }
    }

    /// After migration, the owner turning or cropping the photo keeps the keep-out on the face
    /// (before, an output-frame keep-out stayed at the same share of the new frame: on empty
    /// background or a shoulder).
    #[test]
    fn a_later_turn_or_crop_keeps_it_on_the_face() {
        let aspect = 1.5;
        let made = Edit {
            mask: Some(Mask {
                ellipses: vec![ell(0.5, 0.5, 0.4, 0.4)],
                ev: 1.0,
                faces: vec![ell(0.2, 0.25, 0.05, 0.08)],
                keepouts: vec![],
                ..Default::default()
            }),
            ..Default::default()
        };
        let migrated = migrate(&made, aspect);
        let face_src = migrated.mask.as_ref().unwrap().keepouts[0];
        for (q, g) in geometries() {
            let later = Edit { quarter: q, angle: g.angle, crop: g.crop, ..migrated.clone() };
            let want = to_output(&face_src, q, &g, aspect);
            let got = in_output(&later, aspect);
            if want.cx > 0.0 && want.cx < 1.0 && want.cy > 0.0 && want.cy < 1.0 {
                assert!(close(&got[0], &want), "q {q} {g:?}");
            }
            // And the source point under the resolved keep-out's centre is the face's centre.
            let a = if q % 2 == 1 { 1.0 / aspect } else { aspect };
            let (sx, sy) = g.to_source(a, want.cx, want.cy);
            let mut p = Ellipse { cx: sx, cy: sy, ..want };
            for _ in 0..q {
                p = turn_ccw(&p);
            }
            assert!((p.cx - face_src.cx).abs() < 1e-4 && (p.cy - face_src.cy).abs() < 1e-4, "q {q} {g:?}");
        }
    }

    /// An agent's output-frame keep-out (`mask.faces`) placed on a turned, straightened photo is
    /// moved through that edit's geometry, not the frame's.
    #[test]
    fn migrate_from_uses_the_edit_they_were_made_in() {
        let aspect = 1.5;
        let was = Edit { quarter: 1, angle: 5.0, ..Default::default() };
        let now = Edit {
            quarter: 1,
            angle: 5.0,
            crop: Some([0.0, 0.0, 0.5, 0.5]),
            mask: Some(Mask {
                ellipses: vec![ell(0.5, 0.5, 0.3, 0.3)],
                ev: 1.0,
                faces: vec![ell(0.3, 0.3, 0.05, 0.05)],
                keepouts: vec![],
                ..Default::default()
            }),
            ..Default::default()
        };
        let m = migrate_from(&now, &was, aspect);
        let k = m.mask.unwrap().keepouts[0];
        assert!(close(&to_output(&k, 1, &was.geometry_of(), aspect), &ell(0.3, 0.3, 0.05, 0.05)));
    }
}
