//! Vignette (Lightroom's Effects › Post-Crop Vignetting, Highlight Priority) on the cropped output,
//! before Mist and Halation. The gain and the Highlights protection are LightCraft's (`craft-develop`'s
//! Highlight Priority loop, on display values: mirrored in [`Vignette::apply`] and the Edit view's
//! preview, `gpu/shaders/develop.wgsl` `vignette`); the shape is Lightroom's, not craft-develop's (whose
//! falloff ends at 82% of the way to the edge at the defaults, so edges and corners darken alike): the
//! falloff runs to the corners, an edge's middle about half, the centre untouched (see [`Vignette::new`]). Shotseer's sliders are centred on zero:
//! Midpoint and Feather −100…100 are Lightroom's 0…100 around its default 50. Amount zero changes
//! nothing, so the tool needs no process version.

use super::Edit;

/// One render's vignette on its output.
#[derive(Debug, Clone)]
pub struct Vignette {
    amount: f32,
    highlights: f32,
    centre: [f32; 2],
    axes: [f32; 2],
    power: f32,
    edges: [f32; 2],
}

impl Vignette {
    /// None when Amount is zero (the others only shape it). Lightroom's shape: the distance is measured
    /// so the corners are at 1 (Roundness 0 an ellipse of the frame's aspect through the corners, +100 a
    /// circle through them, −100 towards a rounded rectangle); Midpoint 0 (Lightroom's 50) puts the
    /// middle of the falloff at 0.7, so the corners take it all, an edge's middle about half and the
    /// centre nothing; Feather 0 (Lightroom's 50) spreads the falloff over 0.4…1.
    pub fn new(e: &Edit, w: u32, h: u32) -> Option<Vignette> {
        if e.vignette == 0.0 {
            return None;
        }
        let mid = lightroom(e.vignette_mid) / 100.0;
        let feather = lightroom(e.vignette_feather) / 100.0;
        let round = e.vignette_round.clamp(-100.0, 100.0) / 100.0;
        let (cx, cy) = (w.max(1) as f32 / 2.0, h.max(1) as f32 / 2.0);
        let power = 2.0 + (-round).max(0.0) * 6.0;
        // The frame's own aspect, scaled so its corner is at 1 for this power.
        let corner = 2f32.powf(1.0 / power);
        let (mut ax, mut ay) = (cx * corner, cy * corner);
        if round > 0.0 {
            let d = cx.hypot(cy);
            ax += (d - ax) * round;
            ay += (d - ay) * round;
        }
        let centre = 0.3 + 0.8 * mid;
        let half = 0.04 + 0.52 * feather;
        Some(Vignette {
            amount: e.vignette.clamp(-100.0, 100.0) / 100.0,
            highlights: e.vignette_highlights.clamp(0.0, 100.0) / 100.0,
            centre: [cx, cy],
            axes: [ax, ay],
            power,
            edges: [(centre - half).max(0.0), centre + half],
        })
    }

    /// The GPU's uniforms: (amount, highlights, power, 0), (centre x, y, axes x, y), (edge0, edge1, 0, 0).
    pub fn uniforms(&self) -> [f32; 12] {
        let v = self;
        [v.amount, v.highlights, v.power, 0.0, v.centre[0], v.centre[1], v.axes[0], v.axes[1], v.edges[0], v.edges[1], 0.0, 0.0]
    }

    /// How much of it reaches output pixel (x, y) (pixel centres): craft-develop's mask.
    pub fn weight(&self, x: f32, y: f32) -> f32 {
        let v = self;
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
        let (amt, hl) = (self.amount, self.highlights);
        let mut k = (amt * 2.0 * m).exp2();
        if amt < 0.0 && hl > 0.0 {
            let l = (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).clamp(0.0, 1.0);
            k += (1.0 - k) * smoothstep(0.6, 1.0, l) * hl;
        }
        c.map(|v| (v * k).clamp(0.0, 1.0))
    }
}

/// Shotseer's −100…100 (0: Lightroom's default) as Lightroom's 0…100 (50).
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
        assert_eq!(at(&e, 150.0, 70.0), 0.5, "and around it");
        let corner = at(&e, 0.5, 0.5);
        assert!(corner < 0.25, "a corner takes it all: {corner}");
        // As Lightroom's defaults: an edge's middle about half way, darker towards the corners.
        let edge = at(&e, 150.0, 0.5);
        assert!(corner < edge && edge > 0.3 && edge < 0.45, "an edge's middle about half: {edge}");
        let near = at(&e, 40.0, 0.5);
        assert!(near < edge && near > corner, "darker towards the corners: {near}");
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
}
