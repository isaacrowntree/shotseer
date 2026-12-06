//! The facial-skin mask the face retouch (`retouch`, ADR 0032) works through: where on each face
//! wrinkles may be softened, and where the under-eyes are.
//!
//! A [`SkinMap`] covers the **upright photo** (like the person matte and the face keep-outs), so turns
//! and crops keep it on the faces: renders sample it through the edit's crop, straighten and quarter
//! turns ([`Placed`], `matte::OutputMap`). Two channels: `skin`, the face's skin (its outline, the
//! forehead up to an estimated hairline, less the eyes and lids, brows, lips and nostrils, each with a
//! margin, then feathered inward so it reaches nothing at those parts' edges) faded out on faces much
//! smaller than the main one; `eyes`, the zone under each eye that Under-eyes acts on. What isn't skin
//! inside it (hair across the forehead, sunglasses, a beard) is left out per pixel at render time by
//! `retouch::skin_test`, at the render's own resolution.
//!
//! Where the mask comes from is a [`SkinSource`]: [`Landmarks`] (the face engine's outlines: Apple
//! Vision's landmarks on a Mac, the ONNX face mesh elsewhere, `faces::Regions`) for now. A
//! segmentation model that outlines facial skin itself (Meta's SAM 3 with a "face skin" prompt is being
//! evaluated for licence and speed on Apple silicon) plugs in as another source: it returns the same
//! map (its segment as `skin`, the landmarks' under-eye zones as `eyes`), and nothing downstream
//! changes. Made once per photo from the camera's picture and cached by content in
//! `<cache>/shotseer/skin/v<VERSION>` ([`for_photo`]); none where no engine runs or no face is found.
//! `SHOTSEER_TEST_SKIN=<png>` gives every photo that map (red skin, green under-eyes; tests).

use super::matte::OutputMap;
use crate::faces::Regions;
use image::RgbImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The map's long edge, px.
pub const EDGE: u32 = 1024;
/// A face's width taken as this many eye distances (what the retouch's radii are shares of).
pub const FACE_PER_EYES: f32 = 2.5;
/// The bump when how the map is made changes (its cache key).
const VERSION: u32 = 2;

/// A facial-skin map over the upright photo (any aspect, sampled by fractions): `skin` and `eyes`
/// (0…255 each), and the main face's width as a share of the photo's long edge (`face`), which the
/// retouch's radii follow.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinMap {
    pub w: u32,
    pub h: u32,
    pub skin: Vec<u8>,
    pub eyes: Vec<u8>,
    pub face: f32,
}

impl SkinMap {
    /// (skin, under-eyes) at a point (fractions of the photo), bilinear with texel centres at
    /// (i + ½) / w and edges clamped (as a GL texture with LINEAR filtering), each brought to an 8-bit
    /// step as the Edit view's texture sampler returns it.
    #[inline]
    pub fn at(&self, u: f32, v: f32) -> (f32, f32) {
        let x = (u * self.w as f32 - 0.5).clamp(0.0, self.w as f32 - 1.0);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, self.h as f32 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w as usize - 1), (y0 + 1).min(self.h as usize - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let s = |d: &[u8]| {
            let p = |i: usize, j: usize| d[j * self.w as usize + i] as f32;
            let top = p(x0, y0) + (p(x1, y0) - p(x0, y0)) * fx;
            let bot = p(x0, y1) + (p(x1, y1) - p(x0, y1)) * fx;
            (top + (bot - top) * fy).round() / 255.0
        };
        (s(&self.skin), s(&self.eyes))
    }

    /// As an RGB picture: red the skin, green the under-eyes (the cache, the Edit view's texture).
    pub fn rgb(&self) -> RgbImage {
        RgbImage::from_fn(self.w, self.h, |x, y| {
            let i = (y * self.w + x) as usize;
            image::Rgb([self.skin[i], self.eyes[i], 0])
        })
    }

    /// From [`SkinMap::rgb`]'s picture.
    pub fn from_rgb(img: &RgbImage, face: f32) -> SkinMap {
        SkinMap {
            w: img.width(),
            h: img.height(),
            skin: img.pixels().map(|p| p[0]).collect(),
            eyes: img.pixels().map(|p| p[1]).collect(),
            face,
        }
    }
}

/// Where a facial-skin map comes from (ADR 0032): the face engine's landmarks now; a skin
/// segmentation (SAM 3) later, as another implementation.
pub trait SkinSource {
    /// Its name, part of the cache key (a map made by another source is made again).
    fn id(&self) -> String;
    /// The map of an upright picture, in its aspect; None when no face is found. An error: it couldn't look.
    fn skin(&self, upright: &RgbImage) -> anyhow::Result<Option<SkinMap>>;
}

/// The face engine's outlines ([`crate::faces::Engine::skin_faces`]) drawn into a map.
pub struct Landmarks<'a>(pub &'a crate::faces::Engine);

impl SkinSource for Landmarks<'_> {
    fn id(&self) -> String {
        format!("landmarks:{}", self.0.id())
    }

    fn skin(&self, upright: &RgbImage) -> anyhow::Result<Option<SkinMap>> {
        let faces = self.0.skin_faces(upright)?;
        let (w, h) = (upright.width() as f32, upright.height() as f32);
        // In fractions of the picture.
        let regions: Vec<Regions> = faces
            .into_iter()
            .filter_map(|f| f.regions)
            .map(|r| {
                let f = |v: &[[f32; 2]]| v.iter().map(|p| [p[0] / w, p[1] / h]).collect::<Vec<_>>();
                Regions {
                    contour: f(&r.contour),
                    closed: r.closed,
                    eyes: [f(&r.eyes[0]), f(&r.eyes[1])],
                    brows: [f(&r.brows[0]), f(&r.brows[1])],
                    lips: f(&r.lips),
                    nose: f(&r.nose),
                }
            })
            .collect();
        let (mw, mh) = dims(w / h.max(1.0));
        let pic = image::imageops::resize(upright, mw, mh, image::imageops::FilterType::Triangle);
        Ok(draw_on(&regions, w / h.max(1.0), Some(&pic)))
    }
}

/// The map's size for a photo of `aspect`.
pub fn dims(aspect: f32) -> (u32, u32) {
    let a = aspect.max(1e-3);
    if a >= 1.0 { (EDGE, ((EDGE as f32 / a).round() as u32).max(1)) } else { (((EDGE as f32 * a).round() as u32).max(1), EDGE) }
}

fn centroid(p: &[[f32; 2]]) -> [f32; 2] {
    let n = p.len().max(1) as f32;
    [p.iter().map(|q| q[0]).sum::<f32>() / n, p.iter().map(|q| q[1]).sum::<f32>() / n]
}

fn inside(poly: &[[f32; 2]], x: f32, y: f32) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] {
            c = !c;
        }
    }
    c
}

/// Distance from (x, y) to a polyline (closed: back to its start).
fn dist(line: &[[f32; 2]], closed: bool, x: f32, y: f32) -> f32 {
    let n = line.len();
    if n == 0 {
        return f32::INFINITY;
    }
    if n == 1 {
        return (x - line[0][0]).hypot(y - line[0][1]);
    }
    let segs = if closed { n } else { n - 1 };
    (0..segs)
        .map(|i| {
            let (a, b) = (line[i], line[(i + 1) % n]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let t = (((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
            (x - a[0] - t * dx).hypot(y - a[1] - t * dy)
        })
        .fold(f32::INFINITY, f32::min)
}

/// A face's parts in mask pixels, with what the drawing needs.
struct Face {
    outline: Vec<[f32; 2]>,
    eyes: [Vec<[f32; 2]>; 2],
    brows: [Vec<[f32; 2]>; 2],
    lips: Vec<[f32; 2]>,
    nose: Vec<[f32; 2]>,
    /// Eye distance (px), the eye line's direction and the face's "down" (towards the chin).
    iod: f32,
    along: [f32; 2],
    down: [f32; 2],
}

impl Face {
    /// From outlines in fractions of a `w`×`h` map. The forehead of a jaw-only outline (Vision's) is
    /// a half ellipse over the jaw's ends reaching [`FOREHEAD`] eye distances above the brows.
    fn of(r: &Regions, w: f32, h: f32) -> Option<Face> {
        let px = |v: &[[f32; 2]]| v.iter().map(|p| [p[0] * w, p[1] * h]).collect::<Vec<_>>();
        let (eyes, brows) = ([px(&r.eyes[0]), px(&r.eyes[1])], [px(&r.brows[0]), px(&r.brows[1])]);
        let (lips, nose, contour) = (px(&r.lips), px(&r.nose), px(&r.contour));
        if eyes.iter().any(|e| e.len() < 3) || contour.len() < 3 {
            return None;
        }
        let (e0, e1) = (centroid(&eyes[0]), centroid(&eyes[1]));
        let iod = (e1[0] - e0[0]).hypot(e1[1] - e0[1]);
        if iod < 4.0 {
            return None;
        }
        let along = [(e1[0] - e0[0]) / iod, (e1[1] - e0[1]) / iod];
        // Down: perpendicular to the eye line, towards the mouth (else the nose).
        let mid = [(e0[0] + e1[0]) / 2.0, (e0[1] + e1[1]) / 2.0];
        let below = if lips.is_empty() { centroid(&nose) } else { centroid(&lips) };
        let mut down = [-along[1], along[0]];
        if (below[0] - mid[0]) * down[0] + (below[1] - mid[1]) * down[1] < 0.0 {
            down = [-down[0], -down[1]];
        }
        let outline = if r.closed {
            contour
        } else {
            // The jaw from one end to the other, then back over the forehead.
            let (j0, jn) = (contour[0], contour[contour.len() - 1]);
            let c = [(j0[0] + jn[0]) / 2.0, (j0[1] + jn[1]) / 2.0];
            let half = (jn[0] - j0[0]).hypot(jn[1] - j0[1]) / 2.0;
            if half < 1.0 {
                return None;
            }
            let e = [(jn[0] - j0[0]) / (2.0 * half), (jn[1] - j0[1]) / (2.0 * half)];
            let up = [-down[0], -down[1]];
            // The brows' highest point above the jaw ends' centre, plus the forehead.
            let top = brows.iter().flatten().map(|p| (p[0] - c[0]) * up[0] + (p[1] - c[1]) * up[1]).fold(0.0f32, f32::max);
            let b = top + FOREHEAD * iod;
            let mut v = contour.clone();
            let n = 16;
            for k in 1..n {
                let t = std::f32::consts::PI * k as f32 / n as f32;
                let (ct, st) = (t.cos() * half, t.sin() * b);
                v.push([c[0] + ct * e[0] + st * up[0], c[1] + ct * e[1] + st * up[1]]);
            }
            v
        };
        Some(Face { outline, eyes, brows, lips, nose, iod, along, down })
    }

    /// Whether a mask pixel is the face's skin (inside its outline, away from its parts).
    fn skin(&self, x: f32, y: f32) -> bool {
        if !inside(&self.outline, x, y) {
            return false;
        }
        let d = self.iod;
        let near =
            |poly: &[[f32; 2]], closed: bool, m: f32| poly.len() >= 2 && (closed && inside(poly, x, y) || dist(poly, closed, x, y) < m * d);
        !(self.eyes.iter().any(|e| near(e, true, EYE_MARGIN))
            || self.brows.iter().any(|b| near(b, false, BROW_MARGIN))
            || near(&self.lips, true, LIP_MARGIN)
            || near(&self.nose, true, NOSE_MARGIN))
    }

    /// The under-eye weight at a mask pixel (0…1): an ellipse under each eye, smooth to its edge.
    fn under_eyes(&self, x: f32, y: f32) -> f32 {
        self.eyes
            .iter()
            .map(|e| {
                let c = centroid(e);
                let ew =
                    e.iter().map(|p| (p[0] - c[0]) * self.along[0] + (p[1] - c[1]) * self.along[1]).fold(0.0f32, |m, v| m.max(v.abs()))
                        * 2.0;
                let o = [c[0] + self.down[0] * 0.55 * ew, c[1] + self.down[1] * 0.55 * ew];
                let (dx, dy) = (x - o[0], y - o[1]);
                let a = (dx * self.along[0] + dy * self.along[1]) / (0.75 * ew).max(1e-3);
                let b = (dx * self.down[0] + dy * self.down[1]) / (0.42 * ew).max(1e-3);
                let r = a.hypot(b);
                let t = (1.0 - r).clamp(0.0, 1.0) / 0.5;
                let t = t.min(1.0);
                t * t * (3.0 - 2.0 * t)
            })
            .fold(0.0, f32::max)
    }

    fn bbox(&self) -> [f32; 4] {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &self.outline {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        [x0, y0, x1, y1]
    }
}

/// How far above the brows the forehead reaches, in eye distances, where the outline doesn't say
/// (the skin test takes the hair out where it starts lower).
pub const FOREHEAD: f32 = 0.85;
/// The margins round the face's parts, in eye distances: lids and lashes, the brows' hairs, the lip
/// line, the nostrils' edges.
pub const EYE_MARGIN: f32 = 0.12;
pub const BROW_MARGIN: f32 = 0.14;
pub const LIP_MARGIN: f32 = 0.08;
pub const NOSE_MARGIN: f32 = 0.05;
/// The feather (Gaussian sigma) in eye distances; the skin is first eroded by as much, so the mask
/// reaches nothing at the parts' edges and the face's outline.
pub const FEATHER: f32 = 0.05;
/// A face smaller than the main one (eye distance) is retouched less, fading out between these
/// shares: the radii follow the main face, and on a much smaller one they'd reach its features.
pub const FADE: (f32, f32) = (0.35, 0.65);

/// Eyewear: what isn't skin round the eyes and reaches past their margins (a lens) is opened by
/// `EYEWEAR.0` (lashes and lid lines drop out) and grown by `EYEWEAR.1` beyond, in eye distances, so
/// a frame the colour of skin is left alone. Looked for within `EYEWEAR.2` of each eye's centre.
pub const EYEWEAR: (f32, f32, f32) = (0.05, 0.12, 0.75);

/// A map from face outlines (fractions of the photo) for a photo of `aspect`; None without a face.
pub fn draw(faces: &[Regions], aspect: f32) -> Option<SkinMap> {
    draw_on(faces, aspect, None)
}

/// [`draw`], with the picture at the map's size (`dims`) to find eyewear on ([`EYEWEAR`]).
pub fn draw_on(faces: &[Regions], aspect: f32, pic: Option<&RgbImage>) -> Option<SkinMap> {
    let (w, h) = dims(aspect);
    let pic = pic.filter(|p| p.dimensions() == (w, h));
    let faces: Vec<Face> = faces.iter().filter_map(|r| Face::of(r, w as f32, h as f32)).collect();
    let main = faces.iter().map(|f| f.iod).fold(0.0, f32::max);
    if faces.is_empty() || main <= 0.0 {
        return None;
    }
    let (wu, hu) = (w as usize, h as usize);
    let mut skin = vec![0f32; wu * hu];
    let mut eyes = vec![0f32; wu * hu];
    for f in &faces {
        let t = ((f.iod / main - FADE.0) / (FADE.1 - FADE.0)).clamp(0.0, 1.0);
        let fade = t * t * (3.0 - 2.0 * t);
        if fade <= 0.0 {
            continue;
        }
        // This face's skin, eroded and feathered on its own (a neighbour's doesn't bleed into it).
        let s = FEATHER * f.iod;
        let pad = (4.0 * s).ceil() + 2.0;
        let [x0, y0, x1, y1] = f.bbox();
        let (bx0, by0) = ((x0 - pad).floor().max(0.0) as usize, (y0 - pad).floor().max(0.0) as usize);
        let (bx1, by1) = (((x1 + pad).ceil() as usize).min(wu), ((y1 + pad).ceil() as usize).min(hu));
        if bx1 <= bx0 || by1 <= by0 {
            continue;
        }
        let (bw, bh) = (bx1 - bx0, by1 - by0);
        let mut m = vec![0f32; bw * bh];
        let mut ue = vec![0f32; bw * bh];
        for j in 0..bh {
            for i in 0..bw {
                let (x, y) = ((bx0 + i) as f32 + 0.5, (by0 + j) as f32 + 0.5);
                if f.skin(x, y) {
                    m[j * bw + i] = 1.0;
                }
                ue[j * bw + i] = f.under_eyes(x, y);
            }
        }
        if let Some(pic) = pic {
            eyewear(f, pic, &mut m, [bx0, by0, bw, bh]);
        }
        let r = s.round().max(1.0) as usize;
        let eroded = erode(&m, bw, bh, r);
        let soft = super::matte::blur_f(&eroded, bw, bh, s.max(0.5));
        for j in 0..bh {
            for i in 0..bw {
                let k = (by0 + j) * wu + bx0 + i;
                let v = soft[j * bw + i] * fade;
                skin[k] = skin[k].max(v);
                eyes[k] = eyes[k].max(ue[j * bw + i] * v.min(1.0).sqrt().min(1.0));
            }
        }
    }
    let code = |v: &f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let face = FACE_PER_EYES * main / w.max(h) as f32;
    Some(SkinMap { w, h, skin: skin.iter().map(code).collect(), eyes: eyes.iter().map(code).collect(), face })
}

/// Takes eyewear out of a face's skin `m` (the box `[x, y, w, h]` of the map): see [`EYEWEAR`].
fn eyewear(f: &Face, pic: &RgbImage, m: &mut [f32], [bx0, by0, bw, bh]: [usize; 4]) {
    let d = f.iod;
    let centres: Vec<[f32; 2]> = f.eyes.iter().map(|e| centroid(e)).collect();
    let mut lens = vec![0f32; bw * bh];
    for j in 0..bh {
        for i in 0..bw {
            let (x, y) = ((bx0 + i) as f32 + 0.5, (by0 + j) as f32 + 0.5);
            if !centres.iter().any(|c| (x - c[0]).hypot(y - c[1]) < EYEWEAR.2 * d) {
                continue;
            }
            let p = pic.get_pixel((bx0 + i) as u32, (by0 + j) as u32);
            let c = [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0];
            lens[j * bw + i] = 1.0 - super::retouch::skin_test(c);
        }
    }
    let lens: Vec<f32> = lens.iter().map(|v| if *v > 0.5 { 1.0 } else { 0.0 }).collect();
    let open = (EYEWEAR.0 * d).round().max(1.0) as usize;
    let grow = ((EYEWEAR.0 + EYEWEAR.1) * d).round().max(1.0) as usize;
    // Opened over the eyes too (a lash on an eye is thin either way), then only what reaches past the
    // eyes' own holes counts: a bare eye is no eyewear.
    let mut opened = erode(&lens, bw, bh, open);
    for j in 0..bh {
        for i in 0..bw {
            let (x, y) = ((bx0 + i) as f32 + 0.5, (by0 + j) as f32 + 0.5);
            if f.eyes.iter().any(|e| inside(e, x, y) || dist(e, true, x, y) < EYE_MARGIN * d) {
                opened[j * bw + i] = 0.0;
            }
        }
    }
    let kept = super::matte::dilate(&opened, bw, bh, grow);
    for (v, k) in m.iter_mut().zip(kept) {
        *v *= 1.0 - k;
    }
}

/// Grey-level erosion by a (2r+1)² square, separable.
fn erode(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let inv: Vec<f32> = v.iter().map(|x| 1.0 - x).collect();
    super::matte::dilate(&inv, w, h, r).into_iter().map(|x| 1.0 - x).collect()
}

/// A skin map placed in a render's output: sampled through the output → upright-photo map, with the
/// main face's width as a share of the output's long edge (`face`).
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub map: Arc<SkinMap>,
    pub at: OutputMap,
    pub face: f32,
}

impl Placed {
    /// The map placed for an edit with `quarter` turns and geometry `g` on a photo of upright aspect
    /// `upright`: the face's share of the output's long edge is its share of the photo's, zoomed by
    /// the straighten's fill and over the crop's share (`Geometry::scale`).
    pub fn new(map: Arc<SkinMap>, quarter: u8, g: &super::Geometry, upright: f32) -> Placed {
        Placed { at: OutputMap::new(quarter, g, upright), face: output_face(map.face, quarter, g, upright), map }
    }

    /// (skin, under-eyes) at output pixel centre (`x`, `y`) of a `w`×`h` output.
    #[inline]
    pub fn at(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
        let (u, v) = self.at.apply(x / w, y / h);
        self.map.at(u, v)
    }
}

/// The main face's width as a share of the output's long edge (mirrored in `lib/gpu/uniforms.ts`).
pub fn output_face(face: f32, quarter: u8, g: &super::Geometry, upright: f32) -> f32 {
    let a = if quarter % 2 == 1 { 1.0 / upright.max(1e-3) } else { upright.max(1e-3) };
    let (k, share) = g.scale(a);
    face * k / share.max(1e-3)
}

fn cache_dir() -> PathBuf {
    std::env::var_os("SHOTSEER_SKIN_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("skin"))
        .join(format!("v{VERSION}"))
}

fn key(file: &Path, source: &str) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    Some(blake3::hash(format!("{}|{}|{t}|{EDGE}|{source}", file.display(), m.len()).as_bytes()).to_hex().to_string())
}

static MEMORY: Mutex<Option<HashMap<String, Option<Arc<SkinMap>>>>> = Mutex::new(None);

/// The face engine, loaded once and kept: the ONNX route loads three models, which every render
/// (even one whose map is cached) would otherwise load again. Not loading isn't kept, so face models
/// installed later are found.
fn engine() -> Option<Arc<crate::faces::Engine>> {
    static ENGINE: Mutex<Option<Arc<crate::faces::Engine>>> = Mutex::new(None);
    let mut e = ENGINE.lock().unwrap_or_else(|p| p.into_inner());
    if e.is_none() {
        *e = crate::faces::Engine::load().map(Arc::new);
    }
    e.clone()
}

/// The picture the map is made from: the camera's, upright, at most this long.
const LOOK_PX: u32 = 2048;

/// The facial-skin map of a photo (its shot's key file), made once and cached; None where no face
/// engine runs or no face is found.
pub fn for_photo(file: &Path) -> Option<Arc<SkinMap>> {
    let file = super::edit_key(file);
    if let Some(p) = std::env::var_os("SHOTSEER_TEST_SKIN") {
        let img = image::open(p).ok()?.to_rgb8();
        let face = std::env::var("SHOTSEER_TEST_SKIN_FACE").ok().and_then(|v| v.parse().ok()).unwrap_or(0.2);
        return Some(Arc::new(SkinMap::from_rgb(&img, face)));
    }
    let engine = engine()?;
    let source = Landmarks(&engine);
    let k = key(&file, &source.id())?;
    {
        let mut mem = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = mem.get_or_insert_with(HashMap::new).get(&k) {
            return m.clone();
        }
    }
    let (png, meta) = (cache_dir().join(format!("{k}.png")), cache_dir().join(format!("{k}.face")));
    let made: Option<Arc<SkinMap>> = match std::fs::read_to_string(&meta) {
        // An empty face file: looked, no face.
        Ok(s) if s.trim().is_empty() => None,
        Ok(s) => {
            let face: f32 = s.trim().parse().ok()?;
            Some(Arc::new(SkinMap::from_rgb(&image::open(&png).ok()?.to_rgb8(), face)))
        }
        Err(_) => {
            let d = super::decode_base(&file, LOOK_PX, super::Base::Camera)?;
            let img = crate::preview::orient(d.image, d.orientation);
            let m = source.skin(&img).ok()?;
            let _ = std::fs::create_dir_all(cache_dir());
            match &m {
                Some(m) => {
                    let _ = m.rgb().save(&png);
                    let _ = std::fs::write(&meta, m.face.to_string());
                }
                None => {
                    let _ = std::fs::write(&meta, "");
                }
            }
            m.map(Arc::new)
        }
    };
    let mut mem = MEMORY.lock().unwrap_or_else(|p| p.into_inner());
    let mem = mem.get_or_insert_with(HashMap::new);
    if mem.len() > 64 {
        mem.clear();
    }
    mem.insert(k, made.clone());
    made
}

/// A photo's skin map for the Edit view's GPU preview: `w`×`h`, `data` base64 of RGB bytes (red the
/// skin, green the under-eyes), rows top first; `face` the main face's width as a share of the
/// upright photo's long edge.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type)]
pub struct SkinWire {
    pub w: u32,
    pub h: u32,
    pub data: String,
    pub face: f32,
}

/// [`for_photo`] for the preview.
pub fn wire(file: &Path) -> Option<SkinWire> {
    use base64::Engine as _;
    let m = for_photo(file)?;
    Some(SkinWire { w: m.w, h: m.h, data: base64::engine::general_purpose::STANDARD.encode(m.rgb().into_raw()), face: m.face })
}

/// The edit as the renderers read it: with the face retouch on, the photo's skin map placed in this
/// output (none to be had: the retouch does nothing).
pub fn resolve(file: &Path, e: &super::Edit, upright: f32) -> super::Edit {
    if !e.uses_retouch() || e.skin.is_some() {
        return e.clone();
    }
    match for_photo(file) {
        Some(map) => super::Edit { skin: Some(Arc::new(Placed::new(map, e.quarter, &e.geometry_of(), upright))), ..e.clone() },
        None => e.clone(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A frontal face drawn as Vision gives it (jaw only), in fractions of a 3:2 photo.
    pub(crate) fn face_regions(cx: f32, cy: f32, s: f32) -> Regions {
        // s: the eye distance as a share of the photo's width; y scaled by the aspect (3:2).
        let p = |x: f32, y: f32| [cx + x * s, cy + y * s * 1.5];
        let ring = |ox: f32, oy: f32, rx: f32, ry: f32, n: usize| {
            (0..n)
                .map(|k| {
                    let t = std::f32::consts::TAU * k as f32 / n as f32;
                    p(ox + rx * t.cos(), oy + ry * t.sin())
                })
                .collect::<Vec<_>>()
        };
        let jaw = (0..=16)
            .map(|k| {
                let t = std::f32::consts::PI * k as f32 / 16.0;
                p(-t.cos(), 0.1 + 1.3 * t.sin())
            })
            .collect();
        Regions {
            contour: jaw,
            closed: false,
            eyes: [ring(-0.5, 0.0, 0.22, 0.09, 8), ring(0.5, 0.0, 0.22, 0.09, 8)],
            brows: [vec![p(-0.75, -0.28), p(-0.5, -0.35), p(-0.25, -0.3)], vec![p(0.25, -0.3), p(0.5, -0.35), p(0.75, -0.28)]],
            lips: ring(0.0, 0.85, 0.35, 0.13, 12),
            nose: ring(0.0, 0.5, 0.18, 0.1, 8),
        }
    }

    fn sample(m: &SkinMap, x: f32, y: f32) -> (f32, f32) {
        m.at(x, y)
    }

    /// Cheeks, forehead and chin are skin; eyes, brows, lips, nostrils and the background aren't;
    /// the under-eye zone sits below the eyes, inside the skin.
    #[test]
    fn the_map_covers_skin_and_leaves_the_features_out() {
        let r = face_regions(0.5, 0.45, 0.1);
        let m = draw(&[r], 1.5).unwrap();
        let at = |x: f32, y: f32| sample(&m, 0.5 + x * 0.1, 0.45 + y * 0.15);
        for (name, x, y) in
            [("cheek", -0.6, 0.45), ("cheek", 0.6, 0.45), ("forehead", 0.0, -0.6), ("chin", 0.0, 1.15), ("nose bridge", 0.0, 0.15)]
        {
            assert!(at(x, y).0 > 0.6, "{name} at {x},{y}: {:?}", at(x, y));
        }
        for (name, x, y) in [
            ("eye", -0.5, 0.0),
            ("eye", 0.5, 0.0),
            ("brow", -0.5, -0.34),
            ("lips", 0.0, 0.85),
            ("nostrils", 0.0, 0.5),
            ("outside", 1.6, 0.3),
            ("hair", 0.0, -1.6),
        ] {
            assert!(at(x, y).0 < 0.05, "{name} at {x},{y}: {:?}", at(x, y));
        }
        assert!(at(-0.5, 0.3).1 > 0.5 && at(0.5, 0.3).1 > 0.5, "under the eyes: {:?} {:?}", at(-0.5, 0.3), at(0.5, 0.3));
        assert!(at(0.0, 1.0).1 < 0.05 && at(-0.6, -0.6).1 < 0.05, "not elsewhere");
        assert!((m.face - FACE_PER_EYES * 0.1).abs() < 0.01, "face {}", m.face);
    }

    /// Sunglasses: the dark lenses reach past the eyes, so a skin-coloured frame round them is taken out
    /// with them; a bare eye's lashes are not eyewear, and the skin under it stays.
    #[test]
    fn sunglasses_frames_are_not_skin() {
        let (w, h) = dims(1.5);
        let r = face_regions(0.5, 0.45, 0.1);
        let skin = image::Rgb([200u8, 150, 120]);
        // In fractions: lenses 0.42 × 0.3 eye distances round each eye (+ a beige frame 0.06 wide).
        let shade = |glasses: bool| {
            RgbImage::from_fn(w, h, |x, y| {
                let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let (dx, dy) = (((u - 0.5) / 0.1).abs() - 0.5, (v - 0.45) / 0.15);
                let r = (dx / 0.42).hypot(dy / 0.3);
                let lash = dy.abs() < 0.1 && dx.abs() < 0.25;
                match (glasses, r) {
                    (true, r) if r < 1.0 => image::Rgb([30, 28, 30]),
                    (true, r) if r < 1.3 => image::Rgb([205, 185, 160]),
                    _ if !glasses && lash => image::Rgb([25, 20, 20]),
                    _ => skin,
                }
            })
        };
        let at = |m: &SkinMap, x: f32, y: f32| m.at(0.5 + x * 0.1, 0.45 + y * 0.15).0;
        let bare = draw_on(std::slice::from_ref(&r), 1.5, Some(&shade(false))).unwrap();
        let shades = draw_on(std::slice::from_ref(&r), 1.5, Some(&shade(true))).unwrap();
        // The frame's lower edge under each eye (r ≈ 1.15: 0.345 below the centre).
        for x in [-0.5, 0.5] {
            assert!(at(&shades, x, 0.345) < 0.05, "frame at {x}: {}", at(&shades, x, 0.345));
            assert!(at(&bare, x, 0.3) > 0.5, "a bare eye's cheek at {x}: {}", at(&bare, x, 0.3));
        }
        // Cheeks, forehead and chin away from the glasses are skin either way.
        for (x, y) in [(-0.6, 0.6), (0.0, -0.6), (0.0, 1.15)] {
            assert!(at(&shades, x, y) > 0.6, "{x},{y}: {}", at(&shades, x, y));
        }
    }

    /// A face far smaller than the main one is left out; one close in size is in.
    #[test]
    fn small_faces_fade_out() {
        let m = draw(&[face_regions(0.3, 0.45, 0.1), face_regions(0.8, 0.3, 0.025), face_regions(0.8, 0.75, 0.08)], 1.5).unwrap();
        assert!(sample(&m, 0.3 - 0.06, 0.45 + 0.07).0 > 0.6);
        assert!(sample(&m, 0.8 - 0.015, 0.3 + 0.017).0 < 0.02, "the small face");
        assert!(sample(&m, 0.8 - 0.048, 0.75 + 0.054).0 > 0.5, "the near-sized face");
    }

    /// The map is the upright photo's: placed through a quarter turn and a crop it lands on the same
    /// face, and the face's share of the output grows with the crop.
    #[test]
    fn placed_follows_turns_and_crops() {
        let map = Arc::new(draw(&[face_regions(0.5, 0.45, 0.1)], 1.5).unwrap());
        let g = super::super::Geometry { angle: 0.0, crop: Some([0.25, 0.25, 0.5, 0.5]) };
        let p = Placed::new(map.clone(), 0, &g, 1.5);
        assert!((p.face - map.face * 2.0).abs() < 1e-4, "half the frame: twice the share, {}", p.face);
        // The output's centre is the photo's (0.5, 0.5): the nose bridge… a cheek below the eye.
        let (w, h) = (300.0, 200.0);
        let cheek = (0.5 - 0.06, 0.45 + 0.0675);
        let out = ((cheek.0 - 0.25) / 0.5 * w, (cheek.1 - 0.25) / 0.5 * h);
        assert!(p.at(out.0, out.1, w, h).0 > 0.6);
        // Turned right: the upright photo's left edge is the output's top.
        let t = Placed::new(map.clone(), 1, &super::super::Geometry::default(), 1.5);
        let (ow, oh) = (200.0, 300.0);
        // Upright (u, v) shows at output (1 − v, u) when turned right.
        let o = ((1.0 - cheek.1) * ow, cheek.0 * oh);
        assert!(t.at(o.0, o.1, ow, oh).0 > 0.6, "{:?}", t.at(o.0, o.1, ow, oh));
    }
}
