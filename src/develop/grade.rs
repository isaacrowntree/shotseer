//! Process 2's grading tools (ADR 0019 addendum, stream AIEDIT): the subject mask, Blacks, Highlight
//! roll-off, purple/magenta saturation and luminance, skin luminance. The maths is the prototype the
//! owner approved on real frames (docs/research/aiedit/prototype-grade.py), per pixel, mirrored in
//! `src/develop/gpu` (the Edit view's shaders):
//!
//! - in linear light, after exposure and white balance: the mask darkens outside the subjects
//!   (`2^(−ev·m)`, `m` a smoothstep from the ellipse's feathered inside to its edge, the least of all
//!   ellipses), Blacks scales tones below `floor` (channel mean), the roll-off compresses each channel
//!   above `knee` (`knee + over / (1 + 3·k·over / (1 − knee))`);
//! - in display space, after contrast: purple (hue bands 275° ± 40, 310° ± 35) saturation and value,
//!   skin (25° ± 25, saturation above 0.12) value, the hue kept.
//!
//! Units: the sliders are the prototype's fractions × 100 (`purple_sat` −25 = −0.25), Blacks is the
//! prototype's `blacks` negated (its 0.4 pull is −40), Highlight roll-off is its `highlights` × 100.

use super::{Edit, Process};
use serde::{Deserialize, Serialize};

/// Ellipses kept per mask.
pub const MAX_ELLIPSES: usize = 8;

/// One subject's ellipse, in the cropped output: centre as fractions of its width and height,
/// radii as shares of its long edge, `feather` the share of the radius over which the darkening
/// fades in (0: a hard edge), `angle` its turn in degrees, clockwise (`rx` along the turned x axis;
/// 0: upright, the usual case: a face keep-out mapped through a straighten comes out turned).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Ellipse {
    pub cx: f32,
    pub cy: f32,
    pub rx: f32,
    pub ry: f32,
    #[serde(default = "feather")]
    pub feather: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[specta(optional)]
    pub angle: f32,
}

fn feather() -> f32 {
    0.6
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// An angle in degrees as −180…180 (NaN: 0).
pub(crate) fn wrap_deg(a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let w = (a + 180.0).rem_euclid(360.0) - 180.0;
    if w == -180.0 { 180.0 } else { w }
}

/// The subject mask: everything outside every ellipse is darkened by `ev` stops (a vignette
/// centred on the people). The face keep-outs (process 3) are the faces Pop and Sheen leave alone:
/// Sheen is for long hair, never faces or the wisps at their edge.
///
/// Keep-outs live in `keepouts`, in the **upright photo** (before the edit's quarter turns,
/// straighten and crop: centre as fractions of its width and height, radii as shares of its long
/// edge, `angle` clockwise), so a later turn or crop never moves them off the faces; every render
/// maps them into its output (`keepout::resolve`, mirrored in the GPU preview's uniforms, lib/gpu/geometry.ts). `faces` are keep-outs in
/// the cropped output's coordinates, as edits before stream AUTOFACE stored them (and as an agent may
/// still send them: `suggest` moves them into `keepouts` for the geometry they were made in); they
/// render where they are, and become `keepouts` when the edit is read (`keepout::migrate`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Mask {
    pub ellipses: Vec<Ellipse>,
    /// Darkening outside, in EV (0…4; negative brightens the surround, −2 at most).
    pub ev: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub faces: Vec<Ellipse>,
    /// Face keep-outs in the upright photo (see above).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub keepouts: Vec<Ellipse>,
    /// What is lifted: the ellipses (the default), or the people Vision outlines as well (`matte`;
    /// stream AUTOFACE: the lift follows the person, not only an ellipse).
    #[serde(default, skip_serializing_if = "SubjectShape::is_ellipses")]
    #[specta(optional)]
    pub subject: SubjectShape,
    /// In `people` mode, who the lift follows (stream AUTOFIX, `develop::people`): a point on each
    /// person in the upright photo with their role; the subjects and partners are lifted, the crowd
    /// stays in the falloff. Empty: everyone the matte finds (edits made before this).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub people: Vec<super::people::PersonRole>,
    /// The person matte placed in a render's output (`matte::resolve`): never saved.
    #[serde(skip)]
    #[specta(skip)]
    #[schemars(skip)]
    pub matte: Option<std::sync::Arc<super::matte::Placed>>,
}

/// What a subject mask lifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubjectShape {
    /// Its ellipses.
    #[default]
    Ellipses,
    /// Its ellipses and the people's outline (the person matte, `matte`), on a Mac; elsewhere its
    /// ellipses.
    People,
}

impl SubjectShape {
    fn is_ellipses(&self) -> bool {
        *self == SubjectShape::Ellipses
    }
}

impl Mask {
    /// Values in range, NaN out; None when nothing is left (no ellipse, or no darkening).
    pub fn sanitize(&self) -> Option<Mask> {
        self.sanitize_keep(false)
    }

    /// [`Mask::sanitize`]; with `flat`, a mask that darkens nothing is kept (it still says where
    /// Pop and Sheen act, process 3).
    pub fn sanitize_keep(&self, flat: bool) -> Option<Mask> {
        let f = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        let clean = |list: &[Ellipse]| -> Vec<Ellipse> {
            list.iter()
                .filter(|e| [e.cx, e.cy, e.rx, e.ry].iter().all(|v| v.is_finite()))
                .take(MAX_ELLIPSES)
                .map(|e| Ellipse {
                    cx: f(e.cx, -0.5, 1.5, 0.5),
                    cy: f(e.cy, -0.5, 1.5, 0.5),
                    rx: f(e.rx, 0.01, 2.0, 0.3),
                    ry: f(e.ry, 0.01, 2.0, 0.3),
                    feather: f(e.feather, 0.0, 1.0, 0.6),
                    angle: wrap_deg(e.angle),
                })
                .collect()
        };
        let (ellipses, faces, keepouts) = (clean(&self.ellipses), clean(&self.faces), clean(&self.keepouts));
        let ev = f(self.ev, -2.0, 4.0, 0.0);
        (!ellipses.is_empty() && (ev != 0.0 || flat)).then_some(Mask {
            ellipses,
            ev,
            faces,
            keepouts,
            subject: self.subject,
            people: self.people.iter().filter(|p| p.at.iter().all(|v| v.is_finite())).take(32).copied().collect(),
            matte: self.matte.clone(),
        })
    }

    /// How much of the falloff applies at a point of a `w`×`h` output (pixels): 0 inside a
    /// subject, 1 outside them all. A `people` mask with its matte placed: `e·(1 − P)`, the
    /// ellipses' `e` away from the lifted people (`P`), smoothly.
    pub fn weight(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        let e = outside(&self.ellipses, x, y, w, h);
        match &self.matte {
            Some(m) if self.subject == SubjectShape::People => e * (1.0 - m.person(x, y, w, h)),
            _ => e,
        }
    }

    /// How far (EV) the mask darkens a point: its falloff (`ev` × [`Mask::ease`] × [`Mask::weight`])
    /// and, where the lift is (`1 − weight`: the lifted people and the ellipses' inside), what is
    /// taken back for the people there being bright already (`matte::tame`, the same over each
    /// one's whole body and carried smoothly round them).
    pub fn darkening(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        let wt = self.weight(x, y, w, h);
        let fall = self.ev * self.ease(x, y, w, h) * wt;
        match &self.matte {
            Some(m) if self.subject == SubjectShape::People => {
                let (_, _, code) = m.all(x, y, w, h);
                fall + (1.0 - wt) * super::matte::tame(code, self.ev, m.exposure, m.knee)
            }
            _ => fall,
        }
    }

    /// The share of the falloff (`ev`) that applies at a point: 1, but in `people` mode with its
    /// matte placed it eases where the surroundings are lit (`matte::ease`), so a lit background
    /// doesn't read as a heavy vignette or a cut-out.
    pub fn ease(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        match &self.matte {
            Some(m) if self.subject == SubjectShape::People => super::matte::ease(m.both(x, y, w, h).1),
            _ => 1.0,
        }
    }

    /// How much Pop reaches a point for the outline's sake: held back on the outline's band where
    /// the surroundings are lit (`matte::pop_hold`); 1 otherwise.
    pub fn pop_hold(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        match &self.matte {
            Some(m) if self.subject == SubjectShape::People => {
                let (p, d) = m.both(x, y, w, h);
                super::matte::pop_hold(p, d)
            }
            _ => 1.0,
        }
    }

    /// How far a point is from every face (0 inside one, 1 clear of them all); 1 without faces.
    pub fn face_weight(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        outside(&self.faces, x, y, w, h)
    }
}

/// 0 inside any of `ells` (feathered), 1 outside them all, at a point of a `w`×`h` output.
fn outside(ells: &[Ellipse], x: f32, y: f32, w: f32, h: f32) -> f32 {
    let l = w.max(h);
    let mut m = 1f32;
    for e in ells {
        let (mut px, mut py) = (x - e.cx * w, y - e.cy * h);
        if e.angle != 0.0 {
            // Into the ellipse's own axes: its x axis points along `angle` (clockwise, y down).
            let (s, c) = e.angle.to_radians().sin_cos();
            (px, py) = (px * c + py * s, -px * s + py * c);
        }
        let dx = px / (e.rx * l);
        let dy = py / (e.ry * l);
        let r = (dx * dx + dy * dy).sqrt();
        let t = if e.feather > 0.0 {
            ((r - 1.0) / e.feather + 1.0).clamp(0.0, 1.0)
        } else if r > 1.0 {
            1.0
        } else {
            0.0
        };
        m = m.min(t * t * (3.0 - 2.0 * t));
    }
    m
}

/// How much a display-space colour (0…1) reads as skin: the orange hue band with some saturation, as
/// Skin luminance uses it (mirrored in develop::gpu's shaders, `skinW`). With the colour's HSV saturation.
pub fn skin_weight(c: [f32; 3]) -> (f32, f32) {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let d = mx - mn + 1e-9;
    let h = if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } * 60.0;
    let s = if mx > 0.0 { (mx - mn) / (mx + 1e-9) } else { 0.0 };
    (band(h, 25.0, 25.0) * ((s - 0.12) / 0.2).clamp(0.0, 1.0), s)
}

/// Hue band weight: 1 at `centre`, 0 from `width` degrees away (wrapping).
fn band(h: f32, centre: f32, width: f32) -> f32 {
    let d = ((h - centre + 180.0).rem_euclid(360.0) - 180.0).abs();
    (1.0 - d / width).clamp(0.0, 1.0)
}

/// One edit's grading, ready to apply per pixel of a `w`×`h` output.
pub struct Grade {
    mask: Option<Mask>,
    w: f32,
    h: f32,
    blacks: f32,
    rolloff: f32,
    knee: f32,
    floor: f32,
    psat: f32,
    plum: f32,
    slum: f32,
    ssat: f32,
    shue: f32,
}

impl Grade {
    pub fn new(e: &Edit, p: &Process, w: u32, h: u32) -> Grade {
        Grade {
            mask: e.mask.as_ref().and_then(|m| m.sanitize_keep(e.keeps_flat_mask())),
            w: w.max(1) as f32,
            h: h.max(1) as f32,
            blacks: e.blacks / 100.0,
            rolloff: e.rolloff / 100.0,
            knee: p.knee,
            floor: p.floor,
            psat: e.purple_sat / 100.0,
            plum: e.purple_lum / 100.0,
            slum: e.skin_lum / 100.0,
            ssat: e.skin_sat / 100.0,
            shue: e.skin_hue / 100.0,
        }
    }

    /// Linear light, at output pixel centre (`x`, `y`): mask, blacks, roll-off.
    #[inline]
    pub fn linear(&self, c: [f32; 3], x: f32, y: f32) -> [f32; 3] {
        self.linear_in(c, x, y, 1.0)
    }

    /// [`Grade::linear`] for a rendition whose white is `room` times SDR white (the HDR rendition,
    /// ADR 0029: `rawdev::fit::HDR_STOPS`): the roll-off eases lights into that range instead of under
    /// SDR white (its knee and its reach scale with it); 1 is the SDR rendition.
    #[inline]
    pub fn linear_in(&self, mut c: [f32; 3], x: f32, y: f32, room: f32) -> [f32; 3] {
        if let Some(m) = &self.mask {
            let k = (-m.darkening(x, y, self.w, self.h)).exp2();
            c = c.map(|v| v * k);
        }
        if self.blacks != 0.0 {
            let lum = (c[0] + c[1] + c[2]) / 3.0;
            let k = 1.0 + self.blacks * (1.0 - lum / self.floor).clamp(0.0, 1.0);
            c = c.map(|v| v * k);
        }
        if self.rolloff != 0.0 {
            let (knee, k) = (self.knee * room, self.rolloff * 3.0 / ((1.0 - self.knee) * room));
            c = c.map(|v| if v > knee { knee + (v - knee) / (1.0 + k * (v - knee)) } else { v });
        }
        c
    }

    /// Display space (0…1 after contrast), at output pixel centre (`x`, `y`): purple saturation/value
    /// and skin value, hue kept; then skin saturation and hue on the people the person matte outlines,
    /// evenly over each whole person (`matte::resolve` places it for the skin sliders too): colour
    /// can't tell sunlit skin from a cabana roof or a sunset (all on skin's line), and the lift's
    /// ellipses left a reclining woman's legs orange while her torso lost it (the owner's golden-hour
    /// frames). Without a matte, by colour: [`skin_locus`].
    #[inline]
    pub fn display(&self, mut c: [f32; 3], x: f32, y: f32) -> [f32; 3] {
        if self.psat != 0.0 || self.plum != 0.0 || self.slum != 0.0 {
            c = hsv_adjust(c.map(|v| v.clamp(0.0, 1.0)), self.psat, self.plum, self.slum);
        }
        if self.ssat != 0.0 || self.shue != 0.0 {
            let c0 = c.map(|v| v.clamp(0.0, 1.0));
            let on = match self.mask.as_ref().and_then(|m| m.matte.as_ref()) {
                Some(m) => m.person(x, y, self.w, self.h),
                None => skin_locus(c0),
            };
            if on > 0.0 {
                c = skin_tone(c0, self.ssat, self.shue, on);
            }
        }
        c
    }
}

/// The prototype's HSV step with the hue held: a channel is `v − v·s·k` with `k` fixed by the hue,
/// so the new one is `v' − (v'·s')/(v·s)·(v − c)`. Mirrored in develop::gpu's shaders (`hsvAdjust`).
pub fn hsv_adjust(c: [f32; 3], psat: f32, plum: f32, slum: f32) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let d = mx - mn + 1e-9;
    let h = if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } * 60.0;
    let s = if mx > 0.0 { (mx - mn) / (mx + 1e-9) } else { 0.0 };
    let purple = band(h, 275.0, 40.0).max(band(h, 310.0, 35.0));
    let skin = band(h, 25.0, 25.0) * ((s - 0.12) / 0.2).clamp(0.0, 1.0);
    let s2 = (s * (1.0 + psat * purple)).clamp(0.0, 1.0);
    let v2 = (mx * (1.0 + plum * purple) * (1.0 + slum * skin)).clamp(0.0, 1.0);
    let vs = mx * s;
    if vs <= 1e-9 {
        return [v2; 3];
    }
    let k = v2 * s2 / vs;
    c.map(|ch| v2 - k * (mx - ch))
}

/// Skin hue at ±100 (degrees of HSV hue, times the colour's [`skin_tone_weight`]).
pub const SKIN_HUE_DEG: f32 = 15.0;

/// How much a display colour (HSV hue `h` in degrees, saturation `s`) is skin for Skin saturation and
/// Skin hue: centred on 18° (skin on the owner's golden-hour frames measured 10–33°; the vectorscope's
/// skin line, 123°, is about 17° of HSV hue), 30° each way, and only with real saturation (full from
/// 0.4: those frames' skin measured 0.38–0.68), so a pale warm sky or sand moves less than skin does,
/// and only out of the shadows (HSV value `v` full from 0.35, none under 0.15: dark warm browns read as
/// saturated, and greying them washed the frame out; lit skin measured 0.4–0.75).
/// Skin luminance keeps its own band (`skin_weight`): process 2's, never retuned.
pub fn skin_tone_weight(h: f32, s: f32, v: f32) -> f32 {
    band(h, 18.0, 30.0) * ((s - 0.2) / 0.2).clamp(0.0, 1.0) * ((v - 0.15) / 0.2).clamp(0.0, 1.0)
}

/// How near a display colour (0…1) sits to skin's line in BT.601 YCbCr: 1 on it, fading to 0 at twice
/// its width. Skin of every tone lies along one narrow line there (darker skin: Cb up, Cr down
/// together; more saturated skin further along it), while warm surfaces that share skin's hue sit off
/// it to one side: a sunset's sky −8…−17, dry sand −9, wood −4 (measured), while skin spreads to the
/// other side as it reddens (the group of four's faces +3…+12 under golden light). From
/// color-grade-ai's `metrics::skin_score` (centre and axis; generous towards flushed and warm-lit skin,
/// tight towards khaki and amber), with full weight from −4 to +14 and none past −7.5 or +20: a cut-off
/// inside a face's own spread treated half of it and left the redder half, which read blotchy red.
/// Without its limit along the line, which leaves out the over-orange skin these sliders are for.
/// Mirrored in develop::gpu's shaders (`skinLocus`).
pub fn skin_locus(c: [f32; 3]) -> f32 {
    let [r, g, b] = c.map(|v| v * 255.0);
    let cb = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
    let cr = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
    let across = (cb - 112.0 + cr - 149.0) / std::f32::consts::SQRT_2;
    if across >= 0.0 { ((20.0 - across) / 6.0).clamp(0.0, 1.0) } else { ((7.5 + across) / 3.5).clamp(0.0, 1.0) }
}

/// Skin saturation and hue on a display colour (0…1): saturation scaled by `1 + ssat·w` and hue turned
/// by `shue·SKIN_HUE_DEG·w` degrees, value kept, `w` the colour's [`skin_tone_weight`] times `on`:
/// where the pixel is a person (the matte) or else on skin's line ([`skin_locus`]), see
/// [`Grade::display`]. Mirrored in develop::gpu's shaders (`skinTone`).
pub fn skin_tone(c: [f32; 3], ssat: f32, shue: f32, on: f32) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let d = mx - mn + 1e-9;
    let h = if mx == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } * 60.0;
    let s = if mx > 0.0 { (mx - mn) / (mx + 1e-9) } else { 0.0 };
    let w = skin_tone_weight(h, s, mx) * on;
    if w <= 0.0 {
        return c;
    }
    let s2 = (s * (1.0 + ssat * w)).clamp(0.0, 1.0);
    let h2 = (h + shue * SKIN_HUE_DEG * w).rem_euclid(360.0) / 60.0;
    let ch = mx * s2;
    let x = ch * (1.0 - (h2.rem_euclid(2.0) - 1.0).abs());
    let m = mx - ch;
    let (r, g, b) = match (h2.floor() as i32).rem_euclid(6) {
        0 => (ch, x, 0.0),
        1 => (x, ch, 0.0),
        2 => (0.0, ch, x),
        3 => (0.0, x, ch),
        4 => (x, 0.0, ch),
        _ => (ch, 0.0, x),
    };
    [r + m, g + m, b + m]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{Edit, PROCESS, process, tone};
    use image::RgbImage;

    fn hsv(c: [f32; 3]) -> (f32, f32, f32) {
        let mx = c[0].max(c[1]).max(c[2]);
        let mn = c[0].min(c[1]).min(c[2]);
        let d = mx - mn + 1e-9;
        let h = if mx == c[0] {
            ((c[1] - c[2]) / d).rem_euclid(6.0)
        } else if mx == c[1] {
            (c[2] - c[0]) / d + 2.0
        } else {
            (c[0] - c[1]) / d + 4.0
        } * 60.0;
        (h, (mx - mn) / mx.max(1e-9), mx)
    }

    /// A lift at 0 EV still carries the person matte the skin sliders follow: exports keep it as the
    /// Edit view's GPU does (`skinP`), so both treat skin over the whole person, not by colour.
    #[test]
    fn a_flat_mask_is_kept_for_the_skin_sliders() {
        let mask = Mask {
            ellipses: vec![Ellipse { cx: 0.5, cy: 0.5, rx: 0.2, ry: 0.3, feather: 0.6, angle: 0.0 }],
            ev: 0.0,
            ..Default::default()
        };
        let mut e = Edit { mask: Some(mask), ..Default::default() };
        let p = process(PROCESS);
        assert!(Grade::new(&e, p, 100, 100).mask.is_none(), "nothing uses it");
        assert!(e.sanitize().mask.is_none());
        e.skin_sat = -12.0;
        assert!(Grade::new(&e, p, 100, 100).mask.is_some());
        assert!(e.sanitize().mask.is_some());
    }

    /// The skin sliders move skin, never the warm surfaces around it (the owner: "the orange of the
    /// surroundings is now also dried up").
    #[test]
    fn skin_locus_keeps_the_sunset() {
        // Skin of every shade, over-orange included, against the warm surfaces of a golden-hour frame.
        for c in [[0.82, 0.52, 0.30], [0.9, 0.55, 0.3], [0.6, 0.4, 0.3], [0.92, 0.75, 0.65]] {
            assert!(skin_locus(c) > 0.9, "{c:?} is skin: {}", skin_locus(c));
        }
        for c in [[0.95, 0.65, 0.35], [0.98, 0.75, 0.45], [1.0, 0.85, 0.55], [0.80, 0.70, 0.55], [0.95, 0.6, 0.1]] {
            assert_eq!(skin_locus(c), 0.0, "{c:?} is a sunset, sand or amber");
        }
        assert_eq!(
            skin_tone([0.95, 0.65, 0.35], -0.6, -0.6, skin_locus([0.95, 0.65, 0.35])),
            [0.95, 0.65, 0.35],
            "the sunset keeps its orange"
        );
        // A face's own spread (+3…+12, the group of four) all gets the same weight: no blotches.
        for c in [[0.62, 0.36, 0.28], [0.70, 0.38, 0.30], [0.66, 0.42, 0.33]] {
            assert_eq!(skin_locus(c), 1.0, "{c:?} is red-lit skin");
        }
    }

    /// Skin saturation and hue (golden hour, 2026-12-06): zero changes nothing; orange skin loses
    /// saturation and turns towards red with its value kept; blue sky, grey, white and dark warm
    /// shadows are left alone; the weight fades out towards yellow and with little saturation.
    #[test]
    fn skin_tone_moves_skin_only() {
        let orange = [0.82, 0.52, 0.30]; // golden-hour skin: hue ≈ 25°, saturation ≈ 0.63
        assert_eq!(skin_tone(orange, 0.0, 0.0, skin_locus(orange)), orange);
        let (h0, s0, v0) = hsv(orange);
        let (h1, s1, v1) = hsv(skin_tone(orange, -0.5, 0.0, skin_locus(orange)));
        assert!((h1 - h0).abs() < 0.1 && (v1 - v0).abs() < 1e-5 && s1 < s0 * 0.7, "{h0} {s0} → {h1} {s1}");
        let (h2, s2, v2) = hsv(skin_tone(orange, 0.0, -0.6, skin_locus(orange)));
        let w = skin_tone_weight(h0, s0, v0);
        assert!((h2 - (h0 - 0.6 * SKIN_HUE_DEG * w)).abs() < 0.05 && (s2 - s0).abs() < 1e-4 && (v2 - v0).abs() < 1e-5, "{h0} → {h2}");
        for c in [[0.35, 0.55, 0.85], [0.5, 0.5, 0.5], [0.98, 0.97, 0.96], [0.12, 0.07, 0.04]] {
            assert_eq!(skin_tone(c, -0.6, -0.6, skin_locus(c)), c, "{c:?} isn't skin");
        }
        // The weight: full on skin's hues once saturated and lit, less towards yellow, none at 50°.
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        assert!(near(skin_tone_weight(18.0, 0.5, 0.6), 1.0) && near(skin_tone_weight(33.0, 0.5, 0.6), 0.5));
        assert_eq!(skin_tone_weight(48.0, 0.5, 0.6), 0.0);
        assert!(near(skin_tone_weight(18.0, 0.3, 0.6), 0.5));
        assert!(near(skin_tone_weight(18.0, 0.5, 0.25), 0.5));
        // Through an edit's render: only with the sliders set, and as process 2's grading.
        let e = Edit { skin_sat: -40.0, ..Default::default() };
        assert!(e.uses_grade() && e.sanitize().process >= crate::develop::GRADE_PROCESS);
        let img = RgbImage::from_pixel(4, 4, image::Rgb(orange.map(|v| (v * 255.0) as u8)));
        let mut out = img.clone();
        tone(&mut out, &e);
        let (_, so, _) = hsv(out.get_pixel(1, 1).0.map(|v| v as f32 / 255.0));
        assert!(so < s0 * 0.75, "rendered saturation {so} from {s0}");
    }

    /// The prototype's `grade()` (docs/research/aiedit/prototype-grade.py), line for line in Rust:
    /// the reference the develop maths must match. Its parameters, as the prototype names them.
    #[derive(Default, Clone, Copy)]
    struct Proto {
        ev: f32,
        highlights: f32,
        blacks: f32,
        purple_sat: f32,
        purple_lum: f32,
        skin_lum: f32,
        vignette: Option<(f32, f32, f32, f32, f32, f32)>, // cx, cy, rx, ry, ev, feather
    }

    fn to_lin(x: f32) -> f32 {
        if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
    }
    fn to_srgb(x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
    }

    fn proto(img: &RgbImage, p: Proto) -> RgbImage {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let l = w.max(h);
        RgbImage::from_fn(img.width(), img.height(), |x, y| {
            let mut c = img.get_pixel(x, y).0.map(|v| to_lin(v as f32 / 255.0) * p.ev.exp2());
            if let Some((cx, cy, rx, ry, ev, f)) = p.vignette {
                let dx = (x as f32 + 0.5 - cx * w) / (rx * l);
                let dy = (y as f32 + 0.5 - cy * h) / (ry * l);
                let r = (dx * dx + dy * dy).sqrt();
                let m = ((r - 1.0) / f + 1.0).clamp(0.0, 1.0);
                let m = m * m * (3.0 - 2.0 * m);
                c = c.map(|v| v * (-ev * m).exp2());
            }
            if p.blacks != 0.0 {
                let lum = (c[0] + c[1] + c[2]) / 3.0;
                c = c.map(|v| v * (1.0 - p.blacks * (1.0 - lum / 0.02).clamp(0.0, 1.0)));
            }
            if p.highlights != 0.0 {
                let knee = 0.55;
                c = c.map(|v| if v > knee { knee + (v - knee) / (1.0 + p.highlights * 3.0 * (v - knee) / (1.0 - knee)) } else { v });
            }
            let s = c.map(to_srgb);
            // HSV the prototype's way: to h, s, v, adjust, back through the sextant formula.
            let (r, g, b) = (s[0], s[1], s[2]);
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let d = mx - mn + 1e-9;
            let hh = if mx == r {
                ((g - b) / d).rem_euclid(6.0)
            } else if mx == g {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            } * 60.0;
            let sat = if mx > 0.0 { (mx - mn) / (mx + 1e-9) } else { 0.0 };
            let purple = band(hh, 275.0, 40.0).max(band(hh, 310.0, 35.0));
            let skin = band(hh, 25.0, 25.0) * ((sat - 0.12) / 0.2).clamp(0.0, 1.0);
            let sat = (sat * (1.0 + p.purple_sat * purple)).clamp(0.0, 1.0);
            let v = (mx * (1.0 + p.purple_lum * purple) * (1.0 + p.skin_lum * skin)).clamp(0.0, 1.0);
            let cc = v * sat;
            let xx = cc * (1.0 - ((hh / 60.0).rem_euclid(2.0) - 1.0).abs());
            let m = v - cc;
            let (r, g, b) = match ((hh / 60.0).floor() as i32).rem_euclid(6) {
                0 => (cc, xx, 0.0),
                1 => (xx, cc, 0.0),
                2 => (0.0, cc, xx),
                3 => (0.0, xx, cc),
                4 => (xx, 0.0, cc),
                _ => (cc, 0.0, xx),
            };
            image::Rgb([r + m, g + m, b + m].map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
        })
    }

    /// A synthetic frame with every hue at several saturations and values, light trails (near white)
    /// and deep shadows: the bands, the knee and the floor all get exercised.
    fn frame() -> RgbImage {
        RgbImage::from_fn(240, 160, |x, y| {
            let h = x as f32 / 240.0 * 360.0;
            let band = y / 32; // 0..5
            let (s, v) = [(0.6, 0.9), (0.35, 0.7), (0.8, 0.45), (0.25, 0.98), (0.5, 0.08)][band as usize];
            let c = v * s;
            let xx = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
            let (r, g, b) = match (h / 60.0) as i32 {
                0 => (c, xx, 0.0),
                1 => (xx, c, 0.0),
                2 => (0.0, c, xx),
                3 => (0.0, xx, c),
                4 => (xx, 0.0, c),
                _ => (c, 0.0, xx),
            };
            let m = v - c;
            image::Rgb([r + m, g + m, b + m].map(|v| (v * 255.0).round() as u8))
        })
    }

    /// The prototype's params for one frame, as an Edit (the units the sliders use).
    fn edit_of(p: Proto) -> Edit {
        Edit {
            exposure: p.ev,
            rolloff: p.highlights * 100.0,
            blacks: -p.blacks * 100.0,
            purple_sat: p.purple_sat * 100.0,
            purple_lum: p.purple_lum * 100.0,
            skin_lum: p.skin_lum * 100.0,
            mask: p.vignette.map(|(cx, cy, rx, ry, ev, feather)| Mask {
                ellipses: vec![Ellipse { cx, cy, rx, ry, feather, angle: 0.0 }],
                ev,
                faces: vec![],
                keepouts: vec![],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn max_diff(a: &RgbImage, b: &RgbImage) -> (i32, f64) {
        let mut worst = 0;
        let mut sum = 0f64;
        for (p, q) in a.pixels().zip(b.pixels()) {
            for k in 0..3 {
                let d = (p[k] as i32 - q[k] as i32).abs();
                worst = worst.max(d);
                sum += d as f64;
            }
        }
        (worst, sum / (a.width() * a.height() * 3) as f64)
    }

    /// Prototype parity: the four approved frames' parameters (docs/research/aiedit/prototype-params.json,
    /// white balance and vibrance aside: those are the existing sliders, in their own units) render the
    /// synthetic frame as the prototype does, within the 8-bit lookup tables' rounding.
    #[test]
    fn grading_matches_the_prototype() {
        let src = frame();
        let frames = [
            Proto {
                ev: 1.1,
                highlights: 0.6,
                blacks: 0.4,
                purple_sat: -0.25,
                skin_lum: 0.12,
                vignette: Some((0.55, 0.47, 0.26, 0.32, 1.4, 0.6)),
                ..Default::default()
            },
            Proto {
                ev: 0.25,
                highlights: 0.4,
                blacks: 0.4,
                purple_sat: -0.2,
                skin_lum: 0.08,
                vignette: Some((0.6, 0.6, 0.28, 0.38, 1.5, 0.6)),
                ..Default::default()
            },
            Proto {
                ev: 2.1,
                highlights: 0.4,
                blacks: 0.5,
                purple_sat: -0.3,
                skin_lum: 0.1,
                vignette: Some((0.6, 0.52, 0.28, 0.32, 1.3, 0.6)),
                ..Default::default()
            },
            Proto { ev: 0.15, highlights: 0.4, blacks: 0.2, vignette: Some((0.5, 0.6, 0.33, 0.42, 1.0, 0.6)), ..Default::default() },
            Proto { purple_lum: -0.3, purple_sat: 0.2, skin_lum: -0.15, ..Default::default() },
        ];
        for (i, p) in frames.into_iter().enumerate() {
            let want = proto(&src, p);
            let mut got = src.clone();
            let e = edit_of(p).sanitize();
            assert_eq!(e.process, PROCESS.max(2));
            tone(&mut got, &e);
            let (worst, mean) = max_diff(&got, &want);
            assert!(worst <= 3 && mean < 0.6, "frame {i}: worst {worst}, mean {mean:.3}");
        }
    }

    /// The mask darkens outside the subject by its EV and leaves the subject alone; two ellipses
    /// leave both subjects alone.
    #[test]
    fn mask_darkens_outside_the_subjects() {
        let grey = RgbImage::from_pixel(300, 200, image::Rgb([128, 128, 128]));
        let ell = |cx: f32| Ellipse { cx, cy: 0.5, rx: 0.1, ry: 0.1, feather: 0.3, angle: 0.0 };
        let e = Edit {
            mask: Some(Mask { ellipses: vec![ell(0.25), ell(0.75)], ev: 1.0, faces: vec![], keepouts: vec![], ..Default::default() }),
            ..Default::default()
        };
        let mut out = grey.clone();
        tone(&mut out, &e);
        assert_eq!(out.get_pixel(75, 100)[0], 128, "inside the first subject");
        assert_eq!(out.get_pixel(225, 100)[0], 128, "inside the second");
        let edge = out.get_pixel(150, 10)[0] as f32;
        let want = to_srgb(to_lin(128.0 / 255.0) * 0.5) * 255.0;
        assert!((edge - want).abs() <= 1.5, "one stop down outside: {edge} vs {want}");
        // Weight: 0 at the centre, 1 well outside, between on the feather.
        let m = e.mask.unwrap();
        assert_eq!(m.weight(75.0, 100.0, 300.0, 200.0), 0.0);
        assert_eq!(m.weight(150.0, 10.0, 300.0, 200.0), 1.0);
        let mid = m.weight(75.0 + 0.85 * 30.0, 100.0, 300.0, 200.0);
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
    }

    /// Process 1 edits never show the grading tools (a shipped version doesn't change); an edit
    /// taking one up moves to process 2, which renders version 1's tools the same.
    #[test]
    fn grading_is_process_two_and_leaves_version_one_alone() {
        assert!(!process(1).grade && process(2).grade);
        let v1 = Edit { exposure: 0.6, contrast: 20.0, vibrance: 15.0, process: 1, ..Default::default() };
        let src = frame();
        let (mut a, mut b) = (src.clone(), src.clone());
        tone(&mut a, &v1);
        tone(&mut b, &Edit { process: 2, ..v1.clone() });
        assert_eq!(a, b, "version 2 renders version 1's tools exactly as version 1");
        let up = Edit { blacks: -30.0, ..v1.clone() }.sanitize();
        assert_eq!(up.process, 2, "a grading tool moves the edit to process 2");
        let mut c = src.clone();
        crate::develop::tone_with(&mut c, &Edit { blacks: -30.0, ..v1.clone() }, process(1));
        assert_eq!(c, a, "process 1's maths has no grading");
        // Unset tools don't serialize: edits saved before them keep their bytes (and stamps).
        let json = serde_json::to_string(&v1).unwrap();
        assert!(!json.contains("blacks") && !json.contains("mask"), "{json}");
        // A hostile mask is held in range; one without ellipses or darkening is none.
        let wild = Mask {
            ellipses: vec![Ellipse { cx: f32::NAN, cy: 0.5, rx: 1.0, ry: 1.0, feather: 0.5, angle: 0.0 }],
            ev: 1.0,
            faces: vec![],
            keepouts: vec![],
            ..Default::default()
        };
        assert_eq!(wild.sanitize(), None);
        let big = Mask {
            ellipses: vec![Ellipse { cx: 9.0, cy: 0.5, rx: 50.0, ry: 0.0, feather: 7.0, angle: 0.0 }; 20],
            ev: 99.0,
            faces: vec![],
            keepouts: vec![],
            ..Default::default()
        }
        .sanitize()
        .unwrap();
        assert_eq!(
            (big.ellipses.len(), big.ev, big.ellipses[0].cx, big.ellipses[0].rx, big.ellipses[0].ry),
            (MAX_ELLIPSES, 4.0, 1.5, 2.0, 0.01)
        );
    }
}
