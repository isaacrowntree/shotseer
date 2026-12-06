//! A person from two masks (ADR 0033): BiRefNet's cut-out draws the outline (hair against the sun,
//! hands, sheer fabric) and Apple Vision's person segmentation says where people are, grown a
//! little and along the pose's limbs. Each one alone fails the other way: Vision takes a palm trunk
//! beside a raised arm for a third arm (DSC01896, DSC01866), BiRefNet takes the trunk a woman leans
//! on (DSC01858) and a drink on the pool's edge (DSC01919), and Vision drops a hand BiRefNet keeps
//! (DSC01700).

use image::GrayImage;

/// How far Vision's people are grown before they bound the cut-out (a share of the long edge):
/// enough for the outline BiRefNet draws a little outside Vision's, not enough to carry the trunk
/// beside a body along.
pub const GROW: f32 = 0.006;
/// Vision's mask counts from this level (0…255): its soft edge is part of the person.
pub const FROM: u8 = 64;

/// A segment with a radius: limbs, the body and the head, in fractions of the picture (x of the
/// width, y of the height), the radius a share of the long edge (`people::reach`).
pub type Capsule = ([f32; 2], [f32; 2], f32);

/// Where a person may be: Vision's people (≥ [`FROM`]) grown by [`GROW`], with every capsule of
/// `reach`, softened; 0…1 at `w`×`h`.
pub fn bound(vision: &GrayImage, reach: &[Capsule], w: u32, h: u32) -> Vec<f32> {
    let (wu, hu) = (w as usize, h as usize);
    let l = w.max(h) as f32;
    let v = if vision.dimensions() == (w, h) {
        vision.clone()
    } else {
        image::imageops::resize(vision, w, h, image::imageops::FilterType::Triangle)
    };
    let inside: Vec<f32> = v.pixels().map(|p| if p[0] >= FROM { 1.0 } else { 0.0 }).collect();
    let r = (GROW * l).round().max(1.0) as usize;
    let mut gate = crate::develop::matte::dilate(&inside, wu, hu, r);
    for (a, b, rad) in reach {
        let (a, b) = ([a[0] * w as f32, a[1] * h as f32], [b[0] * w as f32, b[1] * h as f32]);
        let rad = rad * l;
        if rad.is_nan() || rad <= 0.0 {
            continue;
        }
        let x0 = (a[0].min(b[0]) - rad).floor().max(0.0) as usize;
        let x1 = ((a[0].max(b[0]) + rad).ceil().max(0.0) as usize).min(wu);
        let y0 = (a[1].min(b[1]) - rad).floor().max(0.0) as usize;
        let y1 = ((a[1].max(b[1]) + rad).ceil().max(0.0) as usize).min(hu);
        for y in y0..y1 {
            for x in x0..x1 {
                if to_segment([x as f32 + 0.5, y as f32 + 0.5], a, b) <= rad {
                    gate[y * wu + x] = 1.0;
                }
            }
        }
    }
    crate::develop::matte::blur_f(&gate, wu, hu, r as f32 / 2.0)
}

/// The person: the cut-out within [`bound`], at the cut-out's size.
pub fn person(cut: &GrayImage, vision: &GrayImage, reach: &[Capsule]) -> GrayImage {
    let (w, h) = cut.dimensions();
    let gate = bound(vision, reach, w, h);
    let data: Vec<u8> = cut.pixels().zip(&gate).map(|(p, g)| (p[0] as f32 * g.clamp(0.0, 1.0)).round() as u8).collect();
    GrayImage::from_raw(w, h, data).unwrap_or_else(|| GrayImage::new(w, h))
}

fn to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: u32, h: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> GrayImage {
        GrayImage::from_fn(w, h, |x, y| image::Luma([if x >= x0 && x < x1 && y >= y0 && y < y1 { 255 } else { 0 }]))
    }

    fn mean(g: &GrayImage, x0: u32, y0: u32, x1: u32, y1: u32) -> f32 {
        let mut s = 0.0;
        for y in y0..y1 {
            for x in x0..x1 {
                s += g.get_pixel(x, y)[0] as f32;
            }
        }
        s / ((x1 - x0) * (y1 - y0)) as f32
    }

    /// A body both find, a trunk only the cut-out has (DSC01858), a trunk only Vision has
    /// (DSC01896): the person is the body, without either trunk.
    #[test]
    fn neither_trunk_is_kept() {
        let (w, h) = (400, 300);
        let body = rect(w, h, 150, 50, 250, 300);
        let mut cut = body.clone();
        let mut vision = body.clone();
        for y in 0..300 {
            for x in 300..330 {
                cut.put_pixel(x, y, image::Luma([255])); // the cut-out's trunk
            }
            for x in 60..90 {
                vision.put_pixel(x, y, image::Luma([255])); // Vision's trunk
            }
        }
        let p = person(&cut, &vision, &[]);
        assert!(mean(&p, 160, 60, 240, 290) > 250.0, "the body stays");
        assert!(mean(&p, 300, 0, 330, 300) < 1.0, "the cut-out's trunk goes");
        assert!(mean(&p, 60, 0, 90, 300) < 1.0, "Vision's trunk was never in the cut-out");
    }

    /// A hand Vision dropped (DSC01700) comes back along the forearm's capsule; a pixel of the
    /// cut-out nowhere near a limb doesn't.
    #[test]
    fn a_hand_on_a_limb_is_kept() {
        let (w, h) = (400, 300);
        let vision = rect(w, h, 150, 50, 250, 300);
        let mut cut = vision.clone();
        for y in 140..160 {
            for x in 250..300 {
                cut.put_pixel(x, y, image::Luma([255])); // the forearm and hand, past Vision's edge
            }
        }
        for y in 10..20 {
            for x in 10..20 {
                cut.put_pixel(x, y, image::Luma([255])); // something else entirely
            }
        }
        let without = person(&cut, &vision, &[]);
        assert!(mean(&without, 280, 142, 298, 158) < 10.0, "without the limb, the hand is cut off");
        let forearm: Capsule = ([240.0 / w as f32, 150.0 / h as f32], [300.0 / w as f32, 150.0 / h as f32], 15.0 / w as f32);
        let with = person(&cut, &vision, &[forearm]);
        assert!(mean(&with, 255, 145, 292, 155) > 240.0, "the hand along the forearm stays");
        assert!(mean(&with, 10, 10, 20, 20) < 1.0, "nothing far from a person stays");
    }

    /// The cut-out's soft outline survives where it's within reach of Vision's.
    #[test]
    fn soft_edges_pass_through() {
        let (w, h) = (200, 200);
        let vision = rect(w, h, 50, 50, 150, 150);
        let cut = GrayImage::from_fn(w, h, |x, y| {
            image::Luma([if (50..150).contains(&x) && (50..150).contains(&y) {
                255
            } else if x == 150 && (50..150).contains(&y) {
                128
            } else {
                0
            }])
        });
        let p = person(&cut, &vision, &[]);
        assert!(p.get_pixel(150, 100)[0] >= 100, "a half-covered edge pixel stays half");
    }
}
