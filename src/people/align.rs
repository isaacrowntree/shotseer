//! Face alignment for identity models: the five points (eyes, nose tip, mouth corners) are mapped
//! onto the standard 112×112 template by a similarity transform (rotation, uniform scale,
//! translation: Umeyama's least squares), as SFace and ArcFace were trained.

use image::{Rgb, RgbImage};

/// The aligned crop's side, px.
pub const SIDE: u32 = 112;

/// Where the five points sit in the 112×112 crop (ArcFace's template, also OpenCV's
/// `FaceRecognizerSF::alignCrop`): image-left eye, image-right eye, nose tip, image-left mouth
/// corner, image-right mouth corner.
pub const TEMPLATE: [[f32; 2]; 5] =
    [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];

/// A similarity transform `p' = s·R·p + t`, stored as the 2×3 matrix [[a, -b, tx], [b, a, ty]].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Similarity {
    pub a: f32,
    pub b: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Similarity {
    pub fn apply(&self, p: [f32; 2]) -> [f32; 2] {
        [self.a * p[0] - self.b * p[1] + self.tx, self.b * p[0] + self.a * p[1] + self.ty]
    }

    /// The scale factor (template px per source px).
    pub fn scale(&self) -> f32 {
        (self.a * self.a + self.b * self.b).sqrt()
    }

    pub fn inverse(&self) -> Similarity {
        let d = (self.a * self.a + self.b * self.b).max(1e-12);
        let (a, b) = (self.a / d, -self.b / d);
        Similarity { a, b, tx: -(a * self.tx - b * self.ty), ty: -(b * self.tx + a * self.ty) }
    }

    /// The least-squares similarity taking `src` onto `dst` (Umeyama 1991, no reflection).
    pub fn estimate(src: &[[f32; 2]], dst: &[[f32; 2]]) -> Option<Similarity> {
        let n = src.len().min(dst.len());
        if n < 2 {
            return None;
        }
        let mean = |v: &[[f32; 2]]| {
            let (x, y) = v[..n].iter().fold((0f64, 0f64), |(x, y), p| (x + p[0] as f64, y + p[1] as f64));
            (x / n as f64, y / n as f64)
        };
        let (sx, sy) = mean(src);
        let (dx, dy) = mean(dst);
        // For a similarity, the least-squares a and b reduce to sums over centred points.
        let (mut num_a, mut num_b, mut den) = (0f64, 0f64, 0f64);
        for k in 0..n {
            let (px, py) = (src[k][0] as f64 - sx, src[k][1] as f64 - sy);
            let (qx, qy) = (dst[k][0] as f64 - dx, dst[k][1] as f64 - dy);
            num_a += px * qx + py * qy;
            num_b += px * qy - py * qx;
            den += px * px + py * py;
        }
        if den < 1e-9 {
            return None;
        }
        let (a, b) = (num_a / den, num_b / den);
        let tx = dx - (a * sx - b * sy);
        let ty = dy - (b * sx + a * sy);
        let s = Similarity { a: a as f32, b: b as f32, tx: tx as f32, ty: ty as f32 };
        (s.scale().is_finite() && s.scale() > 0.0).then_some(s)
    }
}

/// The 112×112 crop of the face whose five points (in `img` px, image-left first) are `pts`.
/// Faces much larger than the crop are first shrunk with an area filter, so the crop doesn't alias.
pub fn crop(img: &RgbImage, pts: &[[f32; 2]; 5]) -> Option<RgbImage> {
    let m = Similarity::estimate(pts, &TEMPLATE)?;
    let s = m.scale();
    if s >= 0.5 {
        return Some(warp(img, &m.inverse()));
    }
    // Shrink the region the crop comes from to about the crop's scale first.
    let inv = m.inverse();
    let corners = [[0.0, 0.0], [SIDE as f32, 0.0], [0.0, SIDE as f32], [SIDE as f32, SIDE as f32]].map(|c| inv.apply(c));
    let (x0, x1) = corners.iter().fold((f32::MAX, f32::MIN), |(l, h), c| (l.min(c[0]), h.max(c[0])));
    let (y0, y1) = corners.iter().fold((f32::MAX, f32::MIN), |(l, h), c| (l.min(c[1]), h.max(c[1])));
    let x0 = (x0.floor().max(0.0) as u32).min(img.width().saturating_sub(1));
    let y0 = (y0.floor().max(0.0) as u32).min(img.height().saturating_sub(1));
    let x1 = (x1.ceil().max(0.0) as u32).clamp(x0 + 1, img.width());
    let y1 = (y1.ceil().max(0.0) as u32).clamp(y0 + 1, img.height());
    let region = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
    let k = (s * 1.5).min(1.0); // keep a little more detail than the crop needs
    let (w, h) = (((x1 - x0) as f32 * k).round().max(1.0) as u32, ((y1 - y0) as f32 * k).round().max(1.0) as u32);
    let small = crate::preview::resize(&region, w, h, fast_image_resize::FilterType::Box);
    let (kx, ky) = (w as f32 / (x1 - x0) as f32, h as f32 / (y1 - y0) as f32);
    let moved: Vec<[f32; 2]> = pts.iter().map(|p| [(p[0] - x0 as f32) * kx, (p[1] - y0 as f32) * ky]).collect();
    let m2 = Similarity::estimate(&moved, &TEMPLATE)?;
    Some(warp(&small, &m2.inverse()))
}

/// Sample the crop: each output pixel centre through `inv` (crop → image), bilinear, edge
/// pixels repeated outside the picture (OpenCV's warpAffine with a constant border puts black
/// there; repeating keeps faces at the frame edge closer to what the model saw in training).
fn warp(img: &RgbImage, inv: &Similarity) -> RgbImage {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let raw = img.as_raw();
    let mut out = RgbImage::new(SIDE, SIDE);
    for v in 0..SIDE {
        for u in 0..SIDE {
            // OpenCV maps integer pixel coordinates (no half-pixel shift); so do we.
            let [x, y] = inv.apply([u as f32, v as f32]);
            let (x0, y0) = (x.floor() as i32, y.floor() as i32);
            let (fx, fy) = (x - x0 as f32, y - y0 as f32);
            let mut acc = [0f32; 3];
            for (yy, wy) in [(y0, 1.0 - fy), (y0 + 1, fy)] {
                for (xx, wx) in [(x0, 1.0 - fx), (x0 + 1, fx)] {
                    let (cx, cy) = (xx.clamp(0, w - 1), yy.clamp(0, h - 1));
                    let i = (cy * w + cx) as usize * 3;
                    let k = wx * wy;
                    acc[0] += raw[i] as f32 * k;
                    acc[1] += raw[i + 1] as f32 * k;
                    acc[2] += raw[i + 2] as f32 * k;
                }
            }
            out.put_pixel(u, v, Rgb(acc.map(|c| c.round().clamp(0.0, 255.0) as u8)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_recovers_a_known_similarity() {
        let t = Similarity { a: 0.8 * 0.3f32.cos(), b: 0.8 * 0.3f32.sin(), tx: 12.0, ty: -7.0 };
        let src: Vec<[f32; 2]> = TEMPLATE.iter().map(|p| [p[0] * 3.0 + 100.0, p[1] * 2.9 + 40.0]).collect();
        let dst: Vec<[f32; 2]> = src.iter().map(|&p| t.apply(p)).collect();
        let e = Similarity::estimate(&src, &dst).unwrap();
        for (a, b) in [(e.a, t.a), (e.b, t.b), (e.tx, t.tx), (e.ty, t.ty)] {
            assert!((a - b).abs() < 1e-3, "{e:?} vs {t:?}");
        }
        let back = e.inverse().apply(e.apply([5.0, 9.0]));
        assert!((back[0] - 5.0).abs() < 1e-3 && (back[1] - 9.0).abs() < 1e-3);
        assert!(Similarity::estimate(&[[1.0, 1.0]; 5], &TEMPLATE).is_none());
    }

    /// A face drawn at 4× and rotated lands on the template: its marks end up where the template
    /// puts them, at any size (the big one goes through the area-filter path).
    #[test]
    fn crop_puts_the_points_on_the_template() {
        for (scale, angle) in [(1.5f32, 0.0f32), (4.0, 0.4), (0.8, -0.2)] {
            let (c, s) = (angle.cos(), angle.sin());
            let place = |p: [f32; 2]| [200.0 + scale * (p[0] * c - p[1] * s), 150.0 + scale * (p[0] * s + p[1] * c)];
            let mut img = RgbImage::from_pixel(1000, 900, Rgb([40, 40, 40]));
            let pts = TEMPLATE.map(place);
            // A bright dot at each point, sized with the face.
            let r = (scale * 2.5).max(2.0) as i32;
            for p in pts {
                for dy in -r..=r {
                    for dx in -r..=r {
                        let (x, y) = (p[0] as i32 + dx, p[1] as i32 + dy);
                        if dx * dx + dy * dy <= r * r && x >= 0 && y >= 0 && x < 1000 && y < 900 {
                            img.put_pixel(x as u32, y as u32, Rgb([250, 250, 250]));
                        }
                    }
                }
            }
            let out = crop(&img, &pts).unwrap();
            assert_eq!(out.dimensions(), (SIDE, SIDE));
            for t in TEMPLATE {
                let px = out.get_pixel(t[0].round() as u32, t[1].round() as u32);
                assert!(px[0] > 150, "scale {scale} angle {angle}: point {t:?} is {px:?}");
            }
            // Between the eyes there's no dot.
            assert!(out.get_pixel(56, 40)[0] < 100);
        }
    }
}
