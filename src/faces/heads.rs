//! Heads for face keep-outs (stream AUTOFACE): where the people's faces are in a developed picture,
//! so Pop and Sheen leave them as shot. The cull's face pass ([`super::Engine::analyse`]) is tuned
//! for sharp, upright, well-lit faces it can measure eyes on; a club night has faces blurred by a
//! slow shutter, side-on, in purple light, small, or tilted 30–90°, and the cull missed many. Here:
//!
//! - the picture is the edit's developed, exposure-lifted render (the caller's job, `develop::autoface`);
//! - it is looked at upright and turned 90°, 180° and 270° (a tilted head is upright in one of them),
//!   every result mapped back to the upright picture;
//! - on macOS Apple Vision gives face rectangles (its latest revision, which finds profiles), upper
//!   bodies, body poses (nose, eyes, ears, neck) and a person segmentation mask; elsewhere the face
//!   engine's detector runs on the four turns;
//! - [`fuse`] groups what agrees on one head: a face box when there is one, else the head the pose's
//!   joints outline, else the top of an upper body; and gates it on the scores, on the person mask
//!   (a head is inside a person: DSC00960's "face" on an empty wall is not), and, off a Mac, on the
//!   pixels looking like skin or hair at all.

use image::{GrayImage, RgbImage};
use serde::{Deserialize, Serialize};

/// The rules [`fuse`] applies: part of every cache key (`develop::autoface`), so a change re-measures.
pub const RULES: &str = "h2";

/// A box an engine found, in px of the picture it was given (top-left origin), with its confidence.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub rect: [f32; 4],
    pub score: f32,
}

/// One body joint (`nose`, `left_eye`, `right_eye`, `left_ear`, `right_ear`, `neck`, `left_shoulder`,
/// `right_shoulder`; and for telling people apart, `develop::people`: `left_elbow`, `right_elbow`,
/// `left_wrist`, `right_wrist`, `left_hip`, `right_hip`, `left_knee`, `right_knee`) in px, with its
/// confidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub name: String,
    pub at: [f32; 2],
    pub score: f32,
}

/// One body pose: its head and shoulder joints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub joints: Vec<Joint>,
    pub score: f32,
}

/// Where people are: a small mask (0…255) over the whole picture, any size (sampled by fractions).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersonMask {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

/// The long edge [`PersonMask`]s are kept at.
const MASK_EDGE: u32 = 192;

impl PersonMask {
    /// A mask from a segmentation of any size, kept at [`MASK_EDGE`] in the picture's aspect.
    pub fn from_gray(g: &GrayImage, pic_w: u32, pic_h: u32) -> PersonMask {
        let l = pic_w.max(pic_h).max(1) as f32;
        let (w, h) = (
            ((pic_w as f32 / l) * MASK_EDGE as f32).round().max(1.0) as u32,
            ((pic_h as f32 / l) * MASK_EDGE as f32).round().max(1.0) as u32,
        );
        let small = image::imageops::resize(g, w, h, image::imageops::FilterType::Triangle);
        PersonMask { w, h, data: small.into_raw() }
    }

    /// The mask at a point (fractions of the picture), 0…1.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        let i = ((x * self.w as f32) as i64).clamp(0, self.w as i64 - 1) as usize;
        let j = ((y * self.h as f32) as i64).clamp(0, self.h as i64 - 1) as usize;
        self.data[j * self.w as usize + i] as f32 / 255.0
    }

    /// The share of a box (fractions of the picture) that is a person (mask over a half).
    pub fn cover(&self, b: [f32; 4]) -> f32 {
        let (mut on, mut n) = (0, 0);
        for j in 0..8 {
            for i in 0..8 {
                let (x, y) = (b[0] + b[2] * (i as f32 + 0.5) / 8.0, b[1] + b[3] * (j as f32 + 0.5) / 8.0);
                if (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y) {
                    n += 1;
                    if self.at(x, y) > 0.5 {
                        on += 1;
                    }
                }
            }
        }
        if n == 0 { 0.0 } else { on as f32 / n as f32 }
    }

    /// The people in the mask: each connected area (over a half) of at least `min_share` of the
    /// picture, as a label per mask pixel (0: none) and each area's box (fractions) and share.
    pub fn people(&self, min_share: f32) -> (Vec<u16>, Vec<([f32; 4], f32)>) {
        let (w, h) = (self.w as usize, self.h as usize);
        let mut label = vec![0u16; w * h];
        let mut found: Vec<([f32; 4], f32)> = vec![];
        let mut next = 0u16;
        for start in 0..w * h {
            if label[start] != 0 || self.data[start] <= 127 || next == u16::MAX - 1 {
                continue;
            }
            next += 1;
            let (mut x0, mut y0, mut x1, mut y1, mut n) = (w, h, 0, 0, 0usize);
            let mut stack = vec![start];
            label[start] = next;
            while let Some(i) = stack.pop() {
                let (x, y) = (i % w, i / w);
                (x0, y0, x1, y1, n) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1), n + 1);
                let mut push = |j: usize| {
                    if label[j] == 0 && self.data[j] > 127 {
                        label[j] = next;
                        stack.push(j);
                    }
                };
                if x > 0 {
                    push(i - 1);
                }
                if x + 1 < w {
                    push(i + 1);
                }
                if y > 0 {
                    push(i - w);
                }
                if y + 1 < h {
                    push(i + w);
                }
            }
            found.push((
                [x0 as f32 / w as f32, y0 as f32 / h as f32, (x1 - x0) as f32 / w as f32, (y1 - y0) as f32 / h as f32],
                n as f32 / (w * h) as f32,
            ));
        }
        // Small areas dropped (their pixels unlabelled), the rest renumbered from 1.
        let mut map = vec![0u16; found.len() + 1];
        let mut kept = vec![];
        for (k, f) in found.into_iter().enumerate() {
            if f.1 >= min_share {
                kept.push(f);
                map[k + 1] = kept.len() as u16;
            }
        }
        for l in &mut label {
            *l = map[*l as usize];
        }
        (label, kept)
    }

    /// The mask turned `q` quarters clockwise.
    fn turned_back(&self, q: u8) -> PersonMask {
        let g = GrayImage::from_raw(self.w, self.h, self.data.clone()).unwrap_or_default();
        let g = match q % 4 {
            1 => image::imageops::rotate270(&g),
            2 => image::imageops::rotate180(&g),
            3 => image::imageops::rotate90(&g),
            _ => g,
        };
        PersonMask { w: g.width(), h: g.height(), data: g.into_raw() }
    }
}

/// Everything the engines saw of a picture's people, in its px (`w`×`h`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub w: u32,
    pub h: u32,
    pub faces: Vec<Cue>,
    pub bodies: Vec<Cue>,
    pub poses: Vec<Pose>,
    pub mask: Option<PersonMask>,
}

/// A point of a picture turned `q` quarters clockwise (`tw`×`th` px) → the upright picture.
fn unturn(p: [f32; 2], q: u8, tw: f32, th: f32) -> [f32; 2] {
    match q % 4 {
        1 => [p[1], tw - p[0]],
        2 => [tw - p[0], th - p[1]],
        3 => [th - p[1], p[0]],
        _ => p,
    }
}

fn unturn_rect(r: [f32; 4], q: u8, tw: f32, th: f32) -> [f32; 4] {
    let a = unturn([r[0], r[1]], q, tw, th);
    let b = unturn([r[0] + r[2], r[1] + r[3]], q, tw, th);
    [a[0].min(b[0]), a[1].min(b[1]), (a[0] - b[0]).abs(), (a[1] - b[1]).abs()]
}

impl Seen {
    /// What was seen in the picture turned `q` quarters clockwise, in the upright picture's px.
    pub fn unturned(self, q: u8) -> Seen {
        let (tw, th) = (self.w as f32, self.h as f32);
        let (w, h) = if q % 2 == 1 { (self.h, self.w) } else { (self.w, self.h) };
        let cue = |c: Cue| Cue { rect: unturn_rect(c.rect, q, tw, th), score: c.score };
        Seen {
            w,
            h,
            faces: self.faces.into_iter().map(cue).collect(),
            bodies: self.bodies.into_iter().map(cue).collect(),
            poses: self
                .poses
                .into_iter()
                .map(|p| Pose {
                    joints: p.joints.into_iter().map(|j| Joint { at: unturn(j.at, q, tw, th), ..j }).collect(),
                    score: p.score,
                })
                .collect(),
            mask: self.mask.map(|m| m.turned_back(q)),
        }
    }

    /// Everything both saw (the first's mask, else the other's).
    pub fn merge(mut self, o: Seen) -> Seen {
        self.faces.extend(o.faces);
        self.bodies.extend(o.bodies);
        self.poses.extend(o.poses);
        if self.mask.is_none() {
            self.mask = o.mask;
        }
        self
    }
}

/// The picture turned `q` quarters clockwise.
pub fn turn(img: &RgbImage, q: u8) -> RgbImage {
    match q % 4 {
        1 => image::imageops::rotate90(img),
        2 => image::imageops::rotate180(img),
        3 => image::imageops::rotate270(img),
        _ => img.clone(),
    }
}

/// What found a head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum By {
    /// A face rectangle.
    Face,
    /// A body pose's head joints (nose, eyes, ears).
    Pose,
    /// The top of an upper body.
    Body,
}

/// A head in the picture: its box as fractions of it, how sure, what found it, and whether it
/// passed the gate (`kept`: it becomes a keep-out; the rest are only for the check).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Head {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
    pub by: By,
    /// Share of the box inside a person (the segmentation mask), when there is one.
    pub person: Option<f32>,
    /// Share of the box's inner ellipse that is lit (not the black room): a face the flash reached.
    pub lit: f32,
    /// How sure the pose is of an eye on it (0 when none, 1 for a face rectangle): a head seen from
    /// behind can still get a guessed nose and eyes, weakly (DSC01129).
    #[serde(default)]
    pub eyes: f32,
    pub kept: bool,
}

fn centre(r: &[f32; 4]) -> [f32; 2] {
    [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]
}

/// The head a pose outlines: centred on its face joints, sized from their spread (ears are a head's
/// width apart, eyes about 0.4 of it) and from the neck. None without a nose or an eye it is sure of
/// (a head seen from behind is hair, which Sheen is for).
fn pose_head(p: &Pose) -> Option<([f32; 4], f32)> {
    let get = |n: &str| p.joints.iter().find(|j| j.name == n && j.score >= 0.1);
    let face: Vec<&Joint> = ["nose", "left_eye", "right_eye", "left_ear", "right_ear"].iter().filter_map(|n| get(n)).collect();
    if face.len() < 2 || !face.iter().any(|j| j.name == "nose" || j.name.ends_with("eye")) {
        return None;
    }
    let d = |a: &Joint, b: &Joint| (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]);
    let mut size = 0f32;
    if let (Some(a), Some(b)) = (get("left_ear"), get("right_ear")) {
        size = size.max(d(a, b) * 1.15);
    }
    if let (Some(a), Some(b)) = (get("left_eye"), get("right_eye")) {
        size = size.max(d(a, b) * 2.6);
    }
    for e in ["left_ear", "right_ear"] {
        if let (Some(a), Some(n)) = (get(e), get("nose")) {
            size = size.max(d(a, n) * 1.7);
        }
    }
    let c = [face.iter().map(|j| j.at[0]).sum::<f32>() / face.len() as f32, face.iter().map(|j| j.at[1]).sum::<f32>() / face.len() as f32];
    if let Some(n) = get("neck") {
        size = size.max(d(n, &Joint { name: String::new(), at: c, score: 1.0 }) * 0.9);
    }
    if size <= 0.0 {
        return None;
    }
    let score = face.iter().map(|j| j.score).sum::<f32>() / face.len() as f32;
    Some(([c[0] - size / 2.0, c[1] - size * 0.55, size, size * 1.15], score))
}

/// The head at the top of an upper-body box (head and shoulders to the waist): about 0.4 of its
/// width, centred, at its top.
fn body_head(b: &Cue) -> [f32; 4] {
    let hw = b.rect[2] * 0.4;
    [b.rect[0] + (b.rect[2] - hw) / 2.0, b.rect[1], hw, hw * 1.2]
}

/// Face rectangles at least this sure are kept on their own (Vision's scale: clear faces 0.6–0.8).
pub const FACE_SURE: f32 = 0.6;
/// A face rectangle only one pass found is kept on its own from this sure (and lit).
pub const ONCE_SURE: f32 = 0.7;
/// Less sure ones are kept when a pose, a body or the person mask agrees.
pub const FACE_MAYBE: f32 = 0.4;
/// A pose's head joints this sure on average are a head.
pub const POSE_SURE: f32 = 0.35;
/// A head's box must be at least this lit (the rest the black room): a hand's fingertips against
/// the dark read as a face (DSC00960) but are mostly room.
pub const LIT_MIN: f32 = 0.1;
/// Brighter than the black room, in the lifted render (display luminance).
pub const LIT_LUM: f32 = 0.03;
/// A head's box must be at least this much person, when there is a mask.
pub const PERSON_MIN: f32 = 0.2;

/// The share of a box's inner ellipse (fractions) brighter than the room (luminance ≥ [`LIT_LUM`]).
pub fn lit(img: &RgbImage, b: [f32; 4]) -> f32 {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (mut on, mut n) = (0, 0);
    for j in 0..12 {
        for i in 0..12 {
            let (u, v) = ((i as f32 + 0.5) / 12.0, (j as f32 + 0.5) / 12.0);
            if (u - 0.5).powi(2) + (v - 0.5).powi(2) > 0.25 {
                continue;
            }
            let (x, y) = ((b[0] + b[2] * u) * w, (b[1] + b[3] * v) * h);
            if x < 0.0 || y < 0.0 || x >= w || y >= h {
                continue;
            }
            n += 1;
            let p = img.get_pixel(x as u32, y as u32);
            if (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0 >= LIT_LUM {
                on += 1;
            }
        }
    }
    if n == 0 { 0.0 } else { on as f32 / n as f32 }
}

/// How much of a box (fractions) looks like skin or hair at all in the picture: skin hue with some
/// saturation, or dark, unsaturated strands. The gate off a Mac, where there's no person mask.
pub fn plausible(img: &RgbImage, b: [f32; 4]) -> f32 {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (mut on, mut n) = (0, 0);
    for j in 0..12 {
        for i in 0..12 {
            let (x, y) = ((b[0] + b[2] * (i as f32 + 0.5) / 12.0) * w, (b[1] + b[3] * (j as f32 + 0.5) / 12.0) * h);
            if x < 0.0 || y < 0.0 || x >= w || y >= h {
                continue;
            }
            n += 1;
            let c = img.get_pixel(x as u32, y as u32).0.map(|v| v as f32 / 255.0);
            let (skin, s) = crate::develop::grade::skin_weight(c);
            let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            if skin > 0.1 || (lum > 0.02 && lum < 0.85 && s < 0.6) {
                on += 1;
            }
        }
    }
    if n == 0 { 0.0 } else { on as f32 / n as f32 }
}

/// Every head in what was seen (`img` the picture it was seen in, for the plausibility check),
/// kept or not, most sure first.
pub fn fuse(seen: &Seen, img: &RgbImage) -> Vec<Head> {
    let (w, h) = (seen.w.max(1) as f32, seen.h.max(1) as f32);
    // Proposals in px: (box, score, by).
    let mut props: Vec<([f32; 4], f32, By, f32)> = vec![];
    props.extend(seen.faces.iter().map(|f| (f.rect, f.score, By::Face, 1.0)));
    let eyes = |p: &Pose| p.joints.iter().filter(|j| j.name.ends_with("_eye")).map(|j| j.score).fold(0f32, f32::max);
    props.extend(seen.poses.iter().filter_map(|p| pose_head(p).map(|(r, s)| (r, s, By::Pose, eyes(p)))));
    props.extend(seen.bodies.iter().map(|b| (body_head(b), b.score, By::Body, 0.0)));
    // Faces first (their box is the most exact), then poses, then bodies; most sure first in each.
    let rank = |b: By| match b {
        By::Face => 0,
        By::Pose => 1,
        By::Body => 2,
    };
    props.sort_by(|a, b| rank(a.2).cmp(&rank(b.2)).then(b.1.total_cmp(&a.1)));
    // Groups of proposals on one head: (the group's box and kind, best score per kind, how many).
    struct Group {
        rect: [f32; 4],
        by: By,
        face: f32,
        pose: f32,
        body: f32,
        /// How many face rectangles (passes, turns, the cull) agree.
        faces: u32,
        eyes: f32,
    }
    let mut groups: Vec<Group> = vec![];
    for (r, s, by, eye) in props {
        let c = centre(&r);
        let size = r[2].max(r[3]);
        let hit = groups.iter_mut().find(|g| {
            let gc = centre(&g.rect);
            let gs = g.rect[2].max(g.rect[3]);
            (c[0] - gc[0]).hypot(c[1] - gc[1]) < 0.6 * gs.max(size) && size < gs * 3.0 && gs < size * 3.0
        });
        let g = match hit {
            Some(g) => g,
            None => {
                groups.push(Group { rect: r, by, face: 0.0, pose: 0.0, body: 0.0, faces: 0, eyes: 0.0 });
                let Some(g) = groups.last_mut() else { continue };
                g
            }
        };
        g.eyes = g.eyes.max(eye);
        match by {
            By::Face => {
                g.face = g.face.max(s);
                g.faces += 1;
            }
            By::Pose => g.pose = g.pose.max(s),
            By::Body => g.body = g.body.max(s),
        }
    }
    let mut heads: Vec<Head> = groups
        .into_iter()
        .map(|g| {
            let b = [g.rect[0] / w, g.rect[1] / h, g.rect[2] / w, g.rect[3] / h];
            let person = seen.mask.as_ref().map(|m| m.cover(b));
            let in_person = person.map(|p| p >= PERSON_MIN);
            let backed = g.pose >= POSE_SURE || g.body >= 0.5 || person.is_some_and(|p| p >= 0.4);
            let lit = lit(img, b);
            let looks = lit >= LIT_MIN && in_person.unwrap_or_else(|| plausible(img, b) >= 0.3);
            let kept = looks
                && match g.by {
                    // One rectangle alone (no other turn or engine saw it) needs a pose behind it, or
                    // to be a sure, lit face: a hand against the dark (DSC00960) or the back of a
                    // braided head (DSC01028) is seen once.
                    By::Face => {
                        let agreed = g.faces >= 2 || g.pose >= POSE_SURE || (g.face >= ONCE_SURE && lit >= 0.5);
                        agreed && (g.face >= FACE_SURE || (g.face >= FACE_MAYBE && backed))
                    }
                    // A head without a face rectangle: its pose's face joints are sure, inside a person.
                    By::Pose => g.pose >= POSE_SURE && in_person.unwrap_or(g.pose >= 0.6),
                    By::Body => false,
                };
            let score = match g.by {
                By::Face => g.face,
                By::Pose => g.pose,
                By::Body => g.body,
            };
            Head { x: b[0], y: b[1], w: b[2], h: b[3], score, by: g.by, person, lit, eyes: g.eyes, kept }
        })
        .collect();
    heads.sort_by(|a, b| b.kept.cmp(&a.kept).then(b.score.total_cmp(&a.score)));
    heads
}

/// Look for heads in `img` (upright), turned four ways, with Apple Vision where it runs, else the
/// face engine `engine`'s detector. None when neither can look.
pub fn look(img: &RgbImage, engine: Option<&super::Engine>) -> Option<Seen> {
    #[cfg(target_os = "macos")]
    if !matches!(std::env::var("SIFTSHOT_FACES").as_deref(), Ok("onnx") | Ok("off")) && super::vision::available() {
        let mut all: Option<Seen> = None;
        for q in 0..4u8 {
            let s = super::vision::people(&turn(img, q), q == 0).ok()?.unturned(q);
            all = Some(match all {
                Some(a) => a.merge(s),
                None => s,
            });
        }
        return all;
    }
    let engine = engine?;
    let mut all = Seen { w: img.width(), h: img.height(), ..Default::default() };
    for q in 0..4u8 {
        let t = turn(img, q);
        let faces = engine.face_rects(&t).ok()?;
        let s = Seen { w: t.width(), h: t.height(), faces, ..Default::default() }.unturned(q);
        all = all.merge(s);
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box found in a turned picture comes back to where it is in the upright one.
    #[test]
    fn turned_finds_map_back() {
        let (w, h) = (300u32, 200u32);
        let r = [40.0, 30.0, 20.0, 10.0]; // upright px
        for q in 0..4u8 {
            // Where the box is in the turned picture: turn its corners the same way the pixels turn.
            let img =
                RgbImage::from_fn(w, h, |x, y| image::Rgb([if (40..60).contains(&x) && (30..40).contains(&y) { 255 } else { 0 }, 0, 0]));
            let t = turn(&img, q);
            let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
            for (x, y, p) in t.enumerate_pixels() {
                if p[0] == 255 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                }
            }
            let tr = [x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32];
            let s = Seen { w: t.width(), h: t.height(), faces: vec![Cue { rect: tr, score: 1.0 }], ..Default::default() }.unturned(q);
            assert_eq!((s.w, s.h), (w, h));
            let got = s.faces[0].rect;
            assert!(got.iter().zip(r).all(|(a, b)| (a - b).abs() < 1e-3), "q {q}: {got:?}");
        }
    }

    fn joint(name: &str, x: f32, y: f32) -> Joint {
        Joint { name: name.into(), at: [x, y], score: 0.8 }
    }

    /// A face rectangle and a pose on the same head are one head (the face's box); a pose alone
    /// inside a person is a head; a face on an empty wall (no person there) isn't kept; a head seen
    /// from behind (ears and neck only) is never one.
    #[test]
    fn fusion_groups_and_gates() {
        let img = RgbImage::from_pixel(400, 300, image::Rgb([90, 60, 50]));
        let mut mask = GrayImage::new(400, 300);
        for (x, y, p) in mask.enumerate_pixels_mut() {
            // Two people: left and middle. The right of the picture is an empty wall.
            if (x < 120 || (160..260).contains(&x)) && y > 20 {
                p.0 = [255];
            }
        }
        let seen = Seen {
            w: 400,
            h: 300,
            faces: vec![Cue { rect: [40.0, 40.0, 40.0, 50.0], score: 0.7 }, Cue { rect: [320.0, 100.0, 30.0, 30.0], score: 0.65 }],
            poses: vec![
                Pose { joints: vec![joint("nose", 60.0, 70.0), joint("left_eye", 66.0, 62.0), joint("right_eye", 54.0, 62.0)], score: 0.8 },
                Pose {
                    joints: vec![
                        joint("nose", 210.0, 60.0),
                        joint("left_eye", 216.0, 54.0),
                        joint("right_ear", 196.0, 58.0),
                        joint("neck", 210.0, 95.0),
                    ],
                    score: 0.8,
                },
                Pose {
                    joints: vec![joint("left_ear", 100.0, 200.0), joint("right_ear", 80.0, 200.0), joint("neck", 90.0, 230.0)],
                    score: 0.8,
                },
            ],
            mask: Some(PersonMask::from_gray(&mask, 400, 300)),
            ..Default::default()
        };
        let heads = fuse(&seen, &img);
        let kept: Vec<&Head> = heads.iter().filter(|h| h.kept).collect();
        assert_eq!(kept.len(), 2, "{heads:#?}");
        assert!(kept.iter().any(|h| h.by == By::Face && (h.x - 0.1).abs() < 1e-3), "{heads:#?}");
        assert!(kept.iter().any(|h| h.by == By::Pose && (h.x + h.w / 2.0 - 0.52).abs() < 0.03), "{heads:#?}");
        assert!(heads.iter().any(|h| !h.kept && h.x > 0.75), "the wall's face is a candidate, not kept: {heads:#?}");
    }
}
