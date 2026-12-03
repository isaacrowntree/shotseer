//! A render's frame: the geometric steps every layer of a render goes through, written once.
//!
//! A render carries **layers** ([`Layers`]): the picture ([`Layer::Light`]) and, from a raw develop,
//! the HDR gain plane ([`Layer::Ratio`], ADR 0029). [`Placement::place`] is the one list of steps
//! (orientation and the edit's quarter turns, dust, the lens, straighten and crop), each step one
//! generic function for every pixel layout ([`Px`]): `preview::orient`, `lens::correct`,
//! `develop::geometry`, `preview::resize`. A new geometric step, or a fix to one, is a line in
//! [`Placement::place`] or a change inside its function, and every layer, of every render (exports,
//! Publish, Copy picture, `siftshot render`, the Edit preview's CPU path), takes it. What a step does
//! only to light (dust, the vignetting gain) asks the layer ([`Layer`]), never the caller.
//!
//! The GPU preview (`develop::gpu`) samples each layer through the same mapping in its shader
//! (`baseAt`); its source layers arrive unplaced.

use super::{Edit, geometry, spots};
use crate::preview::{Buf, Layer, Px};
use image::{GrayImage, RgbImage};
use std::path::Path;

/// What places a render's layers: its photo, orientation (the stored one turned by the edit's
/// quarter turns: `preview::turn`), edit and whether its pixels are siftshot's raw develop (the lens
/// correction differs: `lens::correction`).
pub struct Placement<'a> {
    pub path: &'a Path,
    pub orientation: u16,
    pub edit: &'a Edit,
    pub developed: bool,
}

impl Placement<'_> {
    /// One layer through the render's geometry, in order. Every layer of every render comes through
    /// here: add a geometric step here and all of them take it.
    pub fn place<P: Px>(&self, img: Buf<P>, layer: Layer) -> Buf<P> {
        let e = self.edit;
        let mut img = crate::preview::orient(img, self.orientation);
        // Dust first, on the sensor's own pixels (spots are in sensor coordinates; light only).
        if layer == Layer::Light
            && let Some(rgb) = P::as_rgb_mut(&mut img)
        {
            spots(rgb, e, self.orientation);
        }
        // Then the lens, then straighten and crop act on the corrected frame.
        let img = crate::lens::apply(self.path, e.lens, img, self.developed, layer);
        let g = e.sanitize();
        // No straighten or crop: the corrected image is the output (no full-size copy).
        if g.angle == 0.0 && g.crop.is_none() { img } else { geometry(&img, e) }
    }
}

/// A render's layers, which every step moves together. Add a layer here (a field, and a line in
/// [`Layers::place`] and [`Layers::resize`]); the steps themselves don't change.
pub struct Layers {
    pub picture: RgbImage,
    /// The HDR gain plane (`rawdev::gain_code`s), the picture's size, when the render wants HDR.
    pub gain: Option<GrayImage>,
}

impl Layers {
    /// Every layer through [`Placement::place`].
    pub fn place(self, p: &Placement) -> Layers {
        Layers { picture: p.place(self.picture, Layer::Light), gain: self.gain.map(|g| p.place(g, Layer::Ratio)) }
    }

    /// Every layer resized to `w`×`h` (Lanczos3; the output size of a render that leaves Siftshot).
    pub fn resize(self, w: u32, h: u32) -> Layers {
        let to = |d: (u32, u32)| d != (w, h);
        let filter = fast_image_resize::FilterType::Lanczos3;
        Layers {
            picture: if to(self.picture.dimensions()) { crate::preview::resize(&self.picture, w, h, filter) } else { self.picture },
            gain: self.gain.map(|g| if to(g.dimensions()) { crate::preview::resize(&g, w, h, filter) } else { g }),
        }
    }
}

#[cfg(test)]
mod tests;
