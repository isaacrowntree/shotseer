//! The person matte: a subject lift that follows the people's outline (stream AUTOFACE, the owner's
//! addition after DSC00975, whose ellipse lit the woman's head and shoulder while her back, hair and
//! hips ran into the −2.3 EV falloff).
//!
//! A mask in `people` mode (`Mask::subject`) lifts the people Vision's person segmentation finds as
//! well as its ellipses: the falloff's weight is the ellipses' × `1 − person`, where `person` =
//! smoothstep(0.3, 0.7) of the matte, the matte softened by a Gaussian of [`SOFT`] × its long edge
//! (a feather like the ellipses'); where the lift is, what of the people's brightness is past the
//! roll-off knee is taken back ([`tame`], ADR 0027). Mirrored in develop::gpu's shaders (`matteTex`).
//!
//! The matte is the **upright photo's** (like the face keep-outs, `keepout`), so turns and crops
//! keep it on the people: every render maps its output pixels back through the edit's crop,
//! straighten and quarter turns (an affine map, [`OutputMap`]) and samples it bilinearly, edges
//! clamped, as a GL texture does. It is computed once per photo from the camera's picture, lifted
//! where dark (`autoface::lift`; the same frame for every render, so thumbnails, the Edit view and
//! exports agree), with the people `masks` finds (`masks::Concept::Person`: BiRefNet's cut-out kept
//! to Vision's people when the `person-cutout` component is installed, ADR 0033, else Vision's
//! accurate person segmentation), and cached by content in `<cache>/shotseer/matte/v1`
//! ([`for_photo`]). While the cut-out is still being made (the app makes it in the background)
//! Vision's matte stands in, held in memory only, and the photo's entries are dropped when the
//! cut-out lands (`masks::on_landed`). Off a Mac there is none: a `people` mask lifts
//! its ellipses only, as before. `SHOTSEER_TEST_MATTE=<png>` gives every photo that matte (tests).

use super::Geometry;
use image::GrayImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The matte's long edge, px.
pub const EDGE: u32 = 512;
/// Its final softening: Gaussian sigma as a share of its long edge.
pub const SOFT: f32 = 0.008;
/// How far the matte grows past Vision's outline where the surroundings are dark (a share of the
/// long edge): segmentation stops short at dark hair against a dark room, and lifting near-black
/// over the room does next to nothing, so generous is safe there.
pub const GROW: f32 = 0.025;
/// Where they are lit, the matte keeps to the outline with this softness instead (no aura on lit
/// walls or crowds).
pub const TIGHT: f32 = 0.003;
/// The surroundings' brightness: the mean luminance of the camera's picture over the frame outside
/// the outline within [`AROUND`] of a point (a wider window where there's none that near), from
/// `DARK` (dark: the full growth and falloff) to `LIT` (lit: none, and the falloff eased to
/// [`EASE`]). The camera's picture is about 0.7 EV under the owner's club edits: 0.03 and 0.09 here
/// are about 0.05 and 0.15 developed.
pub const AROUND: f32 = 0.04;
pub const DARK: f32 = 0.03;
pub const LIT: f32 = 0.09;
/// The share of the mask's falloff (`Mask::ev`) left where the surroundings are lit.
pub const EASE: f32 = 0.25;
/// The edge-aware step where the surroundings are lit: a guided filter on the luminance, radius (a
/// share of the long edge) and regularisation.
pub const GUIDE_R: f32 = 0.008;
pub const GUIDE_EPS: f32 = 0.002;
/// The bump when how the matte is made changes (cache key). 4: the camera's picture kept beside
/// it (the guide for `people::selected`). 5: the crowd past a change of hue (stream CROWDBLUR).
/// 6: the people from `masks` (BiRefNet's cut-out within Vision's people, ADR 0033).
const VERSION: u32 = 6;

/// A person matte over the upright photo (0…255, softened), any aspect (sampled by fractions), with
/// how dark the surroundings are at each point (`dark`, 0…255: 255 a black room), how bright the
/// lifted person there is (`bright`, [`bright_code`]; empty or 0: unknown, the full lift) and the
/// camera's picture at its size (`guide`, for `people::selected`; never sampled by renders).
#[derive(Debug, Clone, PartialEq)]
pub struct Matte {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    pub dark: Vec<u8>,
    pub bright: Vec<u8>,
    pub guide: Option<Arc<image::RgbImage>>,
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Matte {
    /// A matte from a segmentation of any size: kept at [`EDGE`] in the photo's aspect, softened
    /// (no refinement: see [`refine`]).
    pub fn from_gray(g: &GrayImage, upright_aspect: f32) -> Matte {
        let (w, h) = dims(upright_aspect);
        let small = image::imageops::resize(g, w, h, image::imageops::FilterType::Triangle);
        let soft = image::imageops::blur(&small, SOFT * w.max(h) as f32);
        Matte { w, h, data: soft.into_raw(), dark: vec![255; (w * h) as usize], bright: vec![], guide: None }
    }

    /// Bilinear at a point (fractions of the photo), texel centres at (i + ½) / w, edges clamped (as
    /// a GL texture with LINEAR filtering and CLAMP_TO_EDGE), 0…1.
    #[inline]
    pub fn at(&self, u: f32, v: f32) -> f32 {
        self.sample(&self.data, u, v)
    }

    /// How dark the surroundings are at a point, 0 (lit) … 1 (the black room).
    #[inline]
    pub fn dark(&self, u: f32, v: f32) -> f32 {
        self.sample(&self.dark, u, v)
    }

    /// How bright the lifted person at a point is ([`bright_code`], 0 unknown).
    #[inline]
    pub fn bright(&self, u: f32, v: f32) -> f32 {
        if self.bright.len() != self.data.len() { 0.0 } else { self.sample(&self.bright, u, v) }
    }

    #[inline]
    fn sample(&self, data: &[u8], u: f32, v: f32) -> f32 {
        let x = (u * self.w as f32 - 0.5).clamp(0.0, self.w as f32 - 1.0);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, self.h as f32 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w as usize - 1), (y0 + 1).min(self.h as usize - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let p = |i: usize, j: usize| data[j * self.w as usize + i] as f32 / 255.0;
        let top = p(x0, y0) + (p(x1, y0) - p(x0, y0)) * fx;
        let bot = p(x0, y1) + (p(x1, y1) - p(x0, y1)) * fx;
        top + (bot - top) * fy
    }

    /// How much a point (fractions of the photo) is a person, 0…1.
    #[inline]
    pub fn person(&self, u: f32, v: f32) -> f32 {
        smoothstep(0.3, 0.7, self.at(u, v))
    }

    /// The bytes per pixel the Edit view's texture takes: person, surroundings' darkness, brightness.
    pub fn rgb(&self) -> Vec<u8> {
        (0..self.data.len()).flat_map(|i| [self.data[i], self.dark[i], self.bright.get(i).copied().unwrap_or(0)]).collect()
    }

    /// As an RGB PNG: red the matte, green the surroundings' darkness, blue the brightness (the
    /// cache, and the Edit view's texture).
    pub fn png(&self) -> Option<Vec<u8>> {
        let rgb = self.rgb();
        let g = image::RgbImage::from_raw(self.w, self.h, rgb)?;
        let mut out = std::io::Cursor::new(Vec::new());
        g.write_to(&mut out, image::ImageFormat::Png).ok()?;
        Some(out.into_inner())
    }

    /// From [`Matte::png`]'s picture.
    pub fn from_rgb(img: &image::RgbImage) -> Matte {
        Matte {
            w: img.width(),
            h: img.height(),
            data: img.pixels().map(|p| p[0]).collect(),
            dark: img.pixels().map(|p| p[1]).collect(),
            bright: img.pixels().map(|p| p[2]).collect(),
            guide: None,
        }
    }
}

/// The matte's size for a photo of `aspect`.
pub fn dims(aspect: f32) -> (u32, u32) {
    let a = aspect.max(1e-3);
    if a >= 1.0 { (EDGE, ((EDGE as f32 / a).round() as u32).max(1)) } else { (((EDGE as f32 * a).round() as u32).max(1), EDGE) }
}

/// Box mean of `v` (`w`×`h`) over a (2r+1)² window, edges clamped to the window inside, by
/// integral image.
fn box_mean(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut ii = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0f64;
        for x in 0..w {
            row += v[y * w + x] as f64;
            ii[(y + 1) * (w + 1) + x + 1] = ii[y * (w + 1) + x + 1] + row;
        }
    }
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let s = ii[y1 * (w + 1) + x1] - ii[y0 * (w + 1) + x1] - ii[y1 * (w + 1) + x0] + ii[y0 * (w + 1) + x0];
            out[y * w + x] = (s / ((x1 - x0) * (y1 - y0)) as f64) as f32;
        }
    }
    out
}

/// Grey-level dilation by a (2r+1)² square, separable.
pub(crate) fn dilate(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut a = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            a[y * w + x] = (x.saturating_sub(r)..(x + r + 1).min(w)).map(|i| v[y * w + i]).fold(0.0, f32::max);
        }
    }
    let mut b = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            b[y * w + x] = (y.saturating_sub(r)..(y + r + 1).min(h)).map(|j| a[j * w + x]).fold(0.0, f32::max);
        }
    }
    b
}

pub(crate) fn blur_f(v: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let g = image::ImageBuffer::<image::Luma<f32>, Vec<f32>>::from_raw(w as u32, h as u32, v.to_vec()).unwrap_or_default();
    image::imageops::blur(&g, sigma.max(0.01)).into_raw()
}

/// The matte from Vision's tight one (`raw`, 0…255) and the frame's luminance (`lum`, 0…255, the
/// camera's picture), both at the matte's size, adapting to the surroundings just outside the person
/// (the owner: hair blending into the darkness lifts to its tips with no cut line, and a lit
/// background gets no aura):
/// 1. the surroundings' darkness `D` at each point: the frame's mean luminance outside the outline
///    within [`AROUND`] (a wider window inside a big person), [`DARK`] → [`LIT`] mapped to 1 → 0,
///    smoothed (it varies round a person: half black club, half lit bar);
/// 2. where dark, grown by [`GROW`] with a wide feather (`G`); where lit, the outline softened by
///    [`TIGHT`] only (`T`): `max(raw, mix(T, G, D))`;
/// 3. where lit, a guided filter on the luminance ([`GUIDE_R`], [`GUIDE_EPS`]) so the edge follows
///    outlines and strands where there's contrast; where dark the generous matte stands (the guide
///    would cut dark hair off against the dark room, the very thing to avoid);
/// 4. softened by [`SOFT`] where dark, [`TIGHT`] where lit.
///
/// Returns the matte and `D` (both 0…255).
pub fn refine(raw: &GrayImage, lum: &GrayImage) -> (GrayImage, GrayImage) {
    let (w, h) = (raw.width() as usize, raw.height() as usize);
    let l = w.max(h) as f32;
    let p: Vec<f32> = raw.pixels().map(|v| v[0] as f32 / 255.0).collect();
    let lum_img = if lum.dimensions() == raw.dimensions() {
        lum.clone()
    } else {
        image::imageops::resize(lum, raw.width(), raw.height(), image::imageops::FilterType::Triangle)
    };
    let i: Vec<f32> = lum_img.pixels().map(|v| v[0] as f32 / 255.0).collect();
    // 1. The surroundings: luminance outside the outline, near, else wider.
    let out: Vec<f32> = p.iter().map(|&v| if v < 0.5 { 1.0 } else { 0.0 }).collect();
    let lo: Vec<f32> = i.iter().zip(&out).map(|(a, b)| a * b).collect();
    let (near_r, far_r) = ((AROUND * l).round().max(1.0) as usize, (AROUND * 4.0 * l).round().max(1.0) as usize);
    let (n_out, n_lo) = (box_mean(&out, w, h, near_r), box_mean(&lo, w, h, near_r));
    let (f_out, f_lo) = (box_mean(&out, w, h, far_r), box_mean(&lo, w, h, far_r));
    let surround: Vec<f32> = (0..w * h)
        .map(|k| {
            let near = if n_out[k] > 0.02 { Some(n_lo[k] / n_out[k]) } else { None };
            let far = if f_out[k] > 0.005 { f_lo[k] / f_out[k] } else { 0.0 };
            near.unwrap_or(far)
        })
        .collect();
    let d_raw: Vec<f32> = surround.iter().map(|&s| 1.0 - smoothstep(DARK, LIT, s)).collect();
    let d = blur_f(&d_raw, w, h, 0.015 * l);
    // 2. Grown where dark, tight where lit.
    let grown = dilate(&p, w, h, (GROW * l).round().max(1.0) as usize);
    let g = blur_f(&grown, w, h, GROW * l / 2.0);
    let t = blur_f(&p, w, h, TIGHT * l);
    let held: Vec<f32> = (0..w * h).map(|k| p[k].max(t[k] + (g[k].min(1.0) - t[k]) * d[k])).collect();
    // 3. Guided by the luminance where lit.
    let r = (GUIDE_R * l).round().max(1.0) as usize;
    let mi = box_mean(&i, w, h, r);
    let mp = box_mean(&held, w, h, r);
    let ii: Vec<f32> = i.iter().map(|v| v * v).collect();
    let ip: Vec<f32> = i.iter().zip(&held).map(|(a, b)| a * b).collect();
    let (mii, mip) = (box_mean(&ii, w, h, r), box_mean(&ip, w, h, r));
    let a: Vec<f32> = (0..w * h).map(|k| (mip[k] - mi[k] * mp[k]) / (mii[k] - mi[k] * mi[k] + GUIDE_EPS)).collect();
    let b: Vec<f32> = (0..w * h).map(|k| mp[k] - a[k] * mi[k]).collect();
    let (ma, mb) = (box_mean(&a, w, h, r), box_mean(&b, w, h, r));
    let q: Vec<f32> = (0..w * h)
        .map(|k| (ma[k] * i[k] + mb[k]).clamp(0.0, 1.0))
        .zip(&held)
        .zip(&d)
        .map(|((gq, &hv), &dk)| gq + (hv.max(gq) - gq) * dk)
        .collect();
    // 4. Softened: more where dark.
    let (soft_d, soft_l) = (blur_f(&q, w, h, SOFT * l), blur_f(&q, w, h, TIGHT * l));
    let fin: Vec<u8> = (0..w * h).map(|k| ((soft_l[k] + (soft_d[k] - soft_l[k]) * d[k]).clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    let dark: Vec<u8> = d.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
    (GrayImage::from_raw(w as u32, h as u32, fin).unwrap_or_default(), GrayImage::from_raw(w as u32, h as u32, dark).unwrap_or_default())
}

/// An output → upright-photo map: output fractions (u, v) → photo fractions, affine (crop,
/// straighten and quarter turns are).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutputMap(pub [f32; 6]);

impl OutputMap {
    /// The map for an edit with `quarter` turns and `g`, on a photo of upright aspect `a`.
    pub fn new(quarter: u8, g: &Geometry, upright_aspect: f32) -> OutputMap {
        let q = quarter % 4;
        let a = if q % 2 == 1 { 1.0 / upright_aspect.max(1e-3) } else { upright_aspect.max(1e-3) };
        let f = |u: f32, v: f32| {
            let (mut x, mut y) = g.to_source(a, u, v);
            // The turned frame → the upright photo (as `keepout::to_source`).
            for _ in 0..q {
                (x, y) = (y, 1.0 - x);
            }
            (x, y)
        };
        let (o, ex, ey) = (f(0.0, 0.0), f(1.0, 0.0), f(0.0, 1.0));
        OutputMap([ex.0 - o.0, ey.0 - o.0, o.0, ex.1 - o.1, ey.1 - o.1, o.1])
    }

    #[inline]
    pub fn apply(&self, u: f32, v: f32) -> (f32, f32) {
        let m = &self.0;
        (m[0] * u + m[1] * v + m[2], m[3] * u + m[4] * v + m[5])
    }
}

/// A matte placed in a render's output (what `Mask::weight` samples), with the edit's exposure (EV)
/// and its process's roll-off knee, which the lift adapts to ([`tame`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub matte: Arc<Matte>,
    pub map: OutputMap,
    pub exposure: f32,
    pub knee: f32,
}

impl Placed {
    /// How much an output pixel (`x`, `y` of a `w`×`h` output) is a person.
    #[inline]
    pub fn person(&self, x: f32, y: f32, w: f32, h: f32) -> f32 {
        let (u, v) = self.map.apply(x / w, y / h);
        self.matte.person(u, v)
    }

    /// (person, surroundings' darkness) at an output pixel.
    #[inline]
    pub fn both(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
        let (u, v) = self.map.apply(x / w, y / h);
        (self.matte.person(u, v), self.matte.dark(u, v))
    }

    /// (person, surroundings' darkness, brightness code) at an output pixel.
    #[inline]
    pub fn all(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32) {
        let (u, v) = self.map.apply(x / w, y / h);
        (self.matte.person(u, v), self.matte.dark(u, v), self.matte.bright(u, v))
    }
}

/// A photo's matte for the Edit view's WebGL preview (`develop::gpu`): `w`×`h`, `data` base64 of
/// interleaved bytes (person, surroundings' darkness, brightness: [`Matte::rgb`]), rows top first.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct Wire {
    pub w: u32,
    pub h: u32,
    pub data: String,
}

/// [`for_photo`] for the preview.
pub fn wire(file: &Path, people: &[super::people::PersonRole]) -> Option<Wire> {
    use base64::Engine as _;
    let m = for_edit(file, people)?;
    Some(Wire { w: m.w, h: m.h, data: base64::engine::general_purpose::STANDARD.encode(m.rgb()) })
}

/// The share of the falloff kept at a point whose surroundings are `dark` (0 lit … 1 black).
#[inline]
pub fn ease(dark: f32) -> f32 {
    EASE + (1.0 - EASE) * dark
}

/// A lifted person's brightness (the 95th percentile of their brightest channel, linear, in the
/// camera's picture) as a code 1/255…1 (log2 from −8 to 0; 0 stays "unknown").
pub fn bright_code(p95: f32) -> f32 {
    ((p95.max(1e-6).log2() + 8.0) / 8.0).clamp(1.0 / 255.0, 1.0)
}

/// The lift that adapts to exposure (stream MATTEEDGE, the owner: "a woman with too much exposure
/// get even more exposure"): how far (EV) a lifted person is darkened for being bright already.
/// Their brightness `code` ([`bright_code`]; 0 unknown: not at all) at the edit's `exposure` puts
/// their 95th percentile (brightest channel) somewhere; whatever of it is past the roll-off `knee`
/// is taken back, at most the mask's whole falloff `ev`: a dark subject keeps the whole lift, a
/// flash-lit one near clipping is brought to the knee. One number per person (their code is), so
/// it is even over their whole body, wherever the falloff round them eases. Mirrored in
/// develop::gpu's shaders (`tame`).
#[inline]
pub fn tame(code: f32, ev: f32, exposure: f32, knee: f32) -> f32 {
    if ev <= 0.0 || code <= 0.0 {
        return 0.0;
    }
    (code * 8.0 - 8.0 + exposure - knee.max(1e-3).log2()).clamp(0.0, ev)
}

/// How much Pop is held back at a point: on the outline's band (`person` near ½) where the
/// surroundings are lit, so a bright boundary gets no local-contrast halo; 1 inside the body.
#[inline]
pub fn pop_hold(person: f32, dark: f32) -> f32 {
    1.0 - 4.0 * person * (1.0 - person) * (1.0 - dark)
}

fn cache_dir() -> PathBuf {
    std::env::var_os("SHOTSEER_MATTE_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("matte"))
        .join(format!("v{VERSION}"))
}

fn key(file: &Path) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let source = crate::masks::person_tag();
    Some(blake3::hash(format!("{}|{}|{t}|{EDGE}|{SOFT}|{source}", file.display(), m.len()).as_bytes()).to_hex().to_string())
}

/// Something made from a photo's people mask, held in memory, with what it was made from: a
/// stand-in (`provisional`: the cut-out was still being made, or failed this session) is only good
/// until a people mask lands for that photo, counted from when its making began ([`landings`]),
/// so a cut-out that lands while the stand-in is still being computed replaces it.
pub(crate) struct Held<T> {
    pub(crate) value: Option<Arc<T>>,
    pub(crate) provisional: bool,
    landings: u64,
}

impl<T> Held<T> {
    /// `begun`: [`landings`] of the photo before its mask was asked for.
    pub(crate) fn new(value: Option<Arc<T>>, provisional: bool, begun: u64) -> Held<T> {
        Held { value, provisional, landings: begun }
    }

    /// Still what the photo's mask makes: final, or no mask has landed for it since.
    pub(crate) fn current(&self, file: &Path) -> bool {
        !self.provisional || landings(file) == self.landings
    }
}

static LANDINGS: Mutex<Option<HashMap<PathBuf, u64>>> = Mutex::new(None);

/// How many people masks have landed for `file` (its shot's key file) this session.
pub(crate) fn landings(file: &Path) -> u64 {
    LANDINGS.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|m| m.get(file).copied()).unwrap_or(0)
}

static MEMORY: Mutex<Option<HashMap<String, Held<Matte>>>> = Mutex::new(None);

/// Drop what's held in memory for `file` (its people mask changed: `masks::on_landed`).
pub fn forget(file: &Path) {
    let Some(k) = key(&super::edit_key(file)) else { return };
    if let Some(m) = MEMORY.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        m.remove(&k);
    }
    if let Some(m) = SELECTED.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        m.retain(|s, _| !s.starts_with(&format!("{k}|")));
    }
}

/// Whether the photo's matte or people held in memory are a stand-in for a people mask still
/// being made (what's drawn with them now isn't to be kept: the edited thumbnails).
pub fn provisional(file: &Path) -> bool {
    let file = super::edit_key(file);
    let Some(k) = key(&file) else { return false };
    MEMORY.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|m| m.get(&k)).is_some_and(|h| h.provisional)
        || super::people::provisional(&file)
}

/// Matte and people forget a photo when its people mask lands (once per process), before anyone
/// else hears of it (the app's `matte-ready`, which fetches the matte again).
pub fn follow_landings() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        crate::masks::on_landed_first(|f| {
            *LANDINGS.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(HashMap::new).entry(f.to_path_buf()).or_insert(0) += 1;
            forget(f);
            super::people::forget(f);
        })
    });
}

/// The person matte of a photo (its shot's key file), made once and cached; None where Vision
/// doesn't run (off a Mac) or it finds no one.
pub fn for_photo(file: &Path) -> Option<Arc<Matte>> {
    let file = super::edit_key(file);
    let aspect = super::subjects::aspect_of(&file)?;
    if let Some(p) = std::env::var_os("SHOTSEER_TEST_MATTE") {
        // Already a matte (red; green the surroundings' darkness), stretched to the photo by fractions.
        let _ = aspect;
        return Some(Arc::new(Matte::from_rgb(&image::open(p).ok()?.to_rgb8())));
    }
    follow_landings();
    let k = key(&file)?;
    {
        let mut mem = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
        let mem = mem.get_or_insert_with(HashMap::new);
        let stale = match mem.get(&k) {
            Some(h) if h.current(&file) => return h.value.clone(),
            Some(_) => true,
            None => false,
        };
        if stale {
            // A stand-in whose cut-out has landed since: made again from it.
            mem.remove(&k);
        }
    }
    let begun = landings(&file);
    let mut provisional = false;
    let (path, guide) = (cache_dir().join(format!("{k}.png")), cache_dir().join(format!("{k}-guide.png")));
    let made: Option<Arc<Matte>> = match std::fs::read(&path) {
        // An empty file: looked, no one there.
        Ok(b) if b.is_empty() => None,
        Ok(b) => image::load_from_memory(&b).ok().map(|i| {
            let g = image::open(&guide).ok().map(|g| Arc::new(g.to_rgb8()));
            Arc::new(Matte { guide: g, bright: vec![], ..Matte::from_rgb(&i.to_rgb8()) })
        }),
        Err(_) => {
            let (m, stand_in) = compute(&file, aspect)?;
            provisional = stand_in;
            // A stand-in while the people mask is made stays in memory only.
            if !provisional {
                let _ = std::fs::create_dir_all(cache_dir());
                if let Some(g) = m.as_ref().and_then(|m| m.guide.as_ref()) {
                    let _ = g.save(&guide);
                }
                let bytes = m.as_ref().and_then(|m| m.png()).unwrap_or_default();
                let _ = std::fs::write(&path, bytes);
            }
            m.map(Arc::new)
        }
    };
    let mut mem = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
    let mem = mem.get_or_insert_with(HashMap::new);
    if mem.len() > 64 {
        mem.clear();
    }
    mem.insert(k, Held::new(made.clone(), provisional, begun));
    made
}

/// The matte of the photo's camera picture, lifted, from its people mask (`masks`), and whether
/// that mask is a stand-in (not to be kept). (None, _): looked, no one; None: can't look.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn compute(file: &Path, aspect: f32) -> Option<(Option<Matte>, bool)> {
    #[cfg(target_os = "macos")]
    {
        if matches!(std::env::var("SHOTSEER_FACES").as_deref(), Ok("onnx") | Ok("off")) || !crate::faces::vision::available() {
            return None;
        }
        let d = super::decode_base(file, 1024, super::Base::Camera)?;
        let img = crate::preview::orient(d.image, d.orientation);
        let Some(found) = crate::masks::mask(&super::autoface::lift(&img), crate::masks::Concept::Person, Some(file)) else {
            return Some((None, false));
        };
        let provisional = found.provisional;
        let Some(g) = Some(found.mask).filter(|g| g.pixels().any(|p| p[0] > 127)) else { return Some((None, provisional)) };
        let (w, h) = dims(aspect);
        let raw = image::imageops::resize(&g, w, h, image::imageops::FilterType::Triangle);
        let lum = image::imageops::resize(&image::imageops::grayscale(&img), w, h, image::imageops::FilterType::Triangle);
        let (m, dark) = refine(&raw, &lum);
        let guide = Arc::new(image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle));
        Some((Some(Matte { w, h, data: m.into_raw(), dark: dark.into_raw(), bright: vec![], guide: Some(guide) }), provisional))
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// The selections made, with the matte and people they were made from (a stand-in replaced since
/// makes it again).
type Selection = (Arc<Matte>, Arc<super::people::Layout>, Arc<Matte>);
static SELECTED: Mutex<Option<HashMap<String, Selection>>> = Mutex::new(None);

/// The matte a `people` mask lifts: the photo's ([`for_photo`]) over the people `people` lift
/// (`people::selected`: subjects and partners, not the crowd; everyone when `people` is empty),
/// whole, with each one's brightness; the matte as it is when the photo's people can't be told
/// apart.
pub fn for_edit(file: &Path, people: &[super::people::PersonRole]) -> Option<Arc<Matte>> {
    let matte = for_photo(file)?;
    let Some(layout) = super::people::for_photo(file) else { return Some(Arc::new(Matte { guide: None, ..(*matte).clone() })) };
    let k = format!("{}|{}", key(&super::edit_key(file)).unwrap_or_default(), serde_json::to_string(people).unwrap_or_default());
    let mut mem = SELECTED.lock().unwrap_or_else(|p| p.into_inner());
    let mem = mem.get_or_insert_with(HashMap::new);
    if let Some((m, l, sel)) = mem.get(&k)
        && Arc::ptr_eq(m, &matte)
        && Arc::ptr_eq(l, &layout)
    {
        return Some(sel.clone());
    }
    let sel = Arc::new(super::people::selected(&matte, &layout, people));
    if mem.len() > 64 {
        mem.clear();
    }
    mem.insert(k, (matte, layout, sel.clone()));
    Some(sel)
}

/// The edit as the renderers read it: a `people` mask, or a mask with the skin sliders (which follow
/// the people: `grade::Grade::display`), gets the photo's matte placed in this output (none to be
/// had: its ellipses alone, the skin by colour). Only a `people` mask lifts by it.
pub fn resolve(file: &Path, e: &super::Edit, upright_aspect: f32) -> super::Edit {
    let skin = e.uses_skin_tone();
    match &e.mask {
        Some(m) if (m.subject == super::grade::SubjectShape::People || skin) && m.matte.is_none() => match for_edit(file, &m.people) {
            Some(matte) => {
                let placed = Placed {
                    matte,
                    map: OutputMap::new(e.quarter, &e.geometry_of(), upright_aspect),
                    exposure: e.exposure,
                    knee: super::process(e.process).knee,
                };
                super::Edit { mask: Some(super::grade::Mask { matte: Some(Arc::new(placed)), ..m.clone() }), ..e.clone() }
            }
            None => e.clone(),
        },
        _ => e.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in made while the cut-out was on its way (its landing told before the stand-in was
    /// held, so `forget` found nothing to drop) is made again; a final one stays.
    #[test]
    fn a_stand_in_gives_way_to_a_cut_out_that_landed_while_it_was_made() {
        follow_landings();
        let file = Path::new("/nonexistent/held-test/DSC00001.ARW");
        let begun = landings(file);
        // The cut-out lands while the matte is still being computed…
        crate::masks::landed(file);
        // …and the stand-in is held afterwards, with the count from before.
        let stand_in = Held::new(Some(Arc::new(1u8)), true, begun);
        let final_one = Held::new(Some(Arc::new(2u8)), false, begun);
        assert!(!stand_in.current(file), "replaced on the next ask");
        assert!(final_one.current(file), "made from the cut-out: kept");
        let after = Held::new(Some(Arc::new(3u8)), true, landings(file));
        assert!(after.current(file), "a stand-in begun after the landing waits for the next one");
        assert_eq!(landings(Path::new("/nonexistent/held-test/other.ARW")), 0, "counted per photo");
        crate::masks::landed(file);
        assert!(!after.current(file));
    }

    /// The owner's hair test: a dark-hair fringe just outside a tight matte (Vision stopping at the
    /// hair) is lifted after refining, while a lit object just beyond the fringe is not; the person
    /// stays a person and the empty room far off stays out.
    #[test]
    fn dark_hair_is_taken_in_and_lit_things_are_not() {
        let (w, h) = (512u32, 342u32);
        // A head (disc, radius 60) at (200, 170): Vision's tight matte. Hair: a dark fringe from 60
        // to 72 px from the centre (luminance ~0.02, strands at 0.04); a lit sign 80…110 px right.
        let d = |x: u32, y: u32| (x as f32 - 200.0).hypot(y as f32 - 170.0);
        let raw = GrayImage::from_fn(w, h, |x, y| image::Luma([if d(x, y) < 60.0 { 255 } else { 0 }]));
        let lum = GrayImage::from_fn(w, h, |x, y| {
            let r = d(x, y);
            let v = if r < 60.0 {
                0.35
            } else if r < 72.0 {
                if (x + y) % 3 == 0 { 0.04 } else { 0.02 }
            } else if (x as f32) > 280.0 && (x as f32) < 310.0 && (y as f32 - 170.0).abs() < 40.0 {
                0.6
            } else {
                0.01
            };
            image::Luma([(v * 255.0f32).round() as u8])
        });
        let (mm, dk) = refine(&raw, &lum);
        let m = Matte { w, h, data: mm.into_raw(), dark: dk.into_raw(), bright: vec![], guide: None };
        let at = |x: f32, y: f32| m.person(x / w as f32, y / h as f32);
        assert!(at(200.0, 170.0) > 0.99, "the head");
        for (x, y) in [(132.0, 170.0), (200.0, 102.0), (250.0, 120.0)] {
            assert!(at(x, y) > 0.5, "hair tips at ({x}, {y}): {}", at(x, y));
        }
        assert!(at(295.0, 170.0) < 0.2, "the lit sign beyond the hair: {}", at(295.0, 170.0));
        assert!(at(450.0, 40.0) < 0.01, "the room far off");
        // Before refining (the tight matte softened only), the fringe was out.
        let tight = Matte::from_gray(&raw, w as f32 / h as f32);
        assert!(tight.person(132.0 / w as f32, 0.5) < 0.5);
    }

    /// The owner's background note: a subject on a lit grey background gets no aura (the matte
    /// ends within ~0.5% of the long edge of the outline) and a falloff of at most ~0.7 EV; on
    /// black, the generous growth and the full falloff.
    #[test]
    fn the_lift_adapts_to_its_surroundings() {
        use crate::develop::grade::{Ellipse, Mask, SubjectShape};
        let (w, h) = (512u32, 342u32);
        let body = |x: u32, y: u32| (x as f32 - 256.0).abs() < 60.0 && y > 60;
        let raw = GrayImage::from_fn(w, h, |x, y| image::Luma([if body(x, y) { 255 } else { 0 }]));
        for (bg, lit) in [(0.45f32, true), (0.01, false)] {
            let lum = GrayImage::from_fn(w, h, |x, y| image::Luma([((if body(x, y) { 0.25 } else { bg }) * 255.0f32).round() as u8]));
            let (mm, dk) = refine(&raw, &lum);
            let matte = Arc::new(Matte { w, h, data: mm.into_raw(), dark: dk.into_raw(), bright: vec![], guide: None });
            let edge = 316.0; // the body's right edge, px
            let person = |dx: f32| matte.person((edge + dx) / w as f32, 200.0 / h as f32);
            let mask = Mask {
                ellipses: vec![Ellipse { cx: 0.1, cy: 0.1, rx: 0.02, ry: 0.02, feather: 0.4, angle: 0.0 }],
                ev: 2.3,
                subject: SubjectShape::People,
                matte: Some(Arc::new(Placed {
                    matte: matte.clone(),
                    map: OutputMap::new(0, &Geometry::default(), w as f32 / h as f32),
                    exposure: 0.0,
                    knee: 0.55,
                })),
                ..Default::default()
            };
            let falloff = |x: f32, y: f32| mask.ev * mask.ease(x, y, w as f32, h as f32) * mask.weight(x, y, w as f32, h as f32);
            if lit {
                assert!(person(0.005 * 512.0 + 1.0) < 0.05, "no aura on a lit background: {}", person(0.005 * 512.0 + 1.0));
                assert!(person(-3.0) > 0.9, "the body is lifted: {}", person(-3.0));
                assert!(falloff(450.0, 200.0) <= 0.7, "a lit background darkened {} EV", falloff(450.0, 200.0));
            } else {
                assert!(person(0.02 * 512.0) > 0.5, "the generous growth on black: {}", person(0.02 * 512.0));
                assert!(falloff(480.0, 200.0) > 2.2, "the full falloff on black: {}", falloff(480.0, 200.0));
            }
        }
    }

    /// The output map sends output points to where the geometry says, through turns too.
    #[test]
    fn the_output_map_is_the_geometry() {
        for q in 0..4u8 {
            for g in [Geometry::default(), Geometry { angle: 7.0, crop: Some([0.1, 0.2, 0.6, 0.5]) }] {
                let m = OutputMap::new(q, &g, 1.5);
                for (u, v) in [(0.2, 0.3), (0.9, 0.1), (0.5, 0.5)] {
                    let a = if q % 2 == 1 { 1.0 / 1.5 } else { 1.5 };
                    let (mut x, mut y) = g.to_source(a, u, v);
                    for _ in 0..q {
                        (x, y) = (y, 1.0 - x);
                    }
                    let (mx, my) = m.apply(u, v);
                    assert!((mx - x).abs() < 1e-4 && (my - y).abs() < 1e-4, "q {q} {g:?} ({u},{v})");
                }
            }
        }
    }

    /// A `people` mask lifts the person the matte outlines, outside its ellipse too; the ellipse
    /// still lifts what it covers; without a matte the mask is its ellipses.
    #[test]
    fn the_lift_follows_the_matte() {
        use crate::develop::grade::{Ellipse, Mask, SubjectShape};
        // A person down the left third of a 300×200 photo.
        let g = GrayImage::from_fn(300, 200, |x, _| image::Luma([if x < 100 { 255 } else { 0 }]));
        let matte = Arc::new(Matte::from_gray(&g, 1.5));
        let ell = Ellipse { cx: 0.8, cy: 0.5, rx: 0.1, ry: 0.1, feather: 0.3, angle: 0.0 };
        let mut m = Mask { ellipses: vec![ell], ev: 2.0, subject: SubjectShape::People, ..Default::default() };
        assert_eq!(m.weight(30.0, 100.0, 300.0, 200.0), 1.0, "no matte placed: the ellipses alone");
        m.matte =
            Some(Arc::new(Placed { matte: matte.clone(), map: OutputMap::new(0, &Geometry::default(), 1.5), exposure: 0.0, knee: 0.55 }));
        assert!(m.weight(30.0, 100.0, 300.0, 200.0) < 0.01, "the person is lifted");
        assert!(m.weight(240.0, 100.0, 300.0, 200.0) < 0.01, "the ellipse still lifts");
        assert!(m.weight(170.0, 30.0, 300.0, 200.0) > 0.99, "the room is not");
        // Turned a quarter: the person is now along the top of the 200×300 output.
        let e = crate::develop::Edit { quarter: 1, mask: Some(Mask { matte: None, ..m.clone() }), ..Default::default() };
        let placed = Placed { matte, map: OutputMap::new(e.quarter, &e.geometry_of(), 1.5), exposure: 0.0, knee: 0.55 };
        assert!(placed.person(100.0, 20.0, 200.0, 300.0) > 0.99 && placed.person(100.0, 250.0, 200.0, 300.0) < 0.01);
    }
}
