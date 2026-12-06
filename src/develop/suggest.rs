//! Suggested edits (ADR 0019 addendum, stream AIEDIT): an agent (or `suggest-edit --auto`) proposes
//! the colour and subject half of a photo's edit ([`Look`]) with a short reason; the owner applies or
//! dismisses it. Kept in `.shotseer/suggestions.json` (a registered store, ADR 0020) by the shot's key,
//! with the geometry it was made for: a crop or straighten changed since makes it stale (said, never
//! applied silently misplaced). Applying merges the look into the photo's edit as one saved change,
//! keeping the owner's crop, straighten, spots and lens choice.

use super::grade::{Ellipse, Mask};
use super::subjects::{Subject, key_of};
use super::{Edit, Geometry, PROCESS};
use crate::photo_state::{Moves, PhotoStore, Travels};
use crate::relpath::RelPath;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The colour and subject half of an edit: everything but crop, straighten, spots and lens. What an
/// agent may set; anything else in its JSON is refused (`deny_unknown_fields`), so it can never move
/// the owner's geometry. Units are the develop sliders' (`SLIDERS`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub blacks: f32,
    pub rolloff: f32,
    pub temp: f32,
    pub tint: f32,
    pub vibrance: f32,
    pub saturation: f32,
    pub purple_sat: f32,
    pub purple_lum: f32,
    pub skin_lum: f32,
    /// Skin saturation and hue (Lightroom's Orange saturation and hue), −100…100.
    pub skin_sat: f32,
    pub skin_hue: f32,
    pub mask: Option<Mask>,
    /// Process 3: local contrast through the subject mask (Clarity), 0…100.
    pub pop: f32,
    /// Process 3: fine local contrast toward glints in dark surroundings (hair sheen; Texture), 0…100.
    pub sheen: f32,
    /// Process 4: a Black Pro-Mist filter on the whole frame (highlights bloom, fine texture softens,
    /// blacks stay deep), 0…100.
    pub mist: f32,
    /// Process 5: CineStill-style halation, a warm red-orange fringe around the brightest lights (skin,
    /// mid-tones and blacks untouched), 0…100.
    pub halation: f32,
    /// Process 6: the Face retouch (ADR 0032), 0…100 each: wrinkles on facial skin softened, and
    /// under the eyes. Unset (None): the photo's own retouch is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retouch: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retouch_eyes: Option<f32>,
}

impl Look {
    /// The look of an edit.
    pub fn of(e: &Edit) -> Look {
        let e = e.sanitize();
        Look {
            exposure: e.exposure,
            contrast: e.contrast,
            highlights: e.highlights,
            shadows: e.shadows,
            blacks: e.blacks,
            rolloff: e.rolloff,
            temp: e.temp,
            tint: e.tint,
            vibrance: e.vibrance,
            saturation: e.saturation,
            purple_sat: e.purple_sat,
            purple_lum: e.purple_lum,
            skin_lum: e.skin_lum,
            skin_sat: e.skin_sat,
            skin_hue: e.skin_hue,
            mask: e.mask,
            pop: e.pop,
            sheen: e.sheen,
            mist: e.mist,
            halation: e.halation,
            retouch: (e.retouch != 0.0).then_some(e.retouch),
            retouch_eyes: (e.retouch_eyes != 0.0).then_some(e.retouch_eyes),
        }
    }

    /// `onto` with this look: its geometry, spots and lens choice kept; the look's values mean what
    /// they mean in the current process version.
    pub fn onto(&self, onto: &Edit) -> Edit {
        Edit {
            exposure: self.exposure,
            contrast: self.contrast,
            highlights: self.highlights,
            shadows: self.shadows,
            blacks: self.blacks,
            rolloff: self.rolloff,
            temp: self.temp,
            tint: self.tint,
            vibrance: self.vibrance,
            saturation: self.saturation,
            purple_sat: self.purple_sat,
            purple_lum: self.purple_lum,
            skin_lum: self.skin_lum,
            skin_sat: self.skin_sat,
            skin_hue: self.skin_hue,
            mask: self.mask.clone(),
            pop: self.pop,
            sheen: self.sheen,
            mist: self.mist,
            halation: self.halation,
            retouch: self.retouch.unwrap_or(onto.retouch),
            retouch_eyes: self.retouch_eyes.unwrap_or(onto.retouch_eyes),
            process: PROCESS,
            ..onto.clone()
        }
        .sanitize()
    }

    /// `base` with the fields given in `json` (an object) replaced: an agent sends only what it
    /// changes. Unknown fields (crop, angle…) are refused.
    pub fn overlay(base: &Look, json: &serde_json::Value) -> Result<Look> {
        let serde_json::Value::Object(given) = json else { bail!("the parameters must be a JSON object") };
        let mut v = serde_json::to_value(base)?;
        for (k, x) in given {
            v[k] = x.clone();
        }
        let look: Look = serde_json::from_value(v).context("parameters")?;
        // Held in range, as every edit is.
        Ok(Look::of(&look.onto(&Edit::default())))
    }
}

/// A suggestion for one photo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct Suggestion {
    pub look: Look,
    /// Why, in a few words ("faces +1.1 EV for the flash, purple stage light tamed").
    pub reason: String,
    /// The crop and straighten it was made for.
    pub geometry: Geometry,
    /// Who made it: "agent" or "auto".
    pub by: String,
    /// When (seconds since 1970, UTC).
    pub at: i64,
}

/// A photo's suggestion and whether it is stale.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
pub struct SuggestionStatus {
    pub suggestion: Suggestion,
    /// The crop or straighten changed since it was made: its mask would be misplaced, so it isn't
    /// applied until suggested again.
    pub stale: bool,
}

type Map = BTreeMap<String, Suggestion>;

fn path(lib: &Path) -> PathBuf {
    lib.join(crate::library::STATE_DIR).join("suggestions.json")
}

pub(crate) fn load(lib: &Path) -> Map {
    std::fs::read(path(lib)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(lib: &Path, m: &Map) -> Result<()> {
    crate::photo_state::save(&path(lib), &serde_json::to_vec_pretty(m)?)
}

/// A look for a photo as it is stored: keep-outs an agent placed in the cropped output
/// (`mask.faces`, its convenient frame) moved into the upright photo (`mask.keepouts`) through the
/// photo's geometry now, so a later turn or crop keeps them on the faces (`keepout`).
pub fn normalize(file: &Path, look: &Look) -> Look {
    let now = super::effective_edit(file);
    let e = look.onto(&now);
    if !super::keepout::needs_migration(&e) {
        return look.clone();
    }
    match super::subjects::aspect_of(file) {
        Some(a) => Look::of(&super::keepout::migrate_from(&e, &now, a)),
        None => look.clone(),
    }
}

/// Store a suggestion for a photo, made for its geometry now (replaces any earlier one).
pub fn suggest(file: &Path, look: &Look, reason: &str, by: &str) -> Result<Suggestion> {
    let (root, rel) = key_of(file)?;
    let now = super::effective_edit(file);
    let look = normalize(file, look);
    let s = Suggestion {
        look: Look::of(&look.onto(&Edit::default())),
        reason: reason.trim().to_string(),
        geometry: now.geometry_of(),
        by: by.to_string(),
        at: chrono::Utc::now().timestamp(),
    };
    let mut m = load(&root);
    m.insert(rel, s.clone());
    save(&root, &m)?;
    Ok(s)
}

/// Put a suggestion back as it was (undoing an apply or a dismiss).
pub fn restore(file: &Path, s: &Suggestion) -> Result<()> {
    let (root, rel) = key_of(file)?;
    let mut m = load(&root);
    m.insert(rel, s.clone());
    save(&root, &m)
}

fn stale(s: &Suggestion, now: &Edit) -> bool {
    !s.geometry.same(&now.geometry_of())
}

/// A photo's suggestion, if any, and whether it is stale.
pub fn get(file: &Path) -> Option<SuggestionStatus> {
    let (root, rel) = key_of(file).ok()?;
    let s = load(&root).remove(&rel)?;
    let stale = stale(&s, &super::effective_edit(file));
    Some(SuggestionStatus { suggestion: s, stale })
}

/// The photo's effective edit with its suggestion applied (for `render --suggested` and the loupe's
/// before/after), whether stale or not.
pub fn preview(file: &Path) -> Option<Edit> {
    get(file).map(|st| st.suggestion.look.onto(&super::effective_edit(file)))
}

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
pub struct Applied {
    pub file: PathBuf,
    /// The edit before (for Undo).
    #[schemars(with = "serde_json::Value")]
    pub before: Edit,
    /// The suggestion that was applied (for Undo: it comes back).
    pub suggestion: Suggestion,
    /// What changed, in words.
    pub what: String,
}

/// Apply a photo's suggestion: its look merged into the effective edit (the owner's geometry, spots
/// and lens kept), saved as one change, the suggestion gone. Refuses a stale one.
pub fn apply(file: &Path) -> Result<Applied> {
    let st = get(file).context("no suggestion for this photo")?;
    if st.stale {
        bail!("the suggestion is stale: the crop or straighten changed since it was made (suggest again)");
    }
    let before = super::effective_edit(file);
    let after = st.suggestion.look.onto(&before);
    let what = super::save_edit(file, &after)?;
    dismiss(file)?;
    Ok(Applied { file: file.to_path_buf(), before, suggestion: st.suggestion, what })
}

/// Forget a photo's suggestion. Returns it, if there was one.
pub fn dismiss(file: &Path) -> Result<Option<Suggestion>> {
    let (root, rel) = key_of(file)?;
    let mut m = load(&root);
    let s = m.remove(&rel);
    if s.is_some() {
        save(&root, &m)?;
    }
    Ok(s)
}

/// Every suggestion in a day folder (or any folder of a library): (photo, status), by name.
pub fn in_folder(dir: &Path) -> Vec<(PathBuf, SuggestionStatus)> {
    let Some(root) = crate::library::root_of(dir) else { return vec![] };
    let Some(prefix) = RelPath::from_abs(&root, dir) else { return vec![] };
    let p = prefix.as_str().to_string();
    let edits = super::load_edits(&root);
    load(&root)
        .into_iter()
        .filter(|(k, _)| p.is_empty() || k.strip_prefix(&p).is_some_and(|r| r.starts_with('/')))
        .filter_map(|(k, s)| {
            let file = RelPath::parse(&k).ok()?.to_abs(&root);
            file.is_file().then_some(())?;
            let now = super::edit_in(&edits, &root, &file).unwrap_or_else(|| super::effective_edit(&file));
            let stale = stale(&s, &now);
            Some((file, SuggestionStatus { suggestion: s, stale }))
        })
        .collect()
}

// ---------- the non-agent default: `suggest-edit --auto` ----------

/// Measurements of a rendered (cropped) frame, for an agent and for [`auto`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
pub struct Stats {
    /// Mean, median and 95th-percentile luminance (display 0…1).
    pub mean: f32,
    pub median: f32,
    pub p95: f32,
    /// Shares of pixels at the ends (any channel ≥ 250 / luminance ≤ 5 of 255).
    pub clipped_bright: f32,
    pub clipped_dark: f32,
    /// Share of saturated purple/magenta pixels (hue 235…345, saturation ≥ 0.25).
    pub purple: f32,
    /// Mean luminance inside the subjects (None without subjects).
    pub subject: Option<f32>,
    /// Mean red / blue and green / ((red + blue) / 2) of mid-tones (white-balance hint).
    pub rb: f32,
    pub g: f32,
}

fn hue_sat(c: [f32; 3]) -> (f32, f32) {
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
    (h, if mx > 0.0 { (mx - mn) / mx } else { 0.0 })
}

/// Measure a rendered frame; `subjects` in its coordinates.
/// Sort non-negative floats ascending, as `sort_by(total_cmp)` would (the same order to the bit:
/// for floats ≥ +0 the bits order as the values do), by a three-pass radix sort on those bits:
/// several times faster than a comparison sort on a frame's 33 million luminances.
fn sort_non_negative(v: &mut [f32]) {
    if v.iter().any(|x| x.is_sign_negative() || x.is_nan()) {
        v.sort_by(|a, b| a.total_cmp(b));
        return;
    }
    const BITS: u32 = 11;
    const B: usize = 1 << BITS;
    let mut src: Vec<u32> = v.iter().map(|x| x.to_bits()).collect();
    let mut dst = vec![0u32; src.len()];
    for pass in 0..3 {
        let shift = pass * BITS;
        let mut count = vec![0usize; B + 1];
        for &k in &src {
            count[((k >> shift) as usize & (B - 1)) + 1] += 1;
        }
        for i in 0..B {
            count[i + 1] += count[i];
        }
        for &k in &src {
            let b = (k >> shift) as usize & (B - 1);
            dst[count[b]] = k;
            count[b] += 1;
        }
        std::mem::swap(&mut src, &mut dst);
    }
    for (o, k) in v.iter_mut().zip(src) {
        *o = f32::from_bits(k);
    }
}

pub fn stats(img: &image::RgbImage, subjects: &[Subject]) -> Stats {
    let (w, h) = img.dimensions();
    let n = (w * h).max(1) as f32;
    let mut lums: Vec<f32> = Vec::with_capacity((w * h) as usize);
    let (mut bright, mut dark, mut purple) = (0f32, 0f32, 0f32);
    let (mut r_sum, mut g_sum, mut b_sum, mut mid) = (0f64, 0f64, 0f64, 0f64);
    let (mut s_sum, mut s_n) = (0f32, 0f32);
    let l = w.max(h) as f32;
    for (x, y, p) in img.enumerate_pixels() {
        let c = p.0.map(|v| v as f32 / 255.0);
        let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        lums.push(lum);
        if p.0.iter().any(|&v| v >= 250) {
            bright += 1.0;
        }
        if lum <= 5.0 / 255.0 {
            dark += 1.0;
        }
        let (hh, s) = hue_sat(c);
        if (235.0..=345.0).contains(&hh) && s >= 0.25 && lum > 0.04 {
            purple += 1.0;
        }
        if (0.2..0.8).contains(&lum) {
            r_sum += c[0] as f64;
            g_sum += c[1] as f64;
            b_sum += c[2] as f64;
            mid += 1.0;
        }
        if subjects.iter().any(|s| (x as f32 + 0.5 - s.x * w as f32).hypot(y as f32 + 0.5 - s.y * h as f32) <= s.r * l) {
            s_sum += lum;
            s_n += 1.0;
        }
    }
    sort_non_negative(&mut lums);
    let at = |q: f32| lums.get(((lums.len() as f32 - 1.0) * q) as usize).copied().unwrap_or(0.0);
    let (rb, g) =
        if mid > 0.0 { ((r_sum / b_sum.max(1e-6)) as f32, (g_sum / ((r_sum + b_sum) / 2.0).max(1e-6)) as f32) } else { (1.0, 1.0) };
    Stats {
        mean: lums.iter().sum::<f32>() / n,
        median: at(0.5),
        p95: at(0.95),
        clipped_bright: bright / n,
        clipped_dark: dark / n,
        purple: purple / n,
        subject: (s_n > 0.0).then(|| s_sum / s_n),
        rb,
        g,
    }
}

/// Where the subjects' faces should sit (display luminance): flash-lit faces at an event read well
/// here, as the four approved frames do.
pub const SUBJECT_TARGET: f32 = 0.52;

fn lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// Below this median luminance a frame is a dark room (flash on a dance floor): exposure follows the
/// owner's fitted rule, not a face target.
pub const DARK_ROOM: f32 = 0.25;
/// How far below detected faces the mask's centre sits (a share of the frame's height): faces are
/// heads, the people are below them (the owner's grading, 66 frames with faces, mean 0.107).
pub const FACE_TO_BODY: f32 = 0.107;

/// The default suggestion from a frame's stats (measured on its render with `now`) and its
/// subjects: exposure puts the subjects at [`SUBJECT_TARGET`], the mask is centred on their union,
/// purple tamed by how much there is, skin lifted when there are people, white balance nudged a
/// third of the way to neutral. An agent refines it. Returns the look and its reason.
pub fn auto(now: &Edit, st: &Stats, subjects: &[Subject], marked: bool) -> (Look, String) {
    let mut look = Look::of(now);
    let mut why: Vec<String> = vec![];
    // Exposure. A dark room (median under DARK_ROOM): the owner's own grading of a flash-lit dance floor
    // (73 frames, 2026-11-30) follows the frame's median closely, ev = -1.09 - 0.55 * log2(median)
    // (0.10 EV rms), where lifting faces to a fixed target overshot by 1-2 EV. Else subjects to the
    // target, or the median to mid-grey-ish; kept within reason.
    let (ev, what) = if st.median < DARK_ROOM {
        ((-1.09 - 0.55 * st.median.max(0.005).log2()).clamp(-1.0, 2.5), "dark room: the flash-lit people")
    } else {
        let (from, to, what) = match st.subject {
            Some(s) => (s, SUBJECT_TARGET, if marked { "marked subjects" } else { "faces" }),
            None => (st.median, 0.42, "the frame"),
        };
        ((lin(to) / lin(from.max(0.01))).log2().clamp(-1.5, 2.5), what)
    };
    let ev = (ev * 20.0).round() / 20.0;
    if ev.abs() >= 0.1 {
        look.exposure = (now.exposure + ev).clamp(-4.0, 4.0);
        why.push(format!("{what} {ev:+.2} EV"));
    }
    // Highlights: roll off where light would clip after the change.
    let lifted = ev > 0.3 || st.p95 > 0.9;
    if st.clipped_bright > 0.002 || lifted {
        look.rolloff = look.rolloff.max(if st.clipped_bright > 0.01 || ev > 1.0 { 50.0 } else { 35.0 });
        why.push("highlights rolled off".into());
    }
    // Blacks: a firm floor, more in a dark room.
    look.blacks = look.blacks.min(if st.median < 0.25 { -40.0 } else { -20.0 });
    // Purple/magenta stage light.
    if st.purple > 0.02 {
        look.purple_sat = look.purple_sat.min(-(st.purple * 400.0).clamp(15.0, 35.0).round());
        why.push("purple tamed".into());
    }
    if !subjects.is_empty() {
        look.skin_lum = look.skin_lum.max(12.0);
    }
    // White balance: a third of the way to neutral mid-tones, at most ±20.
    let t = ((1.0 - st.rb) / (0.004 * (1.0 + st.rb)) / 3.0).clamp(-20.0, 20.0).round();
    let g = ((1.0 - 1.0 / st.g.max(0.1)) / 0.004 / 3.0).clamp(-20.0, 20.0).round();
    if t.abs() >= 3.0 {
        look.temp = (now.temp + t).clamp(-100.0, 100.0);
        why.push(if t > 0.0 { "warmer".into() } else { "cooler".into() });
    }
    if g.abs() >= 3.0 {
        look.tint = (now.tint + g).clamp(-100.0, 100.0);
        why.push(if g < 0.0 { "less magenta".into() } else { "less green".into() });
    }
    look.vibrance = look.vibrance.max(10.0);
    // The subject-centred vignette: their union, roomy, else the frame's centre and gentler. Detected
    // faces are heads: the owner's grading put the mask's centre FACE_TO_BODY below them and sized it
    // to the people (0.33 × 0.40 of the long edge on average), so the bodies stay lit. Marked subjects
    // are where the owner put them.
    look.mask = Some(match union(subjects) {
        Some((cx, cy, hw, hh)) => {
            why.push(format!("vignette on the {}", if marked { "marked subjects" } else { "people" }));
            let (cy, min_rx, min_ry) = if marked { (cy, 0.2, 0.26) } else { ((cy + FACE_TO_BODY).min(0.7), 0.3, 0.38) };
            Mask {
                ellipses: vec![Ellipse { cx, cy, rx: (hw * 1.6).max(min_rx), ry: (hh * 1.8).max(min_ry), feather: 0.6, angle: 0.0 }],
                ev: 1.3,
                faces: vec![],
                keepouts: vec![],
                ..Default::default()
            }
        }
        None => Mask {
            ellipses: vec![Ellipse { cx: 0.5, cy: 0.55, rx: 0.38, ry: 0.45, feather: 0.6, angle: 0.0 }],
            ev: 0.8,
            faces: vec![],
            keepouts: vec![],
            ..Default::default()
        },
    });
    let reason = if why.is_empty() { "a firmer floor and a gentle vignette".to_string() } else { why.join(", ") };
    (look, reason)
}

/// The subjects' union: centre (fractions of the frame) and half-size (shares of its long edge,
/// as a mask's radii). Subjects' radii are shares of the long edge already; the centre is not, so
/// this assumes the caller's frame (any aspect) and returns radii in long-edge shares.
fn union(subjects: &[Subject]) -> Option<(f32, f32, f32, f32)> {
    if subjects.is_empty() {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for s in subjects {
        x0 = x0.min(s.x);
        x1 = x1.max(s.x);
        y0 = y0.min(s.y);
        y1 = y1.max(s.y);
    }
    let r = subjects.iter().map(|s| s.r).fold(0.0, f32::max);
    Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0 + r, (y1 - y0) / 2.0 + r))
}

/// A detected face in the cropped output: its box as fractions of the output's width and height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, specta::Type, schemars::JsonSchema)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
}

/// Faces found in the upright photo (`faces::Face`, fractions of it) mapped into the cropped output
/// of `g`; faces wholly outside the crop are left out.
pub fn faces_in_output(faces: &[crate::faces::Face], g: &Geometry, aspect: f32) -> Vec<FaceBox> {
    faces
        .iter()
        .filter_map(|f| {
            let corners =
                [(f.x, f.y), (f.x + f.w, f.y), (f.x, f.y + f.h), (f.x + f.w, f.y + f.h)].map(|(x, y)| g.from_source(aspect, x, y));
            let x0 = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min);
            let x1 = corners.iter().map(|c| c.0).fold(f32::MIN, f32::max);
            let y0 = corners.iter().map(|c| c.1).fold(f32::MAX, f32::min);
            let y1 = corners.iter().map(|c| c.1).fold(f32::MIN, f32::max);
            (x1 > 0.0 && y1 > 0.0 && x0 < 1.0 && y0 < 1.0).then_some(FaceBox { x: x0, y: y0, w: x1 - x0, h: y1 - y0, score: f.score })
        })
        .collect()
}

/// A face box (fractions of the upright photo) turned `quarter` quarters clockwise, as the edit's
/// ⟲/⟳ turns the picture.
pub fn turn_face(f: &crate::faces::Face, quarter: u8) -> crate::faces::Face {
    let mut t = f.clone();
    for _ in 0..quarter % 4 {
        let (x, y, w, h) = (t.x, t.y, t.w, t.h);
        t.x = 1.0 - y - h;
        t.y = x;
        t.w = h;
        t.h = w;
    }
    t
}

/// Faces as subjects (a circle round each box) in an output of `out_aspect` = width / height.
pub fn subjects_of(faces: &[FaceBox], out_aspect: f32) -> Vec<Subject> {
    let (ow, oh) = (out_aspect.max(1e-3), 1.0f32);
    faces.iter().map(|f| Subject { x: f.x + f.w / 2.0, y: f.y + f.h / 2.0, r: 0.5 * (f.w * ow).max(f.h * oh) / ow.max(oh) }).collect()
}

/// What `look` and `--auto` see of a photo: its effective edit rendered (cropped) at `size`, its
/// subjects there (the owner's marks, else the given faces), stats.
pub struct Seen {
    pub edit: Edit,
    pub image: image::RgbImage,
    pub subjects: Vec<Subject>,
    pub marked: bool,
    pub faces: Vec<FaceBox>,
    pub stats: Stats,
}

/// See a photo as it is now (`faces`: detected in the upright photo, e.g. from the cull's cache).
pub fn see(file: &Path, faces: &[crate::faces::Face], size: u32) -> Option<Seen> {
    let edit = super::effective_edit(file);
    see_with(file, &edit, faces, size)
}

/// [`see`] with a given edit (`render --suggested` sees the suggestion).
pub fn see_with(file: &Path, edit: &Edit, faces: &[crate::faces::Face], size: u32) -> Option<Seen> {
    let image = super::render_sized(file, edit, &super::export::Size::LongEdge { px: size })?;
    // Faces are found in the upright photo; the edit's quarter turns come before its straighten and
    // crop (`render_decoded`), so the boxes turn with them, and so does the aspect they're mapped in.
    let q = edit.quarter % 4;
    let upright = super::subjects::aspect_of(file).unwrap_or(image.width() as f32 / image.height().max(1) as f32);
    let aspect = if q % 2 == 1 { 1.0 / upright.max(1e-3) } else { upright };
    let turned: Vec<crate::faces::Face> = faces.iter().map(|f| turn_face(f, q)).collect();
    let g = edit.geometry_of();
    let boxes = faces_in_output(&turned, &g, aspect);
    let marked_now = super::subjects::get(file);
    let marked = !marked_now.is_empty();
    let subjects = if marked { marked_now } else { subjects_of(&boxes, image.width() as f32 / image.height().max(1) as f32) };
    let stats = stats(&image, &subjects);
    Some(Seen { edit: edit.clone(), image, subjects, marked, faces: boxes, stats })
}

/// `suggest-edit --auto`: the default look for a photo from what [`see`] measures.
pub fn auto_for(file: &Path, faces: &[crate::faces::Face]) -> Option<(Look, String)> {
    auto_styled(file, faces, faces, Style::Natural, None)
}

/// A look's style on top of [`auto`]: `Natural` corrects (the colour tamed); `Club` is the owner's
/// premium club look (2026-11-30): lean into the darkness, lift the colours, lift the people.
/// `ClubSoft` is the club look held back (stream UICLUB): less Pop, Sheen, Mist and Halation, a
/// gentler falloff, for frames already lit well or wanted quieter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    #[default]
    Natural,
    Club,
    ClubSoft,
    /// Golden hour through a Black Pro-Mist (the owner's Bali sunset, 2026-12-06): into the sun or
    /// with the sun behind the camera, told per frame ([`Light::of`]).
    GoldenHour,
    /// [`Style::GoldenHour`] as if shooting into the sun, whatever the frame says.
    GoldenBacklit,
    /// [`Style::GoldenHour`] as if the sun were behind the camera, whatever the frame says.
    GoldenFrontlit,
}

impl Style {
    fn golden(self) -> bool {
        matches!(self, Style::GoldenHour | Style::GoldenBacklit | Style::GoldenFrontlit)
    }
}

/// [`auto`] in a style: deterministic, from the frame's stats and its faces (or marked subjects).
/// The club and golden-hour styles keep faces out of Pop and Sheen: the heads `develop::autoface` finds in the frame
/// developed with the natural look (lifted where still dark, looked at four ways, `all_faces` from the
/// cull among them), as keep-outs in the upright photo; without an engine, the detected faces.
pub fn auto_styled(
    file: &Path,
    faces: &[crate::faces::Face],
    all_faces: &[crate::faces::Face],
    style: Style,
    engine: Option<&crate::faces::Engine>,
) -> Option<(Look, String)> {
    let s = see(file, faces, 800)?;
    let (look, why) = auto(&s.edit, &s.stats, &s.subjects, s.marked);
    Some(match style {
        Style::Natural => (look, why),
        Style::Club | Style::ClubSoft | Style::GoldenHour | Style::GoldenBacklit | Style::GoldenFrontlit => {
            let keepouts = match super::autoface::detect(file, &look.onto(&s.edit), all_faces, engine) {
                Some(d) => d.keepouts,
                None => {
                    let out = face_keepouts(&s.faces, s.image.width(), s.image.height());
                    let a = super::subjects::aspect_of(file).unwrap_or(s.image.width() as f32 / s.image.height().max(1) as f32);
                    out.iter().map(|e| super::keepout::to_source(e, s.edit.quarter, &s.edit.geometry_of(), a)).collect()
                }
            };
            if style.golden() {
                let light = match style {
                    Style::GoldenBacklit => (Light::IntoTheSun, "into the sun (chosen)".to_string()),
                    Style::GoldenFrontlit => (Light::SunBehind, "sun behind you (chosen)".to_string()),
                    _ => Light::of(&s.stats, !s.faces.is_empty() || s.marked),
                };
                let (look, why) = golden(look, light, &keepouts);
                // Skin measured on the look's own render, then brought to the skin line (`skin_fix`).
                // The lift stays the soft ellipses: against a bright sunset sky the people's outline
                // drew a grey halo round hair and shoulders.
                // Weighed as the render will treat skin: over the person matte where one is placed
                // (the skin sliders place it, `matte::resolve`), else by colour.
                let edit = look.onto(&s.edit);
                let matte = edit.mask.is_some() && super::matte::for_photo(file).is_some();
                return Some(match see_with(file, &edit, faces, 640).and_then(|r| skin_of(&r.image, &r.faces, matte)) {
                    Some(sk) => skin_fix(look, &why, sk),
                    None => (look, why),
                });
            }
            let (mut look, why) = if style == Style::ClubSoft { club_soft(look, &why, &keepouts) } else { club(look, &why, &keepouts) };
            // The lift follows the people's outline where Vision outlines them (`matte`), else the
            // ellipses as before.
            if super::matte::for_photo(file).is_some()
                && let Some(m) = look.mask.as_mut()
            {
                m.subject = super::grade::SubjectShape::People;
            }
            (look, why)
        }
    })
}

/// Detected faces (boxes in the cropped output) as keep-outs there (`keepout::around`).
pub fn face_keepouts(faces: &[FaceBox], w: u32, h: u32) -> Vec<Ellipse> {
    let boxes: Vec<(f32, f32, f32, f32, f32)> = faces.iter().map(|f| (f.x, f.y, f.w, f.h, 0.0)).collect();
    super::keepout::around(&boxes, w, h)
}

/// Pop, Sheen and Mist in the club look: the people crisp, not crunchy (Pop lowered from 35 when Mist
/// came: the owner found the frames too sharp and digital), highlights on long hair (never faces or
/// skin), and a Black Pro-Mist's bloom and softness over the whole frame (`mist`), tuned on the owner's
/// club night (2026-11-29).
pub const CLUB_POP: f32 = 20.0;
pub const CLUB_SHEEN: f32 = 50.0;
pub const CLUB_MIST: f32 = 40.0;
/// Halation in the club look: CineStill 800T's warm red fringe around the light trails, LEDs and
/// flash-lit whites (k 3.0, the owner's approved prototype, 2026-11-30).
pub const CLUB_HALATION: f32 = 50.0;

/// The club look over a natural one, the same steps on every frame, exposure and local contrast only
/// (the owner: skin stays as shot, so no colour moves): the people +0.35 EV, a deep floor, the lights
/// held (roll-off), the dark around the people leaned into (the mask's falloff to −2.3 EV over a
/// tighter feather, the ellipse a little larger and lower so bodies stay lit), the people popped as a
/// whole (Pop) inside it, highlights on their long hair (Sheen, the `faces` kept out), and a Black
/// Pro-Mist over it all (Mist: the lights bloom, skin and fine texture soften, the blacks stay deep).
/// White balance, saturation, vibrance, contrast and the purple and skin tools are left at zero.
/// `keepouts` are the faces kept out, in the upright photo (`Mask::keepouts`).
pub fn club(mut look: Look, why: &str, keepouts: &[Ellipse]) -> (Look, String) {
    look.exposure = (look.exposure + 0.35).clamp(-4.0, 4.0);
    look.blacks = look.blacks.min(-65.0);
    look.rolloff = look.rolloff.max(65.0);
    look.contrast = 0.0;
    look.temp = 0.0;
    look.tint = 0.0;
    look.saturation = 0.0;
    look.vibrance = 0.0;
    look.skin_lum = 0.0;
    look.purple_sat = 0.0;
    look.purple_lum = 0.0;
    look.pop = CLUB_POP;
    look.sheen = CLUB_SHEEN;
    look.mist = CLUB_MIST;
    look.halation = CLUB_HALATION;
    if let Some(m) = look.mask.as_mut() {
        m.ev = 2.3;
        m.faces = vec![];
        m.keepouts = keepouts.to_vec();
        for e in &mut m.ellipses {
            e.feather = 0.4;
            e.rx = (e.rx + 0.04).min(2.0);
            e.ry = (e.ry + 0.06).min(2.0);
            e.cy = (e.cy + 0.03).min(1.5);
        }
    }
    let ev = look.exposure;
    (
        look,
        format!(
            "club: the people {ev:+.2} EV and popped, hair lifted, a black mist's glow, a warm halation round the lights, deep blacks, the dark around them leaned into, colour as shot ({why})"
        ),
    )
}

/// The club look held back (stream UICLUB): [`club`] with Pop, Sheen, Mist and Halation at about
/// 60%, half its falloff and a softer floor.
pub fn club_soft(look: Look, why: &str, keepouts: &[Ellipse]) -> (Look, String) {
    let (mut look, _) = club(look, why, keepouts);
    look.exposure = (look.exposure - 0.15).clamp(-4.0, 4.0);
    look.blacks = -40.0;
    look.rolloff = 55.0;
    look.pop = 12.0;
    look.sheen = 30.0;
    look.mist = 25.0;
    look.halation = 30.0;
    if let Some(m) = look.mask.as_mut() {
        m.ev = 1.4;
        for e in &mut m.ellipses {
            e.feather = 0.5;
        }
    }
    let ev = look.exposure;
    (look, format!("club, soft: the people {ev:+.2} EV, a lighter mist and halation, the dark around them eased, colour as shot ({why})"))
}

// ---------- golden hour through a Black Pro-Mist (the owner's Bali sunset, 2026-12-06) ----------
//
// Research behind it (2026-12-06): a Black Pro-Mist already blooms the lights, lifts the shadows and
// lowers contrast at the lens (Digital Camera World's 1/4 review: "raises shadows", highlights softened,
// skin barely touched), so the look adds no Mist or Halation and gives back some contrast and black
// density (Fstoppers, "Why raising the blacks can make a Lightroom sunset glow": the glow lives in the
// lifted blacks round the light, so the floor comes down only part way). Golden light makes skin read
// orange; colourists keep the warmth in the scene and tame the skin instead (Lightroom: Orange
// saturation down, Orange luminance up, hue nudged towards red; white balance cooled only a little),
// skin on the vectorscope's skin line (I-line, 123°). Backlit subjects are lifted with a subject mask
// while the sky and the sun's roll-off are held (Adobe's and Fstoppers' backlit-portrait guides).

/// Where the sun is, for the golden-hour look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Light {
    /// Shooting into the sun: the people backlit against a bright sky, the sun in or near the frame.
    IntoTheSun,
    /// The sun behind the camera: the people lit by it.
    SunBehind,
}

/// The share of clipped pixels that says the sun (or its glare) is in the frame: the owner's backlit
/// picks measured 0.002–0.04, the sun-lit ones 0 (white dresses and skies included, the mist keeping
/// them under white).
pub const SUN_CLIPPED: f32 = 0.002;

impl Light {
    /// From a frame's stats: the sun in the frame (some of it clipped), or no face to be found in a
    /// frame whose lights are bright (a silhouette against the sky), is into the sun; otherwise the
    /// sun is behind the camera. `people`: faces were found or subjects marked.
    pub fn of(st: &Stats, people: bool) -> (Light, String) {
        if st.clipped_bright >= SUN_CLIPPED {
            (Light::IntoTheSun, format!("into the sun ({:.1}% of the frame at white)", st.clipped_bright * 100.0))
        } else if !people && st.p95 >= 0.8 {
            (Light::IntoTheSun, "into the sun (a silhouette against a bright sky)".into())
        } else {
            (Light::SunBehind, "sun behind you".into())
        }
    }
}

/// How far the golden look takes exposure (EV, from the natural look's exposure on the faces): down
/// as far as −GOLDEN_MAX_EV, up to GOLDEN_MAX_EV with the sun behind you but only GOLDEN_INTO_MAX_EV into
/// the sun, where any more spread the sun's bloom over the heads (DSC01879, DSC01904 at +0.6 EV): the
/// people are lifted by Shadows and the mask instead, the sky and the sun's roll-off left to carry the frame.
pub const GOLDEN_MAX_EV: f32 = 0.6;
pub const GOLDEN_INTO_MAX_EV: f32 = 0.15;
/// Highlight roll-off into the sun: low. The raw holds the Black Pro-Mist's bloom above white round the
/// sun; a roll-off of 60–70 brought it back into range as a wide flat glare over the heads (DSC01904,
/// DSC01808), where 0–20 keeps the compact disc the camera drew.
pub const GOLDEN_INTO_ROLLOFF: f32 = 15.0;

/// The subject mask's falloff in the golden look (EV under the people): into the sun, and with the sun
/// behind you. Soft (feather [`GOLDEN_FEATHER`]) and on the ellipses only, so a bright sky darkens as a
/// gentle gradient, never as a halo round the people.
pub const GOLDEN_LIFT: [f32; 2] = [0.6, 0.35];
pub const GOLDEN_FEATHER: f32 = 0.7;

/// The golden-hour look over a natural one (`look`, made by [`auto`]: its exposure and its mask on the
/// people), for `light` (with its words): no Mist or Halation (the filter on the lens made them),
/// contrast and part of the black floor given back, the sky's gradient held by Highlights and the
/// roll-off, a touch of vibrance for sea and sky, skin a little lighter (Lightroom's Orange luminance).
/// Into the sun: the people lifted by Shadows and the subject mask, the sun's disc kept (a low roll-off,
/// [`GOLDEN_INTO_ROLLOFF`]), the sky darkened by Highlights, rim-lit hair given some
/// sheen, white balance as shot (the warmth is the picture). Sun behind you: a gentler lift, the warm
/// cast eased a little. Skin saturation and hue are set afterwards from the skin measured on the
/// render ([`skin_fix`]). `keepouts` are the faces kept out of Pop and Sheen, in the upright photo.
pub fn golden(mut look: Look, light: (Light, String), keepouts: &[Ellipse]) -> (Look, String) {
    let into = light.0 == Light::IntoTheSun;
    look.exposure = look.exposure.clamp(-GOLDEN_MAX_EV, if into { GOLDEN_INTO_MAX_EV } else { GOLDEN_MAX_EV });
    look.contrast = if into { 10.0 } else { 8.0 };
    look.highlights = if into { -35.0 } else { -10.0 };
    look.shadows = if into { 25.0 } else { 0.0 };
    look.blacks = if into { -30.0 } else { -22.0 };
    look.rolloff = if into { GOLDEN_INTO_ROLLOFF } else { 40.0 };
    look.temp = if into { 0.0 } else { -5.0 };
    look.tint = 0.0;
    look.saturation = 0.0;
    look.vibrance = if into { 8.0 } else { 5.0 };
    look.purple_sat = 0.0;
    look.purple_lum = 0.0;
    look.skin_lum = if into { 10.0 } else { 6.0 };
    look.skin_sat = 0.0;
    look.skin_hue = 0.0;
    look.pop = if into { 10.0 } else { 8.0 };
    look.sheen = if into { 25.0 } else { 10.0 };
    look.mist = 0.0;
    look.halation = 0.0;
    if let Some(m) = look.mask.as_mut() {
        m.ev = GOLDEN_LIFT[usize::from(!into)];
        m.faces = vec![];
        m.keepouts = keepouts.to_vec();
        m.subject = super::grade::SubjectShape::Ellipses;
        m.people.clear();
        for e in &mut m.ellipses {
            e.feather = GOLDEN_FEATHER;
        }
    }
    let ev = look.exposure;
    let what = if into {
        "the people lifted out of the shadows against the sky, the sun kept as the camera drew it, rim light on the hair, warmth as shot"
    } else {
        "a gentle lift, the warm cast eased"
    };
    (
        look,
        format!(
            "golden hour, {}: exposure {ev:+.2} EV, {what}, contrast and blacks given back to the mist, no added mist or halation",
            light.1
        ),
    )
}

/// Skin measured on a render: mean HSV hue (degrees) and saturation of the skin pixels in the faces,
/// the mean weight Skin saturation and hue give them (`grade::skin_tone_weight`), how many.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Skin {
    pub hue: f32,
    pub sat: f32,
    pub weight: f32,
    pub n: usize,
}

/// The skin in `faces` (boxes in `img`'s frame): the middle of each box (cheeks and nose, not hair or
/// the background), pixels of skin's hues (red to yellow) with some saturation, neither black nor white.
/// None with fewer than 50 such pixels.
pub fn skin_of(img: &image::RgbImage, faces: &[FaceBox], matte: bool) -> Option<Skin> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (mut hs, mut hc, mut sat, mut wt, mut n) = (0f64, 0f64, 0f64, 0f64, 0usize);
    for f in faces {
        let x0 = ((f.x + f.w * 0.2) * w).max(0.0) as u32;
        let x1 = (((f.x + f.w * 0.8) * w).max(0.0) as u32).min(img.width());
        let y0 = ((f.y + f.h * 0.3) * h).max(0.0) as u32;
        let y1 = (((f.y + f.h * 0.85) * h).max(0.0) as u32).min(img.height());
        for y in y0..y1 {
            for x in x0..x1 {
                let c = img.get_pixel(x, y).0.map(|v| v as f32 / 255.0);
                let mx = c[0].max(c[1]).max(c[2]);
                let (hh, s) = hue_sat(c);
                if (hh <= 55.0 || hh >= 340.0) && s > 0.1 && s < 0.9 && mx > 0.15 && mx < 0.98 {
                    let r = (hh as f64).to_radians();
                    hs += r.sin();
                    hc += r.cos();
                    sat += s as f64;
                    let on = if matte { 1.0 } else { super::grade::skin_locus(c) };
                    wt += (super::grade::skin_tone_weight(hh, s, mx) * on) as f64;
                    n += 1;
                }
            }
        }
    }
    (n >= 50).then(|| Skin {
        hue: (hs.atan2(hc).to_degrees() as f32).rem_euclid(360.0),
        sat: (sat / n as f64) as f32,
        weight: (wt / n as f64) as f32,
        n,
    })
}

/// Where natural skin sits after the golden look: saturation of sun-kissed but not orange skin (the
/// owner's "too orange" group of four measured 0.65–0.71; brought to 0.45 they read grey, the owner
/// said: golden-hour skin stays warm; 0.55 still read desaturated on a tanned woman), and the band of HSV hue that reads as skin rather than orange
/// (yellow) or pink (red), round the vectorscope's skin line (123°, about 17° of hue in sRGB): [`SKIN_HUE`].
/// Retouchers take orange saturation down in small steps (±5…10, rarely past −20) and lift orange
/// luminance instead, since a large cut turns skin grey: so the cut is held to [`SKIN_SAT_MAX_CUT`].
pub const SKIN_SAT: f32 = 0.62;
/// The most Skin saturation the golden look takes off (slider units).
pub const SKIN_SAT_MAX_CUT: f32 = 15.0;
/// The hue band was 10…20°; skin at 13–14° then read red once the look cooled the cast (the group of
/// four), so it's centred on color-grade-ai's skin target (`metrics::TARGET_SKIN_HUE`, 20°, whose
/// `red_skin_fix` turns red-orange skin about 8° towards peach): 16…22°.
pub const SKIN_HUE: [f32; 2] = [16.0, 22.0];

/// Skin saturation and hue for the look from the skin measured on its render: saturation brought down
/// towards [`SKIN_SAT`] (never raised, at most [`SKIN_SAT_MAX_CUT`] off), hue turned back into
/// [`SKIN_HUE`] (2° inside it) when outside, both through the weight those pixels get; hue held to
/// −100…+40.
pub fn skin_fix(mut look: Look, why: &str, sk: Skin) -> (Look, String) {
    let w = sk.weight.max(0.25);
    let mut said = vec![];
    if sk.sat > SKIN_SAT {
        look.skin_sat = ((SKIN_SAT / sk.sat - 1.0) / w * 100.0).clamp(-SKIN_SAT_MAX_CUT, 0.0).round();
        let to = sk.sat * (1.0 + look.skin_sat / 100.0 * w);
        said.push(format!("skin saturation {:.2} → {to:.2}", sk.sat));
    }
    let to = if sk.hue > SKIN_HUE[1] && sk.hue < 180.0 {
        Some(SKIN_HUE[1] - 2.0)
    } else if sk.hue < SKIN_HUE[0] || sk.hue >= 180.0 {
        Some(SKIN_HUE[0] + 2.0)
    } else {
        None
    };
    if let Some(to) = to {
        let dh = (to - sk.hue + 180.0).rem_euclid(360.0) - 180.0;
        look.skin_hue = (dh / (super::grade::SKIN_HUE_DEG * w) * 100.0).clamp(-100.0, 40.0).round();
        said.push(format!("skin hue {:.0}° → {to:.0}°", sk.hue));
    }
    if said.is_empty() {
        return (look, why.to_string());
    }
    (look, format!("{why}; {}", said.join(", ")))
}

// ---------- the whole suggestion, shared by `suggest-edit` and the app's looks ----------

/// Each photo's faces from the cull's cache (measured now where missing): its main faces (the
/// subjects' circles) and all of them (for keep-outs); none with face checks off
/// (`SHOTSEER_FACES=off`) or without an engine.
pub fn faces_of(paths: &[PathBuf], engine: Option<&crate::faces::Engine>) -> Vec<(Vec<crate::faces::Face>, Vec<crate::faces::Face>)> {
    let Some(engine) = engine else { return vec![(vec![], vec![]); paths.len()] };
    let mut cache = crate::cull::Cache::load();
    let sig = crate::cull::measure_all_with(paths, &mut cache, Some(engine));
    cache.save();
    sig.into_iter()
        .map(|s| {
            let Some(s) = s else { return (vec![], vec![]) };
            let Some(set) = s.faces else { return (vec![], vec![]) };
            let main = crate::faces::main_faces(&set.faces, s.aspect);
            let m = if main.is_empty() { set.faces.clone() } else { main.into_iter().map(|i| set.faces[i].clone()).collect() };
            (m, set.faces)
        })
        .collect()
}

/// What [`finish`] made of a look on a photo.
#[derive(Debug, Clone)]
pub struct Finished {
    /// The look with the people it follows and the fix's keep-outs (in the upright photo).
    pub look: Look,
    /// The photo's edit now with the look on it.
    pub edit: Edit,
    /// Who a `people` lift follows, when [`finish`] decided it (points in the upright photo).
    pub decided: Vec<super::people::Decided>,
    /// What the fix did.
    pub fixed: Vec<super::autoface::Fixed>,
    /// The keep-out check after the fix, with the lift check of a `people` lift folded in
    /// (`autoface::Check::lift`); None when not checked or no engine could look.
    pub check: Option<super::autoface::Check>,
}

/// The rest of a suggestion once its look is chosen (stream UICLUB: one path for `suggest-edit`
/// and the app's looks): keep-outs an agent placed moved into the upright photo, who a `people`
/// lift follows (`people` as given, else decided by `people::roles_for`), then with `check` the
/// keep-out check, fixed with `fix` (keep-outs added or grown, `autoface::fix`), and the lift check
/// (`liftcheck`). `now` is the photo's edit (its geometry is kept); `all_faces` the cull's faces.
#[allow(clippy::too_many_arguments, reason = "the steps' inputs, each optional")]
pub fn finish(
    file: &Path,
    now: &Edit,
    look: &Look,
    people: Option<Vec<super::people::PersonRole>>,
    all_faces: &[crate::faces::Face],
    check: bool,
    fix: bool,
    engine: Option<&crate::faces::Engine>,
) -> Finished {
    let mut look = normalize(file, look);
    let mut decided = vec![];
    if let Some(sent) = people {
        if let Some(m) = look.mask.as_mut() {
            m.people = sent;
        }
    } else if look.mask.as_ref().is_some_and(|m| m.subject == super::grade::SubjectShape::People && m.people.is_empty())
        && let Some(roles) = super::people::roles_for(file, &look.onto(now), engine)
        && let Some(m) = look.mask.as_mut()
    {
        m.people = roles.iter().map(|d| super::people::PersonRole { at: d.at, role: d.role }).collect();
        decided = roles;
    }
    let mut edit = look.onto(now);
    let mut fixed = vec![];
    let checked = if check {
        match super::autoface::detect(file, &edit, all_faces, engine) {
            Some(found) if fix => {
                let f = super::autoface::fix(file, &edit, &found);
                fixed = f.fixed;
                if !fixed.is_empty() {
                    edit = f.edit;
                    look = Look::of(&edit);
                }
                f.check
            }
            Some(found) => super::autoface::check(file, &edit, &found),
            None => None,
        }
        .map(|c| c.with_lift(file, &edit))
    } else {
        None
    };
    Finished { look, edit, decided, fixed, check: checked }
}

/// `suggest-edit --auto --style …` as a whole: the photo's faces, the look in the style, who the lift
/// follows, the check and its fix, and the lift check. None when the photo can't be rendered.
pub fn auto_full(file: &Path, style: Style, engine: Option<&crate::faces::Engine>) -> Option<(Finished, String)> {
    let file = super::edit_key(file);
    let (fc, all) = faces_of(std::slice::from_ref(&file), engine).pop().unwrap_or_default();
    let (look, why) = auto_styled(&file, &fc, &all, style, engine)?;
    let now = super::effective_edit(&file);
    Some((finish(&file, &now, &look, None, &all, true, true, engine), why))
}

// ---------- the store ----------

/// `suggestions.json` in the registry (ADR 0020).
pub struct Suggestions;

impl PhotoStore for Suggestions {
    fn name(&self) -> &'static str {
        "suggestions"
    }
    fn entries(&self) -> &'static [&'static str] {
        &["suggestions.json"]
    }
    fn user_state(&self) -> bool {
        false // a proposal; once applied it is the edit (records), which is the user's
    }
    fn travels(&self) -> Travels {
        Travels::Never("a proposal for this library's owner to apply or dismiss; the applied edit travels")
    }
    fn keys(&self, lib: &Path) -> BTreeSet<RelPath> {
        load(lib).keys().filter_map(|k| RelPath::parse(k).ok()).collect()
    }
    fn rekey(&self, lib: &Path, moves: &Moves) -> Result<()> {
        let m = load(lib);
        let mut changed = false;
        let out: Map = m
            .into_iter()
            .map(|(k, v)| match moves.map_str(&k) {
                Some(n) => {
                    changed = true;
                    (n, v)
                }
                None => (k, v),
            })
            .collect();
        if changed { save(lib, &out) } else { Ok(()) }
    }
    fn forget(&self, lib: &Path, rels: &[RelPath]) -> Result<()> {
        let mut m = load(lib);
        let n = m.len();
        for r in rels {
            m.remove(r.as_str());
        }
        if m.len() != n { save(lib, &m) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The radix sort orders luminances exactly as the comparison sort did (stats keep their values).
    #[test]
    fn luminances_sort_as_before() {
        let mut a: Vec<f32> =
            (0..100_000u32).map(|i| ((i.wrapping_mul(2_654_435_761) >> 8) as f32 / 16_777_216.0) * (i % 3) as f32).collect();
        a.extend([0.0, 1.0, 1e-30, 0.5, 0.5]);
        let mut b = a.clone();
        b.sort_by(|x, y| x.total_cmp(y));
        super::sort_non_negative(&mut a);
        assert_eq!(a.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), b.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
    }

    fn library() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let lib = t.path().join("Photos");
        let day = lib.join("2026/2026-11-30");
        std::fs::create_dir_all(lib.join(crate::library::STATE_DIR)).unwrap();
        std::fs::create_dir_all(&day).unwrap();
        let img = image::RgbImage::from_fn(600, 400, |x, _| image::Rgb([40 + (x / 10) as u8, 40, 60]));
        let jpg = day.join("DSC01049.JPG");
        std::fs::write(&jpg, crate::preview::encode_jpeg(&img, 90).unwrap()).unwrap();
        (t, lib, jpg)
    }

    /// Apply keeps the owner's crop, straighten, spots and lens; it is one saved change with words;
    /// the suggestion is gone after, and can be put back (Undo).
    #[test]
    fn apply_keeps_the_owners_geometry() {
        let (_t, _lib, jpg) = library();
        let owner =
            Edit { angle: 2.0, crop: Some([0.1, 0.1, 0.8, 0.7]), contrast: 10.0, lens: crate::lens::LensMode::Off, ..Default::default() };
        crate::develop::save_edit(&jpg, &owner).unwrap();
        let look = Look::overlay(
            &Look::of(&owner),
            &serde_json::json!({"exposure": 1.1, "purple_sat": -25, "blacks": -40,
            "mask": {"ellipses": [{"cx": 0.55, "cy": 0.47, "rx": 0.26, "ry": 0.32}], "ev": 1.4}}),
        )
        .unwrap();
        assert_eq!(look.contrast, 10.0, "what the agent didn't send stays");
        suggest(&jpg, &look, "faces +1.1 EV", "agent").unwrap();
        let st = get(&jpg).unwrap();
        assert!(!st.stale);
        let a = apply(&jpg).unwrap();
        let now = crate::develop::edit_for(&jpg);
        assert_eq!((now.angle, now.crop, now.lens), (owner.angle, owner.crop.map(|c| crate::develop::clamp_crop(c).unwrap()), owner.lens));
        assert_eq!((now.exposure, now.purple_sat, now.blacks, now.process), (1.1, -25.0, -40.0, PROCESS));
        assert_eq!(now.mask.as_ref().map(|m| m.ellipses[0].feather), Some(0.6), "feather defaults to the prototype's");
        assert!(a.what.contains("settings") || a.what.contains("Exposure"), "{}", a.what);
        assert!(get(&jpg).is_none(), "applied: gone");
        assert_eq!(crate::develop::history_of(&jpg).len(), 2, "one step for the apply (after the owner's)");
        // Undo: the edit back and the suggestion back.
        crate::develop::save_edit(&jpg, &a.before).unwrap();
        restore(&jpg, &a.suggestion).unwrap();
        assert_eq!(crate::develop::edit_for(&jpg).exposure, 0.0);
        assert!(get(&jpg).is_some());
        // Dismiss forgets it.
        assert!(dismiss(&jpg).unwrap().is_some());
        assert!(get(&jpg).is_none() && dismiss(&jpg).unwrap().is_none());
    }

    /// The agent's half never touches geometry: crop/angle in its JSON are refused.
    #[test]
    fn a_suggestion_cannot_move_the_crop() {
        for bad in [serde_json::json!({"crop": [0, 0, 0.5, 0.5]}), serde_json::json!({"angle": 3}), serde_json::json!({"spots": []})] {
            assert!(Look::overlay(&Look::default(), &bad).is_err(), "{bad}");
        }
        assert!(Look::overlay(&Look::default(), &serde_json::json!([1])).is_err());
        let held = Look::overlay(&Look::default(), &serde_json::json!({"exposure": 99})).unwrap();
        assert_eq!(held.exposure, 4.0, "held in range");
    }

    /// A crop changed after the suggestion was made marks it stale; apply refuses it; the folder
    /// listing says so too. Moves (a folder rename) carry suggestions.
    #[test]
    fn a_changed_crop_makes_it_stale_and_moves_carry_it() {
        let (_t, lib, jpg) = library();
        suggest(&jpg, &Look { exposure: 0.5, ..Default::default() }, "brighter", "auto").unwrap();
        let day = jpg.parent().unwrap();
        assert_eq!(in_folder(day).len(), 1);
        crate::develop::save_edit(&jpg, &Edit { crop: Some([0.0, 0.0, 0.5, 0.5]), ..Default::default() }).unwrap();
        assert!(get(&jpg).unwrap().stale);
        assert!(in_folder(day)[0].1.stale);
        let e = apply(&jpg).unwrap_err().to_string();
        assert!(e.contains("stale"), "{e}");
        assert!(crate::develop::edit_for(&jpg).exposure == 0.0, "nothing applied");
        // A colour-only change (no geometry) doesn't make it stale.
        suggest(&jpg, &Look { exposure: 0.5, ..Default::default() }, "brighter", "auto").unwrap();
        crate::develop::save_edit(&jpg, &Edit { crop: Some([0.0, 0.0, 0.5, 0.5]), contrast: 20.0, ..Default::default() }).unwrap();
        assert!(!get(&jpg).unwrap().stale);
        let moves = Moves::folder(RelPath::parse("2026/2026-11-30").unwrap(), RelPath::parse("2026/2026-11-30 Gig").unwrap());
        crate::photo_state::rekey(&lib, &moves);
        assert_eq!(Suggestions.keys(&lib).into_iter().map(String::from).collect::<Vec<_>>(), ["2026/2026-11-30 Gig/DSC01049.JPG"]);
        Suggestions.forget(&lib, &[RelPath::parse("2026/2026-11-30 Gig/DSC01049.JPG").unwrap()]).unwrap();
        assert!(Suggestions.keys(&lib).is_empty());
    }

    /// `--auto`: dark faces get brighter towards the target, the vignette centres on the subjects'
    /// union, purple light is tamed.
    #[test]
    fn auto_brightens_faces_and_centres_the_mask() {
        let img = image::RgbImage::from_fn(300, 200, |x, y| {
            let face = (x as f32 - 200.0).hypot(y as f32 - 80.0) < 20.0;
            if face {
                image::Rgb([60, 40, 30])
            } else if x < 80 {
                image::Rgb([120, 30, 160])
            } else {
                image::Rgb([20, 20, 22])
            }
        });
        let subj = [Subject { x: 200.0 / 300.0, y: 80.0 / 200.0, r: 20.0 / 300.0 }];
        let st = stats(&img, &subj);
        assert!(st.purple > 0.2 && st.subject.unwrap() < 0.2, "{st:?}");
        let (look, why) = auto(&Edit::default(), &st, &subj, true);
        // A dark room: the owner's rule from the median, not a face target.
        let want = (-1.09 - 0.55 * st.median.log2()).clamp(-1.0, 2.5);
        assert!((look.exposure - (want * 20.0).round() / 20.0).abs() < 0.051 && look.exposure > 0.5, "{look:?} {st:?}");
        assert!(look.purple_sat < -10.0 && look.rolloff > 0.0 && look.blacks < 0.0);
        let m = look.mask.unwrap();
        assert!((m.ellipses[0].cx - 2.0 / 3.0).abs() < 1e-3 && (m.ellipses[0].cy - 0.4).abs() < 1e-3);
        assert!(why.contains("marked subjects") && why.contains("purple"), "{why}");
    }

    /// The club style: the same steps on every frame, over the natural look, exposure and local
    /// contrast only (no colour moves: skin stays as shot).
    #[test]
    fn club_is_exposure_mask_and_pop_only() {
        let st = Stats {
            mean: 0.05,
            median: 0.05,
            p95: 0.6,
            clipped_bright: 0.0,
            clipped_dark: 0.1,
            purple: 0.1,
            rb: 0.8,
            g: 1.1,
            subject: Some(0.05),
        };
        let face = [Subject { x: 0.5, y: 0.3, r: 0.04 }];
        let (natural, why) = auto(&Edit::default(), &st, &face, false);
        let faces = face_keepouts(&[FaceBox { x: 0.45, y: 0.2, w: 0.1, h: 0.15, score: 0.9 }], 600, 400);
        assert!((faces[0].cx - 0.5).abs() < 1e-6 && (faces[0].rx - 0.1 / 2.0 * 1.25 / 0.75).abs() < 1e-5, "{faces:?}");
        let (c, cwhy) = club(natural.clone(), &why, &faces);
        assert!((c.exposure - natural.exposure - 0.35).abs() < 1e-4);
        assert!(c.blacks <= -65.0 && c.rolloff >= 65.0);
        let colour = [c.temp, c.tint, c.saturation, c.vibrance, c.skin_lum, c.purple_sat, c.purple_lum, c.contrast];
        assert_eq!(colour, [0.0; 8], "no colour moves: {c:?}");
        assert_eq!((c.pop, c.sheen, c.mist), (CLUB_POP, CLUB_SHEEN, CLUB_MIST));
        assert_eq!(c.halation, CLUB_HALATION, "the club look halates");
        let (m, n) = (c.mask.clone().unwrap(), natural.mask.clone().unwrap());
        let (e, ne) = (m.ellipses[0], n.ellipses[0]);
        assert!(m.ev == 2.3 && e.feather == 0.4 && e.cx == ne.cx && m.keepouts == faces && m.faces.is_empty(), "{m:?}");
        assert!(
            (e.rx - ne.rx - 0.04).abs() < 1e-5 && (e.ry - ne.ry - 0.06).abs() < 1e-5 && (e.cy - ne.cy - 0.03).abs() < 1e-5,
            "{e:?} {ne:?}"
        );
        assert!(cwhy.starts_with("club:"), "{cwhy}");
        assert_eq!(club(natural.clone(), &why, &faces).0, c, "deterministic");
        // The edit it makes renders with the newest process (Pop, Sheen, Mist and Halation need 5 or later).
        assert!(c.onto(&Edit::default()).process >= crate::develop::HALATION_PROCESS);
    }

    fn golden_stats(clipped: f32, subject: Option<f32>) -> Stats {
        Stats { mean: 0.5, median: 0.55, p95: 0.93, clipped_bright: clipped, clipped_dark: 0.0, purple: 0.0, rb: 1.2, g: 0.97, subject }
    }

    /// Into the sun or with the sun behind: the sun in the frame (some of it clipped), or a silhouette
    /// with no face against a bright sky, is backlit; as the owner's picks of 2026-12-06 measured
    /// (DSC01887 3.3% clipped, DSC01705 no face and lights at 0.87; DSC01913 and DSC01841 nothing clipped).
    #[test]
    fn golden_tells_into_the_sun_from_sun_behind() {
        assert_eq!(Light::of(&golden_stats(0.033, Some(0.56)), true).0, Light::IntoTheSun);
        assert_eq!(Light::of(&golden_stats(0.004, Some(0.48)), true).0, Light::IntoTheSun);
        assert_eq!(Light::of(&golden_stats(0.0, Some(0.29)), true).0, Light::SunBehind);
        assert_eq!(Light::of(&Stats { median: 0.17, p95: 0.87, ..golden_stats(0.001, None) }, false).0, Light::IntoTheSun);
        assert_eq!(Light::of(&Stats { p95: 0.57, ..golden_stats(0.0, None) }, false).0, Light::SunBehind, "no face, no bright sky");
        assert_eq!(Light::of(&golden_stats(0.0, None), true).0, Light::SunBehind, "marked subjects, sun behind");
    }

    /// The golden look: no Mist or Halation (the Black Pro-Mist on the lens made them), contrast and
    /// blacks given back, the sun's roll-off held, exposure kept low (into the sun barely raised), the people lifted
    /// by soft ellipses (never their outline: it haloed against the sky), white balance as shot into the
    /// sun and a little cooler with the sun behind; the same on every frame.
    #[test]
    fn golden_adds_no_mist_and_gives_contrast_back() {
        let face = [Subject { x: 0.5, y: 0.3, r: 0.04 }];
        let (natural, _) = auto(&Edit::default(), &golden_stats(0.0, Some(0.1)), &face, false);
        assert!(natural.exposure > GOLDEN_MAX_EV, "a dark face lifts the natural look: {}", natural.exposure);
        let keep = face_keepouts(&[FaceBox { x: 0.45, y: 0.2, w: 0.1, h: 0.15, score: 0.9 }], 600, 400);
        let mut natural_people = natural.clone();
        natural_people.mask.as_mut().unwrap().subject = super::super::grade::SubjectShape::People;
        for (light, lift, temp, ev) in
            [(Light::IntoTheSun, GOLDEN_LIFT[0], 0.0, GOLDEN_INTO_MAX_EV), (Light::SunBehind, GOLDEN_LIFT[1], -5.0, GOLDEN_MAX_EV)]
        {
            let (g, why) = golden(natural_people.clone(), (light, "test".into()), &keep);
            assert_eq!((g.mist, g.halation), (0.0, 0.0), "the filter made them");
            assert!(g.contrast > 0.0 && g.blacks < 0.0 && g.highlights < 0.0, "{g:?}");
            assert_eq!(g.rolloff, if light == Light::IntoTheSun { GOLDEN_INTO_ROLLOFF } else { 40.0 });
            assert_eq!(g.exposure, ev, "held: into the sun the people rise by Shadows, not exposure");
            assert_eq!(g.shadows > 0.0, light == Light::IntoTheSun);
            assert_eq!((g.temp, g.tint, g.saturation), (temp, 0.0, 0.0));
            assert_eq!((g.skin_sat, g.skin_hue), (0.0, 0.0), "set by skin_fix from the render");
            let m = g.mask.clone().unwrap();
            assert!(m.ev == lift && m.subject == super::super::grade::SubjectShape::Ellipses && m.keepouts == keep, "{m:?}");
            assert!(m.ellipses.iter().all(|e| e.feather == GOLDEN_FEATHER));
            assert!(why.starts_with("golden hour, test:") && why.contains("no added mist"), "{why}");
            assert_eq!(golden(natural_people.clone(), (light, "test".into()), &keep).0, g, "deterministic");
            assert_eq!(g.onto(&Edit::default()).process, PROCESS);
        }
    }

    /// Skin brought to natural from what the render measured: the owner's "too orange" group of four
    /// (DSC01913: saturation 0.74 under the look, hue 14°) loses a little saturation and turns towards peach; the
    /// sun-glared skin of DSC01887 (27°, towards yellow) turns back to red too; skin already natural is
    /// left alone, and pale skin never gains saturation.
    #[test]
    fn skin_fix_brings_skin_to_the_line() {
        let (four, why) = skin_fix(Look::default(), "golden", Skin { hue: 13.7, sat: 0.74, weight: 0.8, n: 30_000 });
        // A small cut, never a grey face: at most SKIN_SAT_MAX_CUT off, landing at or above SKIN_SAT.
        assert!(four.skin_sat < -10.0 && four.skin_sat >= -SKIN_SAT_MAX_CUT, "{four:?}");
        // 14° read red once the cast was cooled: turned towards peach (color-grade-ai's red_skin_fix).
        assert!(four.skin_hue > 0.0 && four.skin_hue <= 40.0, "{four:?}");
        assert!(why.contains("skin saturation 0.74"), "{why}");
        let after = (1.0 + four.skin_sat / 100.0 * 0.8) * 0.74;
        assert!(after > 0.62 && after < 0.68, "still warm skin: {after}");
        let (slight, _) = skin_fix(Look::default(), "", Skin { hue: 14.0, sat: 0.66, weight: 0.8, n: 10_000 });
        assert!(slight.skin_sat > -10.0 && slight.skin_sat < 0.0, "a little over, a little off: {slight:?}");
        let (glare, _) = skin_fix(Look::default(), "", Skin { hue: 27.0, sat: 0.68, weight: 0.6, n: 10_000 });
        assert!(glare.skin_sat < 0.0 && glare.skin_hue < 0.0, "{glare:?}");
        let (red, _) = skin_fix(Look::default(), "", Skin { hue: 4.0, sat: 0.4, weight: 0.8, n: 10_000 });
        assert!(red.skin_hue > 0.0 && red.skin_sat == 0.0, "{red:?}");
        let (wrapped, _) = skin_fix(Look::default(), "", Skin { hue: 355.0, sat: 0.4, weight: 0.8, n: 10_000 });
        assert!(wrapped.skin_hue > 0.0 && wrapped.skin_hue <= 40.0, "magenta-red skin turns towards orange: {wrapped:?}");
        let (ok, why) = skin_fix(Look::default(), "golden", Skin { hue: 16.0, sat: 0.4, weight: 0.8, n: 10_000 });
        assert_eq!((ok.skin_sat, ok.skin_hue, why.as_str()), (0.0, 0.0, "golden"));
    }

    /// Skin is measured in the middle of the face boxes, on skin's hues only: hair, the background and a
    /// blue sky around the face don't count.
    #[test]
    fn skin_is_measured_in_the_faces() {
        let img = image::RgbImage::from_fn(200, 100, |x, y| {
            if (40..80).contains(&x) && (20..80).contains(&y) {
                image::Rgb([210, 140, 95]) // orange skin, hue ≈ 23°
            } else if y < 20 {
                image::Rgb([30, 20, 15]) // dark hair
            } else {
                image::Rgb([90, 150, 230]) // sky
            }
        });
        let face = FaceBox { x: 0.15, y: 0.05, w: 0.3, h: 0.8, score: 0.9 };
        let sk = skin_of(&img, &[face], false).unwrap();
        assert!((sk.hue - 23.0).abs() < 1.0 && (sk.sat - 0.548).abs() < 0.01 && sk.weight > 0.8, "{sk:?}");
        assert!(skin_of(&img, &[FaceBox { x: 0.8, y: 0.5, w: 0.1, h: 0.1, score: 0.9 }], false).is_none(), "sky only");
        // Red-lit skin off skin's line: by colour it barely counts, under the matte it counts whole.
        let red = image::RgbImage::from_pixel(100, 100, image::Rgb([220, 90, 70]));
        let all = FaceBox { x: 0.0, y: 0.0, w: 1.0, h: 1.0, score: 0.9 };
        let (by_colour, by_matte) = (skin_of(&red, &[all], false).unwrap(), skin_of(&red, &[all], true).unwrap());
        assert!(by_matte.weight > by_colour.weight, "{by_colour:?} {by_matte:?}");
    }

    /// The owner's grading of a real night (2026-11-30): in a dark room the exposure follows the median
    /// (+0.36 EV at 0.16, +1.29 at 0.05, +2.0 at 0.02, as graded), and a mask on detected faces sits
    /// below them and is sized to the people, where marked subjects stay where they were put.
    #[test]
    fn a_dark_room_follows_the_owners_grading() {
        let st = |median: f32| Stats {
            mean: median,
            median,
            p95: 0.6,
            clipped_bright: 0.0,
            clipped_dark: 0.1,
            purple: 0.1,
            rb: 1.0,
            g: 1.0,
            subject: Some(0.05),
        };
        for (median, ev) in [(0.16, 0.36), (0.05, 1.29), (0.02, 2.0)] {
            let (look, _) = auto(&Edit::default(), &st(median), &[], false);
            assert!((look.exposure - ev).abs() < 0.06, "median {median}: {} (graded {ev})", look.exposure);
        }
        let face = [Subject { x: 0.5, y: 0.3, r: 0.04 }];
        let m = auto(&Edit::default(), &st(0.05), &face, false).0.mask.unwrap().ellipses[0];
        assert!((m.cy - (0.3 + FACE_TO_BODY)).abs() < 1e-4 && m.rx >= 0.3 && m.ry >= 0.38, "{m:?}");
        let m = auto(&Edit::default(), &st(0.05), &face, true).0.mask.unwrap().ellipses[0];
        assert!((m.cy - 0.3).abs() < 1e-4, "marked subjects stay put: {m:?}");
    }
}

#[cfg(test)]
mod turn_face_tests {
    use super::*;

    fn face(x: f32, y: f32, w: f32, h: f32) -> crate::faces::Face {
        crate::faces::Face {
            x,
            y,
            w,
            h,
            score: 1.0,
            turn: 0.5,
            closed: None,
            ear: None,
            sharpness: None,
            eye_px: 0.0,
            pitch: None,
            quality: None,
            eye_sharpness: None,
            head_sharpness: None,
            eyewear: false,
        }
    }

    #[test]
    fn a_face_turns_with_the_picture() {
        // Top-left face; a quarter clockwise puts it top-right, a half bottom-right, three quarters bottom-left.
        let f = face(0.1, 0.2, 0.2, 0.1);
        let q1 = turn_face(&f, 1);
        assert!((q1.x - 0.7).abs() < 1e-6 && (q1.y - 0.1).abs() < 1e-6 && (q1.w - 0.1).abs() < 1e-6 && (q1.h - 0.2).abs() < 1e-6);
        let q2 = turn_face(&f, 2);
        assert!((q2.x - 0.7).abs() < 1e-6 && (q2.y - 0.7).abs() < 1e-6);
        let q3 = turn_face(&f, 3);
        assert!((q3.x - 0.2).abs() < 1e-6 && (q3.y - 0.7).abs() < 1e-6);
        let q4 = turn_face(&f, 4);
        assert!((q4.x - f.x).abs() < 1e-6 && (q4.y - f.y).abs() < 1e-6);
    }
}
