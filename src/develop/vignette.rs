//! Vignette (Lightroom's Effects › Post-Crop Vignetting, Highlight Priority) on the cropped output:
//! LightCraft's own, from `craft-develop` (`camera_raw::per_pixel(..).vignette`: the shape, its
//! falloff and the Highlights protection, as LightCraft renders Lightroom's `crs:PostCropVignette*`),
//! applied here to the finished picture before Mist and Halation, on its display values as craft-develop
//! does (its develop works on the document's encoded values); craft-develop's
//! loop that applies it is private, so its few lines are mirrored in [`Vignette::apply`] and in the
//! Edit view's preview (`gpu/shaders/develop.wgsl` `vignette`). Siftshot's sliders are centred on zero:
//! Midpoint and Feather −100…100 are Lightroom's 0…100 around its default 50. Amount zero changes
//! nothing, so the tool needs no process version.

use super::Edit;
use craft_develop::camera_raw::{self, CameraRaw, DevelopInputs};

/// One render's vignette on its output (craft-develop's shape for that size).
#[derive(Debug, Clone)]
pub struct Vignette(camera_raw::Vignette);

impl Vignette {
    /// None when Amount is zero (the others only shape it).
    pub fn new(e: &Edit, w: u32, h: u32) -> Option<Vignette> {
        if e.vignette == 0.0 {
            return None;
        }
        let mut p = CameraRaw::default();
        p.vignette_amount = e.vignette.clamp(-100.0, 100.0);
        p.vignette_midpoint = lightroom(e.vignette_mid);
        p.vignette_roundness = e.vignette_round.clamp(-100.0, 100.0);
        p.vignette_feather = lightroom(e.vignette_feather);
        p.vignette_highlights = e.vignette_highlights.clamp(0.0, 100.0);
        let (w, h) = (w.max(1) as usize, h.max(1) as usize);
        camera_raw::per_pixel(&p, &DevelopInputs::default(), w, h, true, None)?.vignette.map(Vignette)
    }

    /// The GPU's uniforms: (amount, highlights, power, 0), (centre x, y, axes x, y), (edge0, edge1, 0, 0).
    pub fn uniforms(&self) -> [f32; 12] {
        let v = &self.0;
        [v.amount, v.highlights, v.power, 0.0, v.centre[0], v.centre[1], v.axes[0], v.axes[1], v.edges[0], v.edges[1], 0.0, 0.0]
    }

    /// How much of it reaches output pixel (x, y) (pixel centres): craft-develop's mask.
    pub fn weight(&self, x: f32, y: f32) -> f32 {
        let v = &self.0;
        let (dx, dy) = (((x - v.centre[0]) / v.axes[0]).abs(), ((y - v.centre[1]) / v.axes[1]).abs());
        let r = (dx.powf(v.power) + dy.powf(v.power)).powf(1.0 / v.power);
        smoothstep(v.edges[0], v.edges[1], r)
    }

    /// A display-space colour (0…1) at output pixel (x, y), vignetted (craft-develop's Highlight Priority:
    /// a gain on the display values, bright areas let through a darkening by Highlights).
    pub fn apply(&self, c: [f32; 3], x: f32, y: f32) -> [f32; 3] {
        let c = c.map(|v| v.clamp(0.0, 1.0));
        let m = self.weight(x, y);
        if m <= 0.0 {
            return c;
        }
        let (amt, hl) = (self.0.amount, self.0.highlights);
        let mut k = (amt * 2.0 * m).exp2();
        if amt < 0.0 && hl > 0.0 {
            let l = (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).clamp(0.0, 1.0);
            k += (1.0 - k) * smoothstep(0.6, 1.0, l) * hl;
        }
        c.map(|v| (v * k).clamp(0.0, 1.0))
    }
}

/// Siftshot's −100…100 (0: Lightroom's default) as Lightroom's 0…100 (50).
fn lightroom(v: f32) -> f32 {
    50.0 + v.clamp(-100.0, 100.0) / 2.0
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(e: &Edit, x: f32, y: f32) -> f32 {
        Vignette::new(e, 300, 200).unwrap().apply([0.5; 3], x, y)[0]
    }

    #[test]
    fn darkens_the_corners_and_leaves_the_middle() {
        let e = Edit { vignette: -60.0, ..Default::default() };
        assert_eq!(at(&e, 150.0, 100.0), 0.5, "the middle is untouched");
        let corner = at(&e, 0.5, 0.5);
        assert!(corner < 0.35, "a corner is darker: {corner}");
        let edge = at(&e, 150.0, 0.5);
        // At the default Midpoint an edge's middle is already at full strength (as Lightroom's).
        assert!(corner <= edge && edge < 0.5, "an edge's middle too: {edge}");
        let inner = at(&e, 150.0, 40.0);
        assert!(inner > edge && inner < 0.5, "less towards the middle: {inner}");
        assert!(Vignette::new(&Edit { vignette_mid: 40.0, ..Default::default() }, 300, 200).is_none(), "no Amount, no vignette");
    }

    #[test]
    fn lightens_shapes_and_lets_highlights_through() {
        assert!(at(&Edit { vignette: 80.0, ..Default::default() }, 0.5, 0.5) > 0.7, "lightened");
        // A later midpoint and a harder falloff reach less of the frame.
        let soft = Edit { vignette: -60.0, ..Default::default() };
        let late = Edit { vignette: -60.0, vignette_mid: 60.0, vignette_feather: -60.0, ..Default::default() };
        assert!(at(&late, 40.0, 30.0) >= at(&soft, 40.0, 30.0));
        // Highlights: a bright corner keeps more of its light.
        let hl = Edit { vignette: -80.0, vignette_highlights: 100.0, ..Default::default() };
        let bright = |e: &Edit| Vignette::new(e, 300, 200).unwrap().apply([0.98; 3], 0.5, 0.5)[0];
        assert!(bright(&hl) > bright(&Edit { vignette_highlights: 0.0, ..hl.clone() }));
    }

    /// The same picture as craft-develop's own develop of a grey frame, Highlight Priority.
    #[test]
    fn matches_craft_develop() {
        let (w, h) = (60usize, 40usize);
        let e = Edit { vignette: -70.0, vignette_mid: -30.0, vignette_round: 40.0, vignette_feather: 20.0, ..Default::default() };
        let mut p = CameraRaw::default();
        p.vignette_amount = -70.0;
        p.vignette_midpoint = 35.0;
        p.vignette_roundness = 40.0;
        p.vignette_feather = 60.0;
        let mut px = vec![[0.5f32, 0.5, 0.5, 1.0]; w * h];
        camera_raw::develop(&mut px, w, h, &p, &DevelopInputs::default(), true);
        let v = Vignette::new(&e, w as u32, h as u32).unwrap();
        for (i, q) in px.iter().enumerate() {
            let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
            let mine = v.apply([0.5; 3], x, y)[0];
            assert!((q[0] - mine).abs() < 1e-3, "pixel {i}: craft {} vs {mine}", q[0]);
        }
    }
}
