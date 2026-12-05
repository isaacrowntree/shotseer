//! Face keep-outs found and checked without a person (stream AUTOFACE, ADR 0019 addendum).
//!
//! - [`detect`]: the heads in a photo as its edit develops it (exposure, white balance, mask and
//!   tone applied; Pop, Sheen and Mist not), lifted when it's still dark (a flash-lit dance floor),
//!   looked at four ways by `faces::heads`, cached per photo and edit; with the kept ones as
//!   keep-outs in the upright photo (`Mask::keepouts`, so later turns and crops keep them on faces).
//! - [`check`]: the frame rendered with and without Pop and Sheen at [`CHECK_PX`], Mist and Halation
//!   off in both (optical filters over the whole frame by design, which keep-outs don't govern: with
//!   Mist on, Pop's change round a kept-out face diffused into it), and how much the tones moved on
//!   the main faces found (kept out or not); over [`CHANGED_MAX`], or a person with no face found and
//!   no keep-out, or a main subject mostly outside the lift, means a face may be missed or a keep-out
//!   or the mask is off. The back of a head (hair, which Sheen is for), a person cut off by the
//!   frame's top edge and the crowd in the falloff are said, not failed (stream AUTOFIX);
//! - [`fix`]: what the check names as a head gets a keep-out (or its keep-out grown), then the check
//!   again: the agent loop needs no keep-outs placed by hand.

use super::grade::Ellipse;
use super::keepout;
use super::{Edit, export::Size};
use crate::faces::heads::{self, By, Head, Seen};
use image::RgbImage;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The long edge heads are looked for at.
pub const DETECT_PX: u32 = 1536;
/// The long edge the check renders at.
pub const CHECK_PX: u32 = 1024;

/// The heads found in a photo's developed render.
#[derive(Debug, Clone)]
pub struct Detected {
    /// Every head, kept or not, as fractions of the cropped output (the edit's geometry).
    pub heads: Vec<Head>,
    /// What the engines saw, in the detection render's px (the person mask among it).
    pub seen: Seen,
    /// The kept heads as keep-outs in the upright photo (`Mask::keepouts`).
    pub keepouts: Vec<Ellipse>,
}

/// The edit as heads are looked for in it: everything but Pop, Sheen and Mist (which only move
/// texture), so the faces are as bright as the edit makes them.
fn plain(e: &Edit) -> Edit {
    let mut d = Edit { pop: 0.0, sheen: 0.0, mist: 0.0, ..e.clone() };
    if let Some(m) = d.mask.as_mut() {
        m.faces.clear();
        m.keepouts.clear();
    }
    d.sanitize()
}

/// A dark render brightened for looking (not for showing): the 98th percentile of luminance to
/// 0.8, at most 8× in linear light; a bright one is left as it is.
pub fn lift(img: &RgbImage) -> RgbImage {
    let mut lums: Vec<u8> = img.pixels().map(|p| ((p[0] as u32 * 54 + p[1] as u32 * 183 + p[2] as u32 * 19) >> 8) as u8).collect();
    if lums.is_empty() {
        return img.clone();
    }
    let k = (lums.len() * 98 / 100).min(lums.len() - 1);
    let p98 = *lums.select_nth_unstable(k).1;
    let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let enc = |v: f32| if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    let gain = (lin(0.8) / lin((p98 as f32 / 255.0).max(0.01))).clamp(1.0, 8.0);
    if gain < 1.05 {
        return img.clone();
    }
    let table: Vec<u8> = (0..256).map(|v| (enc((lin(v as f32 / 255.0) * gain).min(1.0)) * 255.0).round() as u8).collect();
    let mut out = img.clone();
    for p in out.pixels_mut() {
        p.0 = p.0.map(|v| table[v as usize]);
    }
    out
}

fn cache_dir() -> PathBuf {
    std::env::var_os("SHOTSEER_HEADS_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("shotseer").join("heads"))
        .join(format!("v1-{}", heads::RULES))
}

/// What a photo's look for heads depends on: the file (size, time), the edit as rendered, the size,
/// the engine.
fn cache_key(file: &Path, d: &Edit, engine: &str) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let raw = crate::rawdev::develops(file);
    let key = format!("{}|{}|{t}|{}|{DETECT_PX}|{engine}|{raw}", file.display(), m.len(), serde_json::to_string(d).ok()?);
    Some(blake3::hash(key.as_bytes()).to_hex().to_string())
}

fn engine_id(engine: Option<&crate::faces::Engine>) -> String {
    #[cfg(target_os = "macos")]
    if !matches!(std::env::var("SHOTSEER_FACES").as_deref(), Ok("onnx") | Ok("off")) {
        return "vision-people".into();
    }
    engine.map(|e| e.id()).unwrap_or_else(|| "none".into())
}

/// The heads in `file` as `edit` develops it (see the module). `extra` are faces already found in
/// the upright photo (the cull's, from the camera's picture: `faces::Face`), looked at with the rest.
/// None when it can't be rendered or no engine can look.
pub fn detect(file: &Path, edit: &Edit, extra: &[crate::faces::Face], engine: Option<&crate::faces::Engine>) -> Option<Detected> {
    let d = plain(edit);
    let img = super::render_sized(file, &d, &Size::LongEdge { px: DETECT_PX })?;
    let looked = lift(&img);
    let key = cache_key(file, &d, &engine_id(engine));
    let path = key.as_ref().map(|k| cache_dir().join(format!("{k}.json")));
    let cached: Option<Seen> = path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok());
    let mut seen = match cached {
        Some(s) if (s.w, s.h) == looked.dimensions() => s,
        _ => {
            let s = heads::look(&looked, engine)?;
            if let Some(p) = &path {
                let _ = std::fs::create_dir_all(p.parent().unwrap_or(Path::new(".")));
                if let Ok(b) = serde_json::to_vec(&s) {
                    let _ = std::fs::write(p, b);
                }
            }
            s
        }
    };
    // The cull's faces, in this render's px.
    let (w, h) = (looked.width() as f32, looked.height() as f32);
    let q = edit.quarter % 4;
    let upright = super::subjects::aspect_of(file).unwrap_or(if q % 2 == 1 { h / w } else { w / h });
    let aspect = if q % 2 == 1 { 1.0 / upright.max(1e-3) } else { upright };
    let turned: Vec<crate::faces::Face> = extra.iter().map(|f| super::suggest::turn_face(f, q)).collect();
    for b in super::suggest::faces_in_output(&turned, &edit.geometry_of(), aspect) {
        seen.faces.push(heads::Cue { rect: [b.x * w, b.y * h, b.w * w, b.h * h], score: b.score.max(heads::FACE_SURE) });
    }
    let heads = heads::fuse(&seen, &looked);
    let keepouts = keepouts_of(file, edit, &heads, looked.width(), looked.height());
    Some(Detected { heads, seen, keepouts })
}

/// The kept heads (fractions of a `w`×`h` render of the edit's cropped output) as keep-outs in the
/// upright photo.
pub fn keepouts_of(file: &Path, edit: &Edit, heads: &[Head], w: u32, h: u32) -> Vec<Ellipse> {
    let boxes: Vec<(f32, f32, f32, f32, f32)> = heads.iter().filter(|h| h.kept).map(|h| (h.x, h.y, h.w, h.h, 0.0)).collect();
    let out = keepout::around(&boxes, w, h);
    let aspect = super::subjects::aspect_of(file).unwrap_or(w as f32 / h.max(1) as f32);
    let g = edit.geometry_of();
    out.iter().map(|e| keepout::to_source(e, edit.quarter, &g, aspect)).collect()
}

/// One place the check measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Region {
    /// Centre, as fractions of the cropped output.
    pub x: f32,
    pub y: f32,
    /// A head's box size (fractions of the output's width and height); 0 for a person or area.
    #[serde(default)]
    pub w: f32,
    #[serde(default)]
    pub h: f32,
    /// How much its tones moved with Pop and Sheen, percent (mean |Δ luminance| / luminance).
    pub changed: f32,
    /// What it is: "face" or "pose" (a head found, kept out or not, measured), "person" (a person
    /// with no face found and no keep-out at all; "skin" off a Mac: a skin-hued area in the upper
    /// frame with none), or "outside the lift" (a person mostly in the mask's falloff: `changed` is
    /// then the share of them outside, percent, and the centre theirs).
    pub what: String,
    /// Inside a keep-out of the edit.
    pub kept_out: bool,
    /// Why it doesn't count against the frame, when it doesn't: "the back of a head" (hair, which
    /// Sheen is for), "cut off by the frame's top edge", "in the falloff" (crowd, not lifted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored: Option<String>,
}

/// The automatic check of a frame's keep-outs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Check {
    /// Faces and skin stay as shot: nothing over [`CHANGED_MAX`], and every person has a face found
    /// or a keep-out.
    pub ok: bool,
    /// Why not, in a sentence with the place ("skin changed 6.1% inside a person at (0.62, 0.31): a
    /// face may be missed").
    pub why: Option<String>,
    /// The most any measured place changed, percent.
    pub worst: f32,
    /// The places measured, worst first (at most 12).
    pub regions: Vec<Region>,
    /// Keep-outs (output fractions, centres) with no head found near them: on empty background or a
    /// shoulder, perhaps stale. Said, not failed.
    pub empty_keepouts: Vec<[f32; 2]>,
    /// The lift check of a `people` lift (`liftcheck`, ADR 0028): hard edges, holes and split skin
    /// the lift draws that the photo doesn't have. Not ok fails the check too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift: Option<super::liftcheck::LiftCheck>,
}

impl Check {
    /// This check with the lift check of `edit` on `file` folded in (a `people` lift only; the
    /// keep-out check's reason comes first).
    pub fn with_lift(mut self, file: &Path, edit: &Edit) -> Check {
        if let Some(l) = super::liftcheck::check(file, edit) {
            if !l.ok {
                self.ok = false;
                if self.why.is_none() {
                    self.why = l.why.clone();
                }
            }
            self.lift = Some(l);
        }
        self
    }
}

/// More change than this (percent, mean |Δ luminance| / luminance) from Pop and Sheen on a main
/// face fails the check. Measured with Mist and Halation off in both renders (they are optical
/// filters over the whole frame that keep-outs don't govern: with Mist on, Pop's change to the hair
/// round a face diffused into the kept-out face, DSC01140 1.77% with its keep-out, 0.00% without
/// Mist). Calibrated on the owner's 69 club picks (stream AUTOFIX, docs/research/autofix.md): a
/// face wholly inside its keep-out moves at most 0.18%; heads a keep-out only partly covers 0.69–1.63%;
/// with every keep-out taken away the worst face moves over 0.5% on 65 of 69 (the rest skin-hued
/// faces Pop barely touches, or no head found).
pub const CHANGED_MAX: f32 = 0.5;
/// Heads found this sure (kept or not) are measured.
const MEASURE_MIN: f32 = 0.3;
/// A measured head is a main one: at least this share of the largest head's size (background faces
/// the owner leaves to Pop are smaller).
const MAIN_SHARE: f32 = 0.7;
/// A person (segmentation area) this big a share of the frame needs a face found or a keep-out.
const PERSON_SHARE: f32 = 0.08;
/// A person with more than this share (percent) of their outline in the mask's falloff (lift
/// weight under a half) is "outside the lift". Calibrated on the owner's 69 picks.
pub const LIFT_OUT_MAX: f32 = 50.0;
/// Off a Mac: a skin-hued area this big in the upper part of the frame needs one.
const SKIN_SHARE: f32 = 0.01;
/// A head found by its pose alone whose eyes Vision is less sure of than this, with no skin, is the
/// back of a head (DSC01129: 0.39; the real faces found by pose alone on the 69 picks: 0.46–0.85).
pub const BACK_EYES: f32 = 0.42;
/// Skin (the Skin luminance band's weight, mean over lit pixels) under this: hair, not a face.
pub const BACK_SKIN: f32 = 0.1;

fn luma(p: &image::Rgb<u8>) -> f32 {
    (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0
}

/// The pixels a face's change is measured on: not the dark room or dark hair (Sheen's, by design),
/// not saturated light.
fn measurable(p: &image::Rgb<u8>) -> bool {
    let c = p.0.map(|v| v as f32 / 255.0);
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    luma(p) >= 0.08 && (mx - mn) / mx.max(1e-6) < 0.85
}

/// Mean relative change of luminance between `a` and `b` over the measurable pixels of the ellipse
/// inside a box (fractions) for which `take` holds, and how many there were.
fn changed_in(a: &RgbImage, b: &RgbImage, bx: [f32; 4], take: impl Fn(u32, u32, &image::Rgb<u8>) -> bool) -> (f32, u32) {
    let (w, h) = (a.width() as f32, a.height() as f32);
    let (x0, y0) = ((bx[0] * w).max(0.0) as u32, (bx[1] * h).max(0.0) as u32);
    let (x1, y1) = (((bx[0] + bx[2]) * w).min(w).max(0.0) as u32, ((bx[1] + bx[3]) * h).min(h).max(0.0) as u32);
    let (cx, cy, rx, ry) = ((bx[0] + bx[2] / 2.0) * w, (bx[1] + bx[3] / 2.0) * h, bx[2] * w / 2.0, bx[3] * h / 2.0);
    let (mut sum, mut n) = (0f32, 0u32);
    for y in y0..y1 {
        for x in x0..x1 {
            let (dx, dy) = ((x as f32 + 0.5 - cx) / rx.max(1.0), (y as f32 + 0.5 - cy) / ry.max(1.0));
            if dx * dx + dy * dy > 1.0 {
                continue;
            }
            let p = b.get_pixel(x, y);
            if !measurable(p) || !take(x, y, p) {
                continue;
            }
            let lb = luma(p);
            sum += (luma(a.get_pixel(x, y)) - lb).abs() / lb;
            n += 1;
        }
    }
    (if n > 0 { 100.0 * sum / n as f32 } else { 0.0 }, n)
}

/// Mean skin weight over the lit pixels of a box (fractions) of `img`.
fn skin_in(img: &RgbImage, bx: [f32; 4]) -> f32 {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (mut s, mut n) = (0f32, 0u32);
    for y in (bx[1] * h).max(0.0) as u32..((bx[1] + bx[3]) * h).min(h).max(0.0) as u32 {
        for x in (bx[0] * w).max(0.0) as u32..((bx[0] + bx[2]) * w).min(w).max(0.0) as u32 {
            let p = img.get_pixel(x, y);
            if luma(p) < 0.08 {
                continue;
            }
            s += super::grade::skin_weight(p.0.map(|v| v as f32 / 255.0)).0;
            n += 1;
        }
    }
    if n == 0 { 0.0 } else { s / n as f32 }
}

/// Check `edit`'s keep-outs on `file` (see the module): `found` from [`detect`] (on the same
/// geometry). None when the frame can't be rendered.
pub fn check(file: &Path, edit: &Edit, found: &Detected) -> Option<Check> {
    let e = edit.sanitize();
    if e.pop == 0.0 && e.sheen == 0.0 && e.mask.is_none() {
        return Some(Check { ok: true, why: None, worst: 0.0, regions: vec![], empty_keepouts: vec![], lift: None });
    }
    // Pop and Sheen alone: Mist and Halation off in both (they are optical, over the whole frame;
    // keep-outs don't govern them, and the owner approved Mist's softening everywhere).
    let optical_off = Edit { mist: 0.0, halation: 0.0, ..e.clone() };
    let without = Edit { pop: 0.0, sheen: 0.0, ..optical_off.clone() };
    let size = Size::LongEdge { px: CHECK_PX };
    let b = super::render_sized(file, &without, &size)?;
    let a = if e.pop == 0.0 && e.sheen == 0.0 { b.clone() } else { super::render_sized(file, &optical_off, &size)? };
    let (aw, ah) = (a.width() as f32, a.height() as f32);
    let aspect = super::subjects::aspect_of(file).unwrap_or(aw / ah.max(1.0));
    let kept = keepout::in_output(&e, aspect);
    let keep_mask = super::grade::Mask { ellipses: vec![], ev: 0.0, faces: kept.clone(), keepouts: vec![], ..Default::default() };
    let in_keepout = |x: f32, y: f32| keep_mask.face_weight(x * aw, y * ah, aw, ah) < 0.5;
    let mask = found.seen.mask.as_ref();
    let person = |x: u32, y: u32| mask.is_none_or(|m| m.at((x as f32 + 0.5) / aw, (y as f32 + 0.5) / ah) > 0.5);
    // The lift as rendered (the people it follows, if any): what is in the falloff is crowd.
    let lifted = super::matte::resolve(file, &keepout::resolve(&e, aspect), aspect);
    let lm = lifted.mask.as_ref().and_then(|m| m.sanitize_keep(true));
    let in_falloff = |x: f32, y: f32| lm.as_ref().is_some_and(|m| m.weight(x * aw, y * ah, aw, ah) >= 0.9);
    let mut regions = vec![];
    // The main heads found (faces and poses: a body's top is too rough to measure).
    let heads: Vec<&Head> = found.heads.iter().filter(|h| h.score >= MEASURE_MIN && h.by != By::Body).collect();
    let size_of = |h: &Head| (h.w * aw).max(h.h * ah);
    let largest = heads.iter().filter(|h| h.kept || h.score >= 0.5).map(|h| size_of(h)).fold(0.0, f32::max);
    for hd in heads.iter().filter(|h| size_of(h) >= largest * MAIN_SHARE) {
        // The face itself: the inner 70% of the head's box.
        let bx = [hd.x + hd.w * 0.15, hd.y + hd.h * 0.15, hd.w * 0.7, hd.h * 0.7];
        let (changed, n) = changed_in(&a, &b, bx, |x, y, _| person(x, y));
        if n < 12 {
            continue;
        }
        let (cx, cy) = (hd.x + hd.w / 2.0, hd.y + hd.h / 2.0);
        let what = if hd.by == By::Face { "face" } else { "pose" };
        let ignored = if hd.by == By::Pose && hd.eyes < BACK_EYES && skin_in(&b, bx) < BACK_SKIN {
            Some("the back of a head (hair, which Sheen is for)".to_string())
        } else if in_falloff(cx, cy) {
            Some("in the falloff (not lifted)".to_string())
        } else {
            None
        };
        regions.push(Region { x: cx, y: cy, w: hd.w, h: hd.h, changed, what: what.into(), kept_out: in_keepout(cx, cy), ignored });
    }
    // People with neither a face found nor a keep-out: Vision's segmentation of people on a Mac;
    // elsewhere, skin-hued areas in the upper part of the frame (where heads are) stand in for them.
    let skin_mask;
    let (people_mask, what) = match mask {
        Some(m) => (m, "person"),
        None => {
            let g = image::GrayImage::from_fn(b.width(), b.height(), |x, y| {
                let p = b.get_pixel(x, y);
                let skin = super::grade::skin_weight(p.0.map(|v| v as f32 / 255.0)).0;
                image::Luma([if skin > 0.3 && luma(p) >= 0.08 && (y as f32) < ah * 0.6 { 255 } else { 0 }])
            });
            skin_mask = heads::PersonMask::from_gray(&g, b.width(), b.height());
            (&skin_mask, "skin")
        }
    };
    let (label, people) = people_mask.people(0.002);
    let m = people_mask;
    let at = |x: f32, y: f32| {
        let i = ((x * m.w as f32) as i64).clamp(0, m.w as i64 - 1) as usize;
        let j = ((y * m.h as f32) as i64).clamp(0, m.h as i64 - 1) as usize;
        label[j * m.w as usize + i]
    };
    // A point's person, looking a little round it (a face sits at a person's edge).
    let reach = if mask.is_some() { 0.02 } else { 0.06 };
    let near = |x: f32, y: f32, l: u16| -> bool {
        (0..=4).any(|k| {
            let r = reach * k as f32 / 4.0;
            [(0.0, 0.0), (r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r)].iter().any(|(dx, dy)| at(x + dx, y + dy) == l)
        })
    };
    let min_share = if mask.is_some() { PERSON_SHARE } else { SKIN_SHARE };
    // Face points a pose has (nose, eyes), in output fractions.
    let (sw, sh) = (found.seen.w.max(1) as f32, found.seen.h.max(1) as f32);
    let face_points: Vec<[f32; 2]> = found
        .seen
        .poses
        .iter()
        .flat_map(|p| p.joints.iter().filter(|j| (j.name == "nose" || j.name.ends_with("_eye")) && j.score >= BACK_EYES))
        .map(|j| [j.at[0] / sw, j.at[1] / sh])
        .collect();
    let mut faceless: Vec<(f32, f32, Option<String>)> = vec![];
    for (k, (bx, share)) in people.iter().enumerate() {
        let l = k as u16 + 1;
        if *share < min_share {
            continue;
        }
        let has =
            found.heads.iter().filter(|h| h.score >= MEASURE_MIN && h.by != By::Body).any(|h| near(h.x + h.w / 2.0, h.y + h.h / 2.0, l))
                || kept.iter().any(|k| near(k.cx, k.cy, l));
        if has {
            continue;
        }
        let (x, y) = (bx[0] + bx[2] / 2.0, bx[1] + bx[3] * if mask.is_some() { 0.12 } else { 0.5 });
        // Their head: the top quarter of them.
        let head = [bx[0], bx[1], bx[2], bx[3] * 0.25];
        let ignored = if mask.is_some() && bx[1] <= 0.01 {
            Some("cut off by the frame's top edge".to_string())
        } else if mask.is_some()
            && skin_in(&b, head) < BACK_SKIN
            && !face_points
                .iter()
                .any(|p| (head[0]..head[0] + head[2]).contains(&p[0]) && (head[1]..head[1] + head[3] * 1.5).contains(&p[1]))
        {
            Some("the back of a head (no skin, no face points)".to_string())
        } else if in_falloff(x, y) {
            Some("in the falloff (not lifted)".to_string())
        } else {
            None
        };
        faceless.push((x, y, ignored));
    }
    // People outside the lift (Vision's segmentation): a body, back, hair or hips in the mask's
    // falloff (DSC00975: the ellipse lit her head and shoulder only). In either mask mode; only the
    // people the lift follows when it follows some (`Mask::people`).
    let mut outside: Vec<(f32, f32, f32)> = vec![];
    if let (Some(m), Some(lm)) = (mask, lm.as_ref())
        && e.mask.as_ref().is_some_and(|em| em.people.is_empty())
    {
        // Each main subject (a kept face, or a keep-out): the person around them, from the head
        // down about four head heights (head, hair, back, arms; not the legs at the frame's foot,
        // nor the crowd behind, which the falloff is for).
        let mut subjects: Vec<[f32; 4]> = found
            .heads
            .iter()
            .filter(|h| h.kept && h.by != By::Body && size_of(h) >= largest * MAIN_SHARE)
            .map(|h| [h.x, h.y, h.w, h.h])
            .collect();
        for k in &kept {
            let (rw, rh) = (k.rx * aw.max(ah) / aw * 2.0 * 0.75 / 1.25, k.ry * aw.max(ah) / ah * 2.0 * 0.75 / 1.25);
            if !subjects.iter().any(|s| (s[0] + s[2] / 2.0 - k.cx).abs() < s[2] && (s[1] + s[3] / 2.0 - k.cy).abs() < s[3]) {
                subjects.push([k.cx - rw / 2.0, k.cy - rh / 2.0, rw, rh]);
            }
        }
        for hb in subjects {
            let around = [hb[0] - hb[2] * 2.0, hb[1] - hb[3] * 0.5, hb[2] * 5.0, hb[3] * 4.5];
            let (mut n, mut out, mut sx, mut sy) = (0u32, 0u32, 0f32, 0f32);
            for j in 0..m.h {
                for i in 0..m.w {
                    let (u, v) = ((i as f32 + 0.5) / m.w as f32, (j as f32 + 0.5) / m.h as f32);
                    if u < around[0] || v < around[1] || u > around[0] + around[2] || v > around[1] + around[3] {
                        continue;
                    }
                    if m.data[(j * m.w + i) as usize] <= 127 {
                        continue;
                    }
                    n += 1;
                    if lm.weight(u * aw, v * ah, aw, ah) >= 0.5 {
                        out += 1;
                        sx += u;
                        sy += v;
                    }
                }
            }
            let pct = 100.0 * out as f32 / n.max(1) as f32;
            if out > 0 && pct > LIFT_OUT_MAX {
                outside.push((sx / out as f32, sy / out as f32, pct));
            }
        }
    }
    regions.sort_by(|p, q| q.changed.total_cmp(&p.changed));
    let counted = |r: &&Region| r.ignored.is_none();
    let worst = regions.iter().filter(counted).map(|r| r.changed).fold(0.0, f32::max);
    let why = match regions.iter().filter(counted).find(|r| r.changed > CHANGED_MAX) {
        Some(r) => {
            let place = match r.what.as_str() {
                "skin" => "skin changed",
                "face" => "a face changed",
                _ => "a head changed",
            };
            let hint = if r.kept_out { "a keep-out may be too small" } else { "a face may be missed" };
            Some(format!(
                "{place} {:.1}% {} at ({:.2}, {:.2}): {hint}",
                r.changed,
                if mask.is_some() { "inside a person" } else { "on likely skin" },
                r.x,
                r.y
            ))
        }
        None => faceless
            .iter()
            .find(|f| f.2.is_none())
            .map(|(x, y, _)| {
                let who = if what == "person" { "a person" } else { "skin" };
                format!("{who} at ({x:.2}, {y:.2}) has no face found and no keep-out: a face may be missed")
            })
            .or_else(|| {
                outside
                    .first()
                    .map(|(x, y, pct)| format!("a person is outside the lift: {pct:.0}% of them, around ({x:.2}, {y:.2}), in the falloff"))
            }),
    };
    for (x, y, pct) in &outside {
        regions.push(Region {
            x: *x,
            y: *y,
            w: 0.0,
            h: 0.0,
            changed: *pct,
            what: "outside the lift".into(),
            kept_out: false,
            ignored: None,
        });
    }
    for (x, y, ignored) in faceless {
        regions.push(Region { x, y, w: 0.0, h: 0.0, changed: 0.0, what: what.into(), kept_out: false, ignored });
    }
    regions.truncate(12);
    // Keep-outs with no head near them.
    let near_head = |k: &Ellipse| {
        found.heads.iter().filter(|h| h.score >= MEASURE_MIN).any(|h| {
            let (hx, hy) = (h.x + h.w / 2.0, h.y + h.h / 2.0);
            let l = aw.max(ah);
            ((hx - k.cx) * aw / l).hypot((hy - k.cy) * ah / l) < k.rx.max(k.ry) * 1.2
        })
    };
    let empty_keepouts =
        kept.iter().filter(|k| (0.0..1.0).contains(&k.cx) && (0.0..1.0).contains(&k.cy) && !near_head(k)).map(|k| [k.cx, k.cy]).collect();
    Some(Check { ok: why.is_none(), why, worst, regions, empty_keepouts, lift: None })
}

// ---------- the fix: keep-outs added where the check names a head ----------

/// A keep-out the fix added or grew.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Fixed {
    /// Centre in the cropped output (fractions).
    pub at: [f32; 2],
    /// Radii in the cropped output (shares of its long edge).
    pub size: [f32; 2],
    /// Why, in a few words ("a face changed 2.1% with no keep-out: kept out", "grown ×1.3: still 1.2%").
    pub why: String,
}

/// What [`fix`] did.
#[derive(Debug, Clone)]
pub struct Fix {
    /// The edit with the keep-outs added (in the upright photo, `Mask::keepouts`).
    pub edit: Edit,
    pub fixed: Vec<Fixed>,
    /// The check after the fix.
    pub check: Option<Check>,
}

/// Grow a still-failing keep-out by this much a step…
pub const GROW_STEP: f32 = 1.3;
/// …up to this many times its first size.
pub const GROW_MAX: f32 = 2.2;
/// At most this many rounds of check and fix.
const ROUNDS: usize = 5;

/// The failing head regions of a check: counted, over [`CHANGED_MAX`], with a box (heads only).
fn failing(c: &Check) -> Vec<Region> {
    c.regions
        .iter()
        .filter(|r| r.ignored.is_none() && r.changed > CHANGED_MAX && r.w > 0.0 && (r.what == "face" || r.what == "pose"))
        .cloned()
        .collect()
}

/// Check `edit` and fix what the check finds (stream AUTOFIX): a head that changed over
/// [`CHANGED_MAX`] with no keep-out gets one round its box (`keepout::around`, in the upright
/// photo); one that has a keep-out and still changed gets it grown ×[`GROW_STEP`], up to
/// [`GROW_MAX`] of its first size; then the check again, at most [`ROUNDS`] times. Never a
/// keep-out where the check names no head (a person with no face found stays for a human).
pub fn fix(file: &Path, edit: &Edit, found: &Detected) -> Fix {
    let mut e = edit.clone();
    let mut fixed: Vec<Fixed> = vec![];
    let mut first: Vec<(usize, f32)> = vec![]; // keepout index, its first radius
    let aspect = super::subjects::aspect_of(file).unwrap_or(1.5);
    let mut c = check(file, &e, found);
    for _ in 0..ROUNDS {
        let Some(chk) = c.as_ref() else { break };
        let bad = failing(chk);
        if bad.is_empty() || e.mask.is_none() {
            break;
        }
        let (ow, oh) = (found.seen.w.max(1), found.seen.h.max(1));
        let g = e.geometry_of();
        let mut changed = false;
        for r in &bad {
            let Some(m) = e.mask.as_mut() else { break };
            // The keep-out on this head: the one whose ellipse holds its centre (nearest by its own
            // size; DSC01140: not the woman's beside the man's), else one centred in the head's box.
            let outs: Vec<Ellipse> = m.keepouts.iter().map(|k| keepout::to_output(k, e.quarter, &g, aspect)).collect();
            let (ow_f, oh_f) = (ow as f32, oh as f32);
            let l = ow_f.max(oh_f);
            let reach = |k: &Ellipse| ((r.x - k.cx) * ow_f / (k.rx * l).max(1e-6)).hypot((r.y - k.cy) * oh_f / (k.ry * l).max(1e-6));
            let on = outs
                .iter()
                .enumerate()
                .filter(|(_, k)| reach(k) <= 1.0)
                .min_by(|a, b| reach(a.1).total_cmp(&reach(b.1)))
                .map(|(i, _)| i)
                .or_else(|| outs.iter().position(|k| (k.cx - r.x).abs() <= r.w * 0.6 && (k.cy - r.y).abs() <= r.h * 0.6));
            match on {
                Some(i) => {
                    let base = first.iter().find(|f| f.0 == i).map(|f| f.1).unwrap_or_else(|| m.keepouts[i].rx.max(m.keepouts[i].ry));
                    if !first.iter().any(|f| f.0 == i) {
                        first.push((i, base));
                    }
                    let k = &mut m.keepouts[i];
                    if k.rx.max(k.ry) * GROW_STEP > base * GROW_MAX + 1e-6 {
                        continue;
                    }
                    k.rx *= GROW_STEP;
                    k.ry *= GROW_STEP;
                    let o = keepout::to_output(k, e.quarter, &g, aspect);
                    fixed.push(Fixed {
                        at: [o.cx, o.cy],
                        size: [o.rx, o.ry],
                        why: format!("{} still changed {:.1}% with its keep-out: grown ×{GROW_STEP}", r.what, r.changed),
                    });
                    changed = true;
                }
                None if m.keepouts.len() < super::grade::MAX_ELLIPSES => {
                    let bx = (r.x - r.w / 2.0, r.y - r.h / 2.0, r.w, r.h, 0.0);
                    let Some(out) = keepout::around(&[bx], ow, oh).pop() else { continue };
                    let src = keepout::to_source(&out, e.quarter, &g, aspect);
                    m.keepouts.push(src);
                    first.push((m.keepouts.len() - 1, src.rx.max(src.ry)));
                    fixed.push(Fixed {
                        at: [out.cx, out.cy],
                        size: [out.rx, out.ry],
                        why: format!(
                            "a {} changed {:.1}% with no keep-out: kept out",
                            if r.what == "face" { "face" } else { "head" },
                            r.changed
                        ),
                    });
                    changed = true;
                }
                None => {}
            }
        }
        if !changed {
            break;
        }
        c = check(file, &e, found);
    }
    Fix { edit: e, fixed, check: c }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dark frame is lifted for looking; a bright one isn't.
    #[test]
    fn lift_brightens_only_dark_frames() {
        let dark = RgbImage::from_fn(100, 100, |x, _| image::Rgb([(x / 4) as u8, (x / 5) as u8, (x / 3) as u8]));
        let l = lift(&dark);
        assert!(l.get_pixel(99, 0)[0] > dark.get_pixel(99, 0)[0] * 2, "{:?}", l.get_pixel(99, 0));
        let bright = RgbImage::from_fn(100, 100, |x, _| image::Rgb([(x * 2 + 50) as u8; 3]));
        assert_eq!(lift(&bright), bright);
    }

    /// A purple-lit club frame in a throwaway library: a face at (0.5, 0.35) (no skin hue under the
    /// purple light, so Pop reaches it), the back of a dark-haired head at (0.2, 0.35), both
    /// textured, in a black room.
    fn club_frame() -> (tempfile::TempDir, std::path::PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        let day = lib.join("2026/2026-11-30");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let img = RgbImage::from_fn(600, 400, |x, y| {
            let n = ((x * 7 + y * 13) % 11) as i32 * 6 - 30;
            let v = |b: i32| (b + n).clamp(0, 255) as u8;
            let d = |cx: f32, cy: f32, r: f32| (x as f32 - cx).hypot(y as f32 - cy) < r;
            if d(300.0, 140.0, 45.0) {
                image::Rgb([v(170), v(120), v(190)])
            } else if d(120.0, 140.0, 40.0) {
                image::Rgb([v(70), v(55), v(85)])
            } else if (230..370).contains(&x) && y > 180 || (85..155).contains(&x) && y > 175 {
                image::Rgb([v(90), v(80), v(110)])
            } else {
                image::Rgb([6, 5, 8])
            }
        });
        let jpg = day.join("DSC09999.JPG");
        std::fs::write(&jpg, crate::preview::encode_jpeg(&img, 95).unwrap()).unwrap();
        (t, jpg)
    }

    fn head(cx: f32, cy: f32, r: f32, by: By, eyes: f32) -> Head {
        let (w, h) = (r * 2.0 / 600.0, r * 2.0 / 400.0);
        Head { x: cx / 600.0 - w / 2.0, y: cy / 400.0 - h / 2.0, w, h, score: 0.8, by, person: None, lit: 1.0, eyes, kept: true }
    }

    /// The fix (stream AUTOFIX): a face Pop changes with no keep-out gets one and the check then
    /// passes; a keep-out too small for its face is grown; the back of a head (a pose with weak eyes,
    /// no skin) is said, not failed, and gets no keep-out; Mist doesn't count (it isn't a keep-out's).
    #[test]
    fn the_fix_keeps_faces_out_and_leaves_the_back_of_a_head() {
        let (_t, jpg) = club_frame();
        let found = Detected {
            heads: vec![head(300.0, 140.0, 50.0, By::Face, 1.0), head(120.0, 140.0, 44.0, By::Pose, 0.3)],
            seen: Seen { w: 600, h: 400, ..Default::default() },
            keepouts: vec![],
        };
        let look = super::super::suggest::Look {
            pop: 60.0,
            sheen: 50.0,
            mist: 40.0,
            halation: 50.0,
            mask: Some(super::super::grade::Mask {
                ellipses: vec![Ellipse { cx: 0.5, cy: 0.5, rx: 0.8, ry: 0.8, feather: 0.4, angle: 0.0 }],
                ev: 1.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        let edit = look.onto(&Edit::default());
        let c = check(&jpg, &edit, &found).unwrap();
        assert!(!c.ok && c.why.as_deref().is_some_and(|w| w.contains("a face changed")), "{c:#?}");
        let back = c.regions.iter().find(|r| r.what == "pose").unwrap();
        assert!(back.ignored.as_deref().is_some_and(|i| i.contains("back of a head")), "{back:?}");
        let f = fix(&jpg, &edit, &found);
        assert!(f.check.as_ref().is_some_and(|c| c.ok), "{:#?} {:#?}", f.fixed, f.check);
        assert_eq!(f.fixed.len(), 1, "{:#?}", f.fixed);
        assert!(
            (f.fixed[0].at[0] - 0.5).abs() < 0.02 && (f.fixed[0].at[1] - 0.35).abs() < 0.02 && f.fixed[0].why.contains("kept out"),
            "{:#?}",
            f.fixed
        );
        // A keep-out a third of the face's size is grown until the face stays as shot, or the cap.
        let mut small = edit.clone();
        let tiny = Ellipse { cx: 0.5, cy: 0.35, rx: 0.03, ry: 0.03, feather: 0.25, angle: 0.0 };
        small.mask.as_mut().unwrap().keepouts = vec![keepout::to_source(&tiny, 0, &small.geometry_of(), 1.5)];
        let g = fix(&jpg, &small, &found);
        assert!(g.fixed.iter().any(|x| x.why.contains("grown")), "{:#?}", g.fixed);
        let r0 = small.mask.as_ref().unwrap().keepouts[0].rx;
        let r1 = g.edit.mask.as_ref().unwrap().keepouts[0].rx;
        assert!(r1 > r0 * 1.2 && r1 <= r0 * GROW_MAX + 1e-4, "{r0} → {r1}");
    }
}
